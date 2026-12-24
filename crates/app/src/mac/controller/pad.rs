//! Game controllers (GameController) to the session: buttons, sticks, triggers, the touchpad and
//! motion, as Controller Feedback's settings and the Buttons map shape them. The game's feedback
//! goes the other way in `feedback`. With no game open, PS plays (`quickPlay`).
//!
//! ponytail: the PS button is the home button as the system reports it (the SwiftUI app's
//! `Controllers` also handles a home button the system keeps, and a hold of PS for the bar).

use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use block2::RcBlock;
use objc2::ClassType;
use objc2::rc::Retained;
use objc2_foundation::NSObjectProtocol;
use objc2_game_controller::{
    GCController, GCControllerButtonInput, GCControllerElement, GCDualSenseGamepad, GCDualShockGamepad,
    GCExtendedGamepad, GCMotion, GCSystemGestureState, GCXboxGamepad,
};
use crate::mac::stream::source::Stream;

use super::buttons;
use playstation::pad::{Finger, PadTrack};
use media::apple::window::run_on_main;
use session::controller::*;

/// The stream the controllers drive, while there is one.
static SESSION: Mutex<Option<Arc<dyn Stream>>> = Mutex::new(None);
/// The pad's last reading, and the buttons the screen holds down on top of it (`tap`).
static PAD: Mutex<(Option<Reading>, u32)> = Mutex::new((None, 0));
/// The stream's touch ids and fused pose.
static TRACK: Mutex<Option<PadTrack>> = Mutex::new(None);

pub fn set_session(session: Option<Arc<dyn Stream>>) {
    *TRACK.lock().unwrap_or_else(|e| e.into_inner()) = session.as_ref().map(|_| PadTrack::default());
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = session;
}

/// Sends the pad's state with the screen's buttons on it, as the settings shape it
/// (`Controllers.composed`), and what the keyboard and mouse hold on top ([`super::keys`]).
pub(super) fn send() {
    let (last, held) = *PAD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(session) = SESSION.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    let Reading { mut state, fingers, mut motion, pressed, kind } =
        last.unwrap_or(Reading { state: ControllerState::default(), fingers: [None; 2], motion: false, pressed: 0, kind: "other" });
    state.buttons |= held;
    let options = OPTIONS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    // `GyroFeedback.apply`.
    match options.gyro.as_str() {
        "off" => motion = false,
        "corrected" if options.bias.len() == 3 => {
            for (g, b) in state.gyro.iter_mut().zip(&options.bias) {
                *g -= b;
            }
        }
        _ => {}
    }
    if !motion {
        let idle = ControllerState::idle();
        (state.gyro, state.accel) = (idle.gyro, idle.accel);
    }
    // `TouchpadFeedback.apply`: press only, the touchpad's button reaches the game, its fingers
    // don't.
    let fingers: Vec<Finger> = if options.press_only { Vec::new() } else { fingers.iter().flatten().copied().collect() };
    // The drift check's own deadzone wins on the model it measured; else Zeroing's.
    if let Some((left, right)) = options.drift {
        deadzone(left, &mut state.left_x, &mut state.left_y);
        deadzone(right, &mut state.right_x, &mut state.right_y);
    } else if options.zeroing {
        deadzone(ZEROING_DEADZONE, &mut state.left_x, &mut state.left_y);
        deadzone(ZEROING_DEADZONE, &mut state.right_x, &mut state.right_y);
    }
    // The buttons through the player's map for this kind of pad (`consoleState`): a trigger
    // pulled or the left stick pushed by a button remapped to one, the further push winning.
    let sent = options.maps.get(kind).map(|m| m.state(pressed)).unwrap_or_else(|| buttons::Map::default().state(pressed));
    state.buttons |= sent.buttons;
    if sent.l2 {
        state.l2 = 255;
    }
    if sent.r2 {
        state.r2 = 255;
    }
    let (x, y) = sent.stick;
    let pushed = f32::from(state.left_x).hypot(f32::from(state.left_y)) / 32767.0;
    if x.hypot(y) > pushed {
        (state.left_x, state.left_y) = ((x * 32767.0).round() as i16, (-y * 32767.0).round() as i16);
    }
    if let Some(track) = &mut *TRACK.lock().unwrap_or_else(|e| e.into_inner()) {
        // A PlayStation maps the touchpad as its own; anything else as a PS5 does.
        let console = if session.kind() == session::Kind::Ps4 { playstation::proto::discovery::Console::Ps4 } else { playstation::proto::discovery::Console::Ps5 };
        track.apply(&fingers, console, motion, &mut state);
    }
    super::keys::merge(&mut state);
    session.set_controller(&state);
}

