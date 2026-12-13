//! The game's feedback on the pad (`Controllers.apply`, `setRumble`, `resetFeedback`): rumble
//! through the pad's haptic engines, and the DualSense's adaptive triggers, each at the strength
//! Controller Feedback asks for. A DualSense on USB plays the game's haptics itself (rp-core,
//! `apply_session`); its rumble events come only when that is off. Main thread.
//!
//! ponytail: the menu's tap on Cross (`Controllers.click`) isn't carried over: the Mac app's
//! menus don't take the pad yet.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_haptics::{
    CHHapticDynamicParameter, CHHapticDynamicParameterIDHapticIntensityControl, CHHapticEngine,
    CHHapticEngineStoppedReason, CHHapticEvent, CHHapticEventParameter, CHHapticEventParameterIDHapticIntensity,
    CHHapticEventTypeHapticContinuous, CHHapticPattern, CHHapticPatternPlayer, CHHapticTimeImmediate,
};
use objc2_foundation::{NSArray, NSError};
use objc2_game_controller::{
    GCController, GCDualSenseAdaptiveTrigger, GCDualSenseAdaptiveTriggerPositionalAmplitudes,
    GCDualSenseAdaptiveTriggerPositionalResistiveStrengths, GCDualSenseGamepad, GCHapticsLocality,
    GCHapticsLocalityHandles, GCHapticsLocalityLeftHandle, GCHapticsLocalityRightHandle,
};
use objc2::AnyThread;
use rp_core::Session;
use rp_proto::feedback::{Rumble, TriggerEffect, TriggerEffects};

use crate::mac::settings::{bool as setting, string};

pub const HAPTICS: &str = "controls.haptics";
pub const VIBRATION_STRENGTH: &str = "controls.haptics.strength";
pub const TRIGGERS: &str = "controls.adaptiveTriggers";
pub const TRIGGER_STRENGTH: &str = "controls.adaptiveTriggers.strength";

/// `VibrationStrength.scale`, for the strength stored under `key` (Strong when none).
fn scale(key: &str) -> f32 {
    match string(key, "strong").as_str() {
        "light" => 0.4,
        "medium" => 0.7,
        _ => 1.0,
    }
}

/// `FeedbackLevel.stored(…).strength?.scale`: 0 when switched off.
fn level(switch: &str, strength: &str) -> f32 {
    if setting(switch, true) { scale(strength) } else { 0.0 }
}

/// What the session does with a DualSense on USB: its own haptics at the vibration's strength,
/// or none (then the game's vibration comes as rumble). On a new session and as it changes.
pub fn apply_session(session: &Session) {
    session.set_haptics_enabled(setting(HAPTICS, true));
    session.set_haptics_gain(scale(VIBRATION_STRENGTH));
}

/// One haptic engine per handle (or one for both), kept for the pad's lifetime as Apple
/// recommends; its player is remade after a stop or a server reset.
struct Motor {
    engine: Retained<CHHapticEngine>,
    player: Option<Retained<ProtocolObject<dyn CHHapticPatternPlayer>>>,
    started_at: Instant,
}

#[derive(Default)]
struct Rumbler {
    motors: Vec<Motor>,
    owner: Option<Retained<GCController>>,
    /// The engines are started; false after a stop or reset, so the next rumble starts them.
    playing: bool,
    /// No rumble before this, after a failure: every rumble call is a blocking call into the
    /// haptics server on the main thread, and retrying each event (hundreds a second) starved
    /// the picture on iPad.
    retry_at: Option<Instant>,
    failures: u32,
    /// The game's current trigger effects, applied again when the app comes back to the front.
    triggers: Option<TriggerEffects>,
}

thread_local! {
    static RUMBLER: RefCell<Rumbler> = RefCell::new(Rumbler::default());
}

/// A rumble event from the game.
pub fn rumble(r: Rumble) {
    if !setting(HAPTICS, true) {
        return RUMBLER.with_borrow_mut(|s| s.stop(false));
    }
    let (low, high) = r.levels();
    RUMBLER.with_borrow_mut(|s| s.set(low, high));
}

/// The game's trigger effects, at Trigger Feedback's strength; released when that is off.
pub fn triggers(t: TriggerEffects) {
    RUMBLER.with_borrow_mut(|s| s.triggers = Some(t));
    let Some(pad) = dual_sense() else { return };
    let k = level(TRIGGERS, TRIGGER_STRENGTH);
    let effect = |raw: &rp_proto::feedback::RawTrigger| if k > 0.0 { scaled(raw.decode(), k) } else { TriggerEffect::Off };
    // SAFETY: GameController on the main thread.
    unsafe {
        set(&pad.leftTrigger(), effect(&t.left));
        set(&pad.rightTrigger(), effect(&t.right));
    }
}