/// Presses `button` (a `BUTTON_*`) for 100 ms, as if on the pad: the Buttons menu, the bar's PS.
pub fn tap(button: u32) {
    PAD.lock().unwrap_or_else(|e| e.into_inner()).1 |= button;
    send();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        PAD.lock().unwrap_or_else(|e| e.into_inner()).1 &= !button;
        send();
    });
}

/// The first controller's name and battery (0...1, charging), if it reports one.
pub struct Battery {
    pub name: String,
    pub level: f32,
    pub charging: bool,
}

impl Battery {
    /// `BatteryGlyph`: its SF Symbol.
    pub fn symbol(&self) -> &'static str {
        match self.level {
            _ if self.charging => "battery.100percent.bolt",
            l if l < 0.13 => "battery.0percent",
            l if l < 0.38 => "battery.25percent",
            l if l < 0.63 => "battery.50percent",
            l if l < 0.88 => "battery.75percent",
            _ => "battery.100percent",
        }
    }

    /// Worth a warning: under 20 % as shown, and not charging.
    pub fn is_low(&self) -> bool {
        !self.charging && (self.level * 100.0).round() < 20.0
    }

    pub fn percent(&self) -> String {
        format!("{}%", (self.level * 100.0).round())
    }
}

/// The gamepad of `c` if it is a DualSense (`dual_sense`) or a DualShock 4.
fn is_kind(c: &GCController, dual_sense: bool) -> bool {
    // SAFETY: GameController on the main thread.
    unsafe {
        c.extendedGamepad().is_some_and(|p| {
            p.isKindOfClass(if dual_sense { GCDualSenseGamepad::class() } else { GCDualShockGamepad::class() })
        })
    }
}

/// `Controllers.primary`, the pad shown in the bar and given the game's feedback: a DualSense,
/// else a DualShock, else the first. Main thread.
pub(super) fn primary() -> Option<Retained<GCController>> {
    // SAFETY: GameController on the main thread.
    let all = unsafe { GCController::controllers() }.to_vec();
    let pick = |dual_sense| all.iter().find(|c| is_kind(c, dual_sense)).cloned();
    pick(true).or_else(|| pick(false)).or_else(|| all.first().cloned())
}

/// The primary pad's name (`Pad.displayName`), if one is connected. Main thread.
pub fn shown_name() -> Option<String> {
    primary().map(|c| display_name(&c))
}

/// The primary pad's charge as `Controllers.refresh` reads it. A state GameController doesn't
/// know means it couldn't read the pad (an Xbox pad over Bluetooth reports 0 then): the charge
/// Bluetooth read, else none. Main thread.
pub fn battery() -> Option<Battery> {
    use objc2_game_controller::{GCDevice, GCDeviceBatteryState};
    let controller = &*primary()?;
    let kind = is_kind;
    // SAFETY: GameController on the main thread.
    unsafe {
        let name = controller.vendorName().map_or_else(|| crate::tr::tr("Controller"), |n| n.to_string());
        let battery = controller.battery();
        let state = battery.as_ref().map_or(GCDeviceBatteryState::Unknown, |b| b.batteryState());
        match &battery {
            Some(b) if state != GCDeviceBatteryState::Unknown => {
                Some(Battery { name, level: b.batteryLevel(), charging: state == GCDeviceBatteryState::Charging })
            }
            // A DualSense says so in its own reports (`dualsense`).
            _ if kind(controller, true) => {
                let (level, charging) = super::dualsense::battery()?;
                Some(Battery { name, level, charging })
            }
            _ => Some(Battery { name: name.clone(), level: super::bluetooth::level(&name)?, charging: false }),
        }
    }
}