/// The app is in front again: the game's last trigger effects, in case the pad dropped them.
pub fn reapply() {
    if let Some(t) = RUMBLER.with_borrow(|s| s.triggers) {
        triggers(t);
    }
}

/// Stops rumble and releases the triggers: the stream ended.
pub fn reset() {
    RUMBLER.with_borrow_mut(|s| {
        s.triggers = None;
        s.stop(false);
    });
    if let Some(pad) = dual_sense() {
        // SAFETY: GameController on the main thread.
        unsafe {
            pad.leftTrigger().setModeOff();
            pad.rightTrigger().setModeOff();
        }
    }
}

/// The primary pad, if it is a DualSense.
fn dual_sense() -> Option<Retained<GCDualSenseGamepad>> {
    // SAFETY: GameController on the main thread.
    let pad = unsafe { super::pad::primary()?.extendedGamepad()? };
    pad.downcast::<GCDualSenseGamepad>().ok()
}

/// `TriggerEffect.scaled`: resistance or amplitude times `k`.
fn scaled(effect: TriggerEffect, k: f32) -> TriggerEffect {
    use TriggerEffect as T;
    match effect {
        T::Off => T::Off,
        T::Feedback { start, strength } => T::Feedback { start, strength: strength * k },
        T::Weapon { start, end, strength } => T::Weapon { start, end, strength: strength * k },
        T::Vibration { start, amplitude, frequency } => T::Vibration { start, amplitude: amplitude * k, frequency },
        T::FeedbackZones(z) => T::FeedbackZones(z.map(|v| v * k)),
        T::VibrationZones { amplitudes, frequency } => T::VibrationZones { amplitudes: amplitudes.map(|v| v * k), frequency },
    }
}

/// # Safety
/// On the main thread.
unsafe fn set(trigger: &GCDualSenseAdaptiveTrigger, effect: TriggerEffect) {
    use TriggerEffect as T;
    // SAFETY: the caller's.
    unsafe {
        match effect {
            T::Off => trigger.setModeOff(),
            T::Feedback { start, strength } => trigger.setModeFeedbackWithStartPosition_resistiveStrength(start, strength),
            T::Weapon { start, end, strength } => {
                trigger.setModeWeaponWithStartPosition_endPosition_resistiveStrength(start, end, strength)
            }
            T::Vibration { start, amplitude, frequency } => {
                trigger.setModeVibrationWithStartPosition_amplitude_frequency(start, amplitude, frequency)
            }
            T::FeedbackZones(values) => {
                trigger.setModeFeedbackWithResistiveStrengths(GCDualSenseAdaptiveTriggerPositionalResistiveStrengths { values })
            }
            T::VibrationZones { amplitudes, frequency } => trigger.setModeVibrationWithAmplitudes_frequency(
                GCDualSenseAdaptiveTriggerPositionalAmplitudes { values: amplitudes },
                frequency,
            ),
        }
    }
}

/// A 30 s buzz at full strength (the longest continuous event); `HapticIntensityControl` scales
/// it, and it is remade before it runs out. A plain player, not an advanced looping one: on
/// controller engines that one makes the haptics server drop the connection.
fn pattern() -> Result<Retained<CHHapticPattern>, Retained<NSError>> {
    // SAFETY: Core Haptics' initialisers with their own constants.
    unsafe {
        let intensity = CHHapticEventParameter::initWithParameterID_value(
            CHHapticEventParameter::alloc(),
            CHHapticEventParameterIDHapticIntensity,
            1.0,
        );
        let event = CHHapticEvent::initWithEventType_parameters_relativeTime_duration(
            CHHapticEvent::alloc(),
            CHHapticEventTypeHapticContinuous,
            &NSArray::from_retained_slice(&[intensity]),
            0.0,
            30.0,
        );
        CHHapticPattern::initWithEvents_parameters_error(
            CHHapticPattern::alloc(),
            &NSArray::from_retained_slice(&[event]),
            &NSArray::new(),
        )
    }
}

impl Rumbler {
    fn set(&mut self, raw_low: f32, raw_high: f32) {
        let k = scale(VIBRATION_STRENGTH);
        let (low, high) = (raw_low * k, raw_high * k);
        if low <= 0.0 && high <= 0.0 {
            return self.stop(false);
        }
        let Some(pad) = super::pad::primary() else { return };
        if !self.ensure_motors(&pad) {
            return;
        }
        if let Err(e) = self.play(low, high) {
            self.failed(&e.to_string());
        } else {
            self.failures = 0;
        }
    }

    fn play(&mut self, low: f32, high: f32) -> Result<(), Retained<NSError>> {
        // SAFETY: Core Haptics on the main thread.
        unsafe {
            if !self.playing {
                for m in &self.motors {
                    m.engine.startAndReturnError()?;
                }
                self.playing = true;
            }
            let count = self.motors.len();
            for (i, m) in self.motors.iter_mut().enumerate() {
                let level = if count == 1 { low.max(high) } else if i == 0 { low } else { high };
                if m.player.is_none() || m.started_at.elapsed() > Duration::from_secs(25) {
                    if let Some(old) = m.player.take() {
                        let _ = old.stopAtTime_error(CHHapticTimeImmediate);
                    }
                    let player = m.engine.createPlayerWithPattern_error(&*pattern()?)?;
                    player.startAtTime_error(CHHapticTimeImmediate)?;
                    m.player = Some(player);
                    m.started_at = Instant::now();
                }
                let intensity = CHHapticDynamicParameter::initWithParameterID_value_relativeTime(
                    CHHapticDynamicParameter::alloc(),
                    CHHapticDynamicParameterIDHapticIntensityControl,
                    level,
                    0.0,
                );
                if let Some(player) = &m.player {
                    player.sendParameters_atTime_error(&NSArray::from_retained_slice(&[intensity]), CHHapticTimeImmediate)?;
                }
            }
        }
        Ok(())
    }

    /// The pad's engines, made once and kept. False while backing off after a failure or when
    /// the pad has no engine.
    fn ensure_motors(&mut self, pad: &Retained<GCController>) -> bool {
        if self.owner.as_ref() != Some(pad) {
            self.stop(true);
            // A new pad starts without the old one's back-off.
            self.failures = 0;
            self.retry_at = None;
            self.owner = Some(pad.clone());
        }
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        if !self.motors.is_empty() {
            return true;
        }
        // SAFETY: GameController and Core Haptics on the main thread. `createEngineWithLocality:`
        // returns a CHHapticEngine; the bindings offer it on iOS only.
        unsafe {
            let Some(haptics) = pad.haptics() else { return false };
            let supported = haptics.supportedLocalities();
            // Two motors where the pad has them apart; else one for both handles.
            let split = supported.containsObject(GCHapticsLocalityLeftHandle) && supported.containsObject(GCHapticsLocalityRightHandle);
            let localities: &[&GCHapticsLocality] =
                if split { &[GCHapticsLocalityLeftHandle, GCHapticsLocalityRightHandle] } else { &[GCHapticsLocalityHandles] };
            for &locality in localities {
                let engine: Option<Retained<CHHapticEngine>> = msg_send![&*haptics, createEngineWithLocality: locality];
                let Some(engine) = engine else { continue };
                engine.setPlaysHapticsOnly(true);
                // After a reset Apple says to restart the engine and remake the players; the
                // engine itself stays. A stopped engine's players are dead too.
                let reset = RcBlock::new(|| rp_media::apple::window::run_on_main(|| RUMBLER.with_borrow_mut(Rumbler::reset)));
                engine.setResetHandler(RcBlock::as_ptr(&reset));
                let stopped = RcBlock::new(|_: CHHapticEngineStoppedReason| {
                    rp_media::apple::window::run_on_main(|| RUMBLER.with_borrow_mut(Rumbler::reset))
                });
                engine.setStoppedHandler(RcBlock::as_ptr(&stopped));
                self.motors.push(Motor { engine, player: None, started_at: Instant::now() });
            }
        }
        if self.motors.is_empty() {
            self.failed("no engine for the pad's handles");
            return false;
        }
        true
    }

    /// The server restarted: the players are gone, the engines need starting again.
    fn reset(&mut self) {
        for m in &mut self.motors {
            m.player = None;
        }
        self.playing = false;
    }

    /// Drops the engines and waits before the next try: 2 s, then 30 s after three in a row.
    fn failed(&mut self, reason: &str) {
        // The same pad keeps its back-off: only a different pad starts afresh.
        let owner = self.owner.clone();
        self.stop(true);
        self.owner = owner;
        self.failures += 1;
        let wait = Duration::from_secs(if self.failures >= 3 { 30 } else { 2 });
        self.retry_at = Some(Instant::now() + wait);
        eprintln!("rumble failed ({}): {reason}; next try in {wait:?}", self.failures);
    }

    /// Stops the buzz; the engines stay for the next rumble unless `release`.
    fn stop(&mut self, release: bool) {
        for m in &mut self.motors {
            if let Some(player) = m.player.take() {
                // SAFETY: Core Haptics on the main thread.
                let _ = unsafe { player.stopAtTime_error(CHHapticTimeImmediate) };
            }
        }
        if release {
            for m in &self.motors {
                // SAFETY: Core Haptics on the main thread.
                unsafe { m.engine.stopWithCompletionHandler(std::ptr::null_mut()) };
            }
            self.motors.clear();
            self.owner = None;
            self.playing = false;
        }
    }
}