/// Some controller's charge GameController can't read (`Controllers.refresh`'s `unreadable`),
/// other than a DualSense: its own reports carry it (`dualsense`), so it never needs Bluetooth,
/// nor its permission, even before GameController reads it.
fn unreadable() -> bool {
    use objc2_game_controller::GCDeviceBatteryState;
    // SAFETY: GameController on the main thread.
    unsafe {
        GCController::controllers().iter().any(|c| {
            !is_kind(&c, true)
                && c.battery().map_or(GCDeviceBatteryState::Unknown, |b| b.batteryState()) == GCDeviceBatteryState::Unknown
        })
    }
}

/// What GameController and Bluetooth report for each pad's charge (`RP_VERBOSE`).
fn log_batteries() {
    use objc2_game_controller::GCDevice;
    // SAFETY: GameController on the main thread.
    unsafe {
        for c in GCController::controllers() {
            let name = c.vendorName().map(|n| n.to_string()).unwrap_or_default();
            let b = c.battery();
            eprintln!(
                "app: pad {name:?}: level {:?}, state {:?}, bluetooth {:?}, dualsense {:?}",
                b.as_ref().map(|b| b.batteryLevel()),
                b.as_ref().map(|b| b.batteryState().0),
                super::bluetooth::level(&name),
                super::dualsense::battery(),
            );
        }
    }
}

/// Looks for controllers every second from now on, and sends each one's state as it changes.
pub fn watch() {
    // SAFETY: a class property, set before any controller is used.
    unsafe { GCController::setShouldMonitorBackgroundEvents(true) };
    super::dualsense::watch();
    std::thread::spawn(|| {
        let mut second = 0u64;
        loop {
            second += 1;
            run_on_main(attach);
            // Battery has no change notification; every 30 s is enough for a percentage. Only
            // once a pad GameController can't read shows up: making the Bluetooth manager asks
            // for permission.
            if second % 30 == 3 {
                run_on_main(|| {
                    if std::env::var_os("RP_VERBOSE").is_some() {
                        log_batteries();
                    }
                    if unreadable()
                        && let Some(mtm) = objc2::MainThreadMarker::new()
                    {
                        super::bluetooth::poll(mtm);
                    }
                });
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

thread_local! {
    /// The gamepads given a handler, so a controller is set up once.
    static SEEN: std::cell::RefCell<Vec<Retained<GCExtendedGamepad>>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// The controllers of the last look; `None` before the first, which says nothing.
    static KNOWN: std::cell::RefCell<Option<Vec<Retained<GCController>>>> = const { std::cell::RefCell::new(None) };
}

/// `Pad.displayName`: the kind for a PlayStation pad, else the name the pad gives.
fn display_name(c: &GCController) -> String {
    if is_kind(c, true) {
        "DualSense".into()
    } else if is_kind(c, false) {
        crate::tr::tr("DualShock 4")
    } else {
        // SAFETY: GameController on the main thread.
        // "Xbox Wireless Controller" shows as "Xbox", as `ControllerSection` has it.
        unsafe { objc2_game_controller::GCDevice::vendorName(c) }.map_or_else(
            || crate::tr::tr("Controller"),
            |n| {
                let n = n.to_string();
                n.strip_suffix(" Wireless Controller").map_or(n.clone(), str::to_owned)
            },
        )
    }
}

/// `Toast.padChange`: a controller that just connected or went away, said in the stream window;
/// battery and other updates say nothing.
fn notice_changes() {
    // SAFETY: GameController on the main thread.
    let now = unsafe { GCController::controllers() }.to_vec();
    let Some(before) = KNOWN.replace(Some(now.clone())) else { return };
    let notice = if let Some(pad) = now.iter().find(|c| !before.contains(c)) {
        ("gamecontroller.fill", crate::tr::trf("%@ connected", &[&display_name(pad)]))
    } else if let Some(pad) = before.iter().find(|c| !now.contains(c)) {
        ("gamecontroller", crate::tr::trf("%@ disconnected", &[&display_name(pad)]))
    } else {
        return;
    };
    crate::mac::with_app(|app| app.show_toast(notice.0, notice.1));
}

/// Main thread: gives every gamepad not seen yet its handler.
fn attach() {
    reload_options();
    notice_changes();
    let streaming = SESSION.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    // SAFETY: GameController on the main thread, its handlers' queue.
    unsafe {
        for controller in GCController::controllers() {
            // `updateMotionSensors`: the PlayStation pads' gyro and accelerometer cost battery
            // and Bluetooth bandwidth, so they run only while a stream is on.
            if let Some(motion) = controller.motion()
                && motion.sensorsRequireManualActivation()
                && motion.sensorsActive() != streaming
            {
                motion.setSensorsActive(streaming);
            }
            let Some(pad) = controller.extendedGamepad() else { continue };
            // Every button the system has bound to a gesture of its own (PS to Launchpad,
            // Create to a screenshot) is the game's while the app is in front, as SDL does it:
            // from the controller's whole input profile, the element the system checks, not
            // only the gamepad's view of it; and on every look, not only the first.
            for button in controller.physicalInputProfile().allButtons().allObjects() {
                if button.isBoundToSystemGesture() && button.preferredSystemGestureState() != GCSystemGestureState::Disabled {
                    button.setPreferredSystemGestureState(GCSystemGestureState::Disabled);
                }
            }
            if SEEN.with_borrow(|seen| seen.contains(&pad)) {
                continue;
            }
            // The pad's handlers run on a queue of their own, at the user-interactive class, not
            // on the main thread: a press waits for no drawing, menu or animation there, as
            // ConsoleRemote reads its pads on a thread of their own. Probed live in a stream
            // (2026-12-16, a block every 5 ms, alternated): both wait 0.03 ms on average, but
            // the main thread's worst second came to 0.7 ms with one wait of 15.5 ms, the
            // queue's to 0.24 ms with none over 1.1.
            PAD_QUEUE.with(|q| objc2_game_controller::GCDevice::setHandlerQueue(&*controller, q));
            if let Some(home) = pad.buttonHome() {
                // `homePressed`: with no game open, PS plays (`quickPlay`). A pad can report
                // "pressed" as it connects; only a press after a release seen here counts.
                let armed = std::cell::Cell::new(false);
                let handler = RcBlock::new(move |_: NonNull<GCControllerButtonInput>, _: f32, pressed: objc2::runtime::Bool| {
                    if !pressed.as_bool() {
                        return armed.set(true);
                    }
                    if !armed.replace(false) || SESSION.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                        return;
                    }
                    // The library is the main thread's.
                    run_on_main(|| {
                        let active = objc2::MainThreadMarker::new()
                            .is_some_and(|mtm| objc2_app_kit::NSApplication::sharedApplication(mtm).isActive());
                        if active {
                            crate::mac::library::quick_play();
                        }
                    });
                });
                home.setPressedChangedHandler(RcBlock::as_ptr(&handler));
            }
            let handler = RcBlock::new(|pad: NonNull<GCExtendedGamepad>, _: NonNull<GCControllerElement>| {
                PAD.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(state(pad.as_ref()));
                send();
            });
            pad.setValueChangedHandler(RcBlock::as_ptr(&handler));
            // Motion has its own handler, at the sensor rate; the reading carries it either way.
            if let Some(motion) = controller.motion() {
                let moved = pad.clone();
                let handler = RcBlock::new(move |_: NonNull<GCMotion>| {
                    PAD.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(state(&moved));
                    send();
                });
                motion.setValueChangedHandler(RcBlock::as_ptr(&handler));
            }
            SEEN.with_borrow_mut(|seen| seen.push(pad));
        }
    }
}

thread_local! {
    /// The queue the pads' handlers run on (see `attach`), made once on the main thread.
    static PAD_QUEUE: dispatch2::DispatchRetained<dispatch2::DispatchQueue> = dispatch2::DispatchQueue::new_with_target(
        "app.pad",
        dispatch2::DispatchQueueAttr::SERIAL,
        Some(&dispatch2::DispatchQueue::global_queue(dispatch2::GlobalQueueIdentifier::QualityOfService(dispatch2::DispatchQoS::UserInteractive))),
    );
}

/// The pad as the console reads it. Up is negative on the console's sticks, positive here.
fn state(pad: &GCExtendedGamepad) -> Reading {
    // SAFETY: reads of the pad's elements, on its handlers' queue.
    unsafe { read(pad) }
}

/// # Safety
/// On the main thread.
#[allow(unsafe_op_in_unsafe_fn)] // every line is a GameController getter
unsafe fn read(pad: &GCExtendedGamepad) -> Reading {
    fn axis(v: f32) -> i16 {
        (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
    }
    fn trigger(v: f32) -> u8 {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    let pressed = |b: Option<Retained<GCControllerButtonInput>>| b.is_some_and(|b| unsafe { b.isPressed() });
    let touchpad = if let Some(ds) = pad.downcast_ref::<GCDualSenseGamepad>() {
        Some(ds.touchpadButton())
    } else {
        pad.downcast_ref::<GCDualShockGamepad>().and_then(|ds4| ds4.touchpadButton())
    };
    let dpad = pad.dpad();
    let xbox = pad.downcast_ref::<GCXboxGamepad>();
    let xbox_button = |f: fn(&GCXboxGamepad) -> Option<Retained<GCControllerButtonInput>>| xbox.and_then(f);
    // `Controllers.pressed(on:)`: the physical buttons, in `buttons::PAD`'s order, for the map.
    let mut held = 0u32;
    for (i, on) in [
        pressed(Some(pad.buttonA())),
        pressed(Some(pad.buttonB())),
        pressed(Some(pad.buttonX())),
        pressed(Some(pad.buttonY())),
        pressed(Some(dpad.up())),
        pressed(Some(dpad.down())),
        pressed(Some(dpad.left())),
        pressed(Some(dpad.right())),
        pressed(Some(pad.leftShoulder())),
        pressed(Some(pad.rightShoulder())),
        pressed(pad.leftThumbstickButton()),
        pressed(pad.rightThumbstickButton()),
        pressed(Some(pad.buttonMenu())),
        pressed(pad.buttonOptions()),
        pressed(touchpad),
        // Paddles are only reported on the controller's default profile (GCXboxGamepad.h).
        pressed(xbox_button(|x| unsafe { x.buttonShare() })),
        pressed(xbox_button(|x| unsafe { x.paddleButton1() })),
        pressed(xbox_button(|x| unsafe { x.paddleButton2() })),
        pressed(xbox_button(|x| unsafe { x.paddleButton3() })),
        pressed(xbox_button(|x| unsafe { x.paddleButton4() })),
    ]
    .into_iter()
    .enumerate()
    {
        if on {
            held |= 1 << i;
        }
    }
    let kind = if pad.downcast_ref::<GCDualSenseGamepad>().is_some() {
        "dualSense"
    } else if pad.downcast_ref::<GCDualShockGamepad>().is_some() {
        "dualShock"
    } else if xbox.is_some() {
        "xbox"
    } else {
        "other"
    };
    let (left, right) = (pad.leftThumbstick(), pad.rightThumbstick());
    let mut state = ControllerState {
        // PS isn't remapped: its tap and hold are the app's.
        buttons: if pressed(pad.buttonHome()) { BUTTON_PS } else { 0 },
        l2: trigger(pad.leftTrigger().value()),
        r2: trigger(pad.rightTrigger().value()),
        left_x: axis(left.xAxis().value()),
        left_y: axis(-left.yAxis().value()),
        right_x: axis(right.xAxis().value()),
        right_y: axis(-right.yAxis().value()),
        ..ControllerState::default()
    };
    // `Controllers.touch`: a finger is down where the pad reads anything but the centre; -1...1
    // up becomes 0...1 down.
    let fingers = if let Some(ds) = pad.downcast_ref::<GCDualSenseGamepad>() {
        [Some(ds.touchpadPrimary()), Some(ds.touchpadSecondary())]
    } else if let Some(ds4) = pad.downcast_ref::<GCDualShockGamepad>() {
        [ds4.touchpadPrimary(), ds4.touchpadSecondary()]
    } else {
        [None, None]
    };
    let mut touches = [None; 2];
    for (slot, finger) in fingers.iter().enumerate() {
        let Some(finger) = finger else { continue };
        let (x, y) = (finger.xAxis().value(), finger.yAxis().value());
        if x != 0.0 || y != 0.0 {
            touches[slot] = Some(Finger { slot: slot as u8, x: (x + 1.0) / 2.0, y: (1.0 - y) / 2.0 });
        }
    }
    // GameController's acceleration is gravity's direction (at rest -1 on the up axis); the
    // console wants the reaction (+1 up). Rotation follows the right-hand rule in both.
    let mut motion = false;
    if let Some(m) = pad.controller().and_then(|c| c.motion())
        && (m.sensorsActive() || !m.sensorsRequireManualActivation())
        && m.hasRotationRate()
    {
        let (g, a) = (m.rotationRate(), m.acceleration());
        state.gyro = [g.x as f32, g.y as f32, g.z as f32];
        state.accel = [-a.x as f32, -a.y as f32, -a.z as f32];
        motion = true;
    }
    Reading { state, fingers: touches, motion, pressed: held, kind }
}

/// A pad as read: its state, the fingers on its touchpad and whether its motion was read; its
/// buttons apart, as `buttons::PAD` places, for the map of its kind.
#[derive(Clone, Copy)]
struct Reading {
    state: ControllerState,
    fingers: [Option<Finger>; 2],
    motion: bool,
    pressed: u32,
    kind: &'static str,
}

/// The settings that shape what the pad sends (`ControllerOptionPickers`), read once a second
/// rather than at every report (hundreds a second), and as a menu changes them.
#[derive(Clone, Default)]
struct Options {
    gyro: String,
    bias: Vec<f32>,
    press_only: bool,
    zeroing: bool,
    /// The drift check's deadzones, left and right, when the pad is of the model they were
    /// measured on.
    drift: Option<(f32, f32)>,
    /// Settings › Buttons, each kind's map.
    maps: std::collections::HashMap<&'static str, buttons::Map>,
}

static OPTIONS: Mutex<Option<Options>> = Mutex::new(None);

pub const GYRO: &str = "controls.gyro";
const GYRO_BIAS: &str = "controls.gyro.bias";
pub const TOUCHPAD: &str = "controls.touchpad";
pub const STICK: &str = "controls.stick.correction";

/// Reads the settings `send` follows again. Main thread.
pub(in crate::mac) fn reload_options() {
    use crate::mac::settings::{floats, string};
    let (left, right, model) = saved_deadzone();
    let drift = model.filter(|m| primary().map(|c| vendor(&c)).as_ref() == Some(m)).map(|_| (left, right));
    *OPTIONS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Options {
        gyro: string(GYRO, "controller"),
        bias: floats(GYRO_BIAS),
        press_only: string(TOUCHPAD, "full") == "pressOnly",
        zeroing: string(STICK, "none") == "zeroing",
        drift,
        maps: buttons::KINDS.iter().map(|k| (*k, buttons::saved(k))).collect(),
    });
}

// MARK: Drift check

const DEADZONE_LEFT: &str = "controls.deadzone.left";
const DEADZONE_RIGHT: &str = "controls.deadzone.right";
/// The model the deadzones were measured on; other models get none.
const DEADZONE_PAD: &str = "controls.deadzone.pad";
/// `Controllers.maxDeadzone`: past this, the stick loses too much travel.
pub const MAX_DEADZONE: f32 = 0.3;

/// Settings' drift check (`DriftCheck`): sampling now, and the last check's resting offsets.
#[derive(Debug, Clone, Copy, Default)]
pub struct DriftCheck {
    pub checking: bool,
    pub drift: Option<(f32, f32)>,
}

impl DriftCheck {
    /// `wasTouched`: a worn stick rarely rests this far out; someone was holding it.
    pub fn was_touched(&self) -> bool {
        self.drift.is_some_and(|(l, r)| l.max(r) > 0.5)
    }
}

thread_local! {
    static DRIFT: std::cell::Cell<DriftCheck> = const { std::cell::Cell::new(DriftCheck { checking: false, drift: None }) };
    /// The furthest each stick sat from its centre while the check sampled.
    static WORST: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

pub fn drift_check() -> DriftCheck {
    DRIFT.get()
}

/// `GameController` has no per-unit id, so a fix follows the model.
fn vendor(c: &GCController) -> String {
    // SAFETY: GameController on the main thread.
    unsafe { objc2_game_controller::GCDevice::vendorName(c) }.map_or_else(|| crate::tr::tr("Controller"), |n| n.to_string())
}

/// The deadzones kept (left, right, 0...0.3) and the model they are for.
pub fn saved_deadzone() -> (f32, f32, Option<String>) {
    use crate::mac::settings::{f64 as float, string};
    let dz = |key| (float(key, 0.0) as f32).clamp(0.0, MAX_DEADZONE);
    let model = Some(string(DEADZONE_PAD, "")).filter(|m| !m.is_empty());
    (dz(DEADZONE_LEFT), dz(DEADZONE_RIGHT), model)
}

/// `resetDeadzone`: the fix off for both sticks, the last check forgotten.
pub fn reset_deadzone() {
    use crate::mac::settings::{remove, set_f64};
    set_f64(DEADZONE_LEFT, 0.0);
    set_f64(DEADZONE_RIGHT, 0.0);
    remove(DEADZONE_PAD);
    DRIFT.set(DriftCheck::default());
    reload_options();
}

/// The primary pad's two sticks, how far each is from its centre (0...1).
fn stick_offsets() -> Option<(f32, f32)> {
    // SAFETY: GameController on the main thread.
    unsafe {
        let pad = primary()?.extendedGamepad()?;
        let offset = |s: Retained<objc2_game_controller::GCControllerDirectionPad>| {
            let (x, y) = (s.xAxis().value(), s.yAxis().value());
            x.hypot(y).min(1.0)
        };
        Some((offset(pad.leftThumbstick()), offset(pad.rightThumbstick())))
    }
}

/// `checkDrift`: a second to let go, two seconds of the sticks at rest; a stick that rests off
/// its centre gets a deadzone a little past where it rests. Main thread.
pub fn check_drift() {
    if DRIFT.get().checking || stick_offsets().is_none() {
        return;
    }
    DRIFT.set(DriftCheck { checking: true, drift: None });
    WORST.set((0.0, 0.0));
    let model = primary().map(|c| vendor(&c));
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < end {
            media::apple::window::run_on_main(|| {
                if let Some((l, r)) = stick_offsets() {
                    let (wl, wr) = WORST.get();
                    WORST.set((wl.max(l), wr.max(r)));
                }
            });
            std::thread::sleep(Duration::from_millis(16));
        }
        media::apple::window::run_on_main(move || finish_drift(model));
    });
}

fn finish_drift(model: Option<String>) {
    let worst = WORST.get();
    // A pad that went away mid-check reads nothing; that isn't "no drift".
    let measured = primary().map(|c| vendor(&c));
    if measured.is_none() || measured != model {
        return DRIFT.set(DriftCheck::default());
    }
    let check = DriftCheck { checking: false, drift: Some(worst) };
    DRIFT.set(check);
    if check.was_touched() {
        return;
    }
    // The resting offset plus 15%, or none when it is normal wear.
    let dz = |offset: f32| if offset < 0.1 { 0.0 } else { (offset * 1.15).min(MAX_DEADZONE) };
    let next = (dz(worst.0), dz(worst.1));
    let clean = next == (0.0, 0.0);
    // A clean pad of another model leaves the saved fix for the drifting model alone.
    let (_, _, saved) = saved_deadzone();
    if clean && saved.is_some() && saved != measured {
        return;
    }
    use crate::mac::settings::{remove, set_f64, set_string};
    set_f64(DEADZONE_LEFT, next.0.into());
    set_f64(DEADZONE_RIGHT, next.1.into());
    match (clean, measured) {
        (false, Some(m)) => set_string(DEADZONE_PAD, &m),
        _ => remove(DEADZONE_PAD),
    }
    reload_options();
}

/// `ControllerKind(pad)` of the primary pad, as `buttons::KINDS` names it.
pub fn primary_kind() -> Option<&'static str> {
    // SAFETY: GameController on the main thread.
    let pad = unsafe { primary()?.extendedGamepad()? };
    Some(if pad.downcast_ref::<GCDualSenseGamepad>().is_some() {
        "dualSense"
    } else if pad.downcast_ref::<GCDualShockGamepad>().is_some() {
        "dualShock"
    } else if pad.downcast_ref::<GCXboxGamepad>().is_some() {
        "xbox"
    } else {
        "other"
    })
}

/// The primary pad's name as Settings shows it (`Pad.name`) and whether it is a DualSense; none
/// with no pad.
pub fn status() -> Option<(String, bool)> {
    primary().map(|c| (vendor(&c), is_kind(&c, true)))
}

/// `StickCorrection.zeroingDeadzone`: the centre left out on a pad the drift check hasn't
/// measured.
const ZEROING_DEADZONE: f32 = 0.08;

/// `Controllers.applyDeadzone`: readings inside `dz` become the centre, the rest is stretched so
/// the stick still reaches the edge and small moves just past the deadzone stay small.
fn deadzone(dz: f32, x: &mut i16, y: &mut i16) {
    if dz <= 0.0 {
        return;
    }
    let (fx, fy) = (f32::from(*x) / 32767.0, f32::from(*y) / 32767.0);
    let r = fx.hypot(fy);
    if r <= dz {
        (*x, *y) = (0, 0);
        return;
    }
    let k = (r - dz) / (1.0 - dz) / r;
    let axis = |v: f32| ((v * k).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    (*x, *y) = (axis(fx), axis(fy));
}

#[cfg(test)]
mod tests {
    use super::Battery;

    #[test]
    fn a_battery_is_low_under_a_fifth_as_shown_unless_charging() {
        let at = |level, charging| Battery { name: String::new(), level, charging };
        assert!(at(0.194, false).is_low() && !at(0.196, false).is_low() && !at(0.1, true).is_low());
        assert_eq!((at(0.5, false).symbol(), at(0.5, true).symbol()), ("battery.50percent", "battery.100percent.bolt"));
        assert_eq!(at(0.196, false).percent(), "20%");
    }
}
