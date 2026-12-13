//! Game controllers (GameController) to the session: buttons, sticks and triggers.
//!
//! ponytail: no touchpad, motion, rumble or adaptive triggers yet, and the PS button is the home
//! button as the system reports it (the SwiftUI app's `Controllers` also handles a home button
//! the system keeps). Add them as the stream window takes over from SwiftUI.

use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_game_controller::{
    GCController, GCControllerButtonInput, GCControllerElement, GCDualSenseGamepad, GCDualShockGamepad,
    GCExtendedGamepad, GCSystemGestureState,
};
use rp_core::Session;
use rp_media::apple::window::run_on_main;
use rp_proto::controller::*;

/// The session the controllers drive, while there is one.
static SESSION: Mutex<Option<Arc<Session>>> = Mutex::new(None);
/// The pad's last state, and the buttons the screen holds down on top of it (`tap`).
static PAD: Mutex<(Option<ControllerState>, u32)> = Mutex::new((None, 0));

pub fn set_session(session: Option<Arc<Session>>) {
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = session;
}

/// Sends the pad's state with the screen's buttons on it.
fn send() {
    let (last, held) = *PAD.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = last.unwrap_or_default();
    state.buttons |= held;
    if let Some(session) = &*SESSION.lock().unwrap_or_else(|e| e.into_inner()) {
        session.set_controller(&state);
    }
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

/// Main thread.
pub fn battery() -> Option<Battery> {
    use objc2_game_controller::{GCDevice, GCDeviceBatteryState};
    // SAFETY: GameController on the main thread.
    unsafe {
        let controller = GCController::controllers().firstObject()?;
        let battery = controller.battery()?;
        Some(Battery {
            name: controller.vendorName().map(|n| n.to_string()).unwrap_or_default(),
            level: battery.batteryLevel(),
            charging: battery.batteryState() == GCDeviceBatteryState::Charging,
        })
    }
}

/// Looks for controllers every second from now on, and sends each one's state as it changes.
pub fn watch() {
    // SAFETY: a class property, set before any controller is used.
    unsafe { GCController::setShouldMonitorBackgroundEvents(true) };
    std::thread::spawn(|| {
        loop {
            run_on_main(attach);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

thread_local! {
    /// The gamepads given a handler, so a controller is set up once.
    static SEEN: std::cell::RefCell<Vec<Retained<GCExtendedGamepad>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Main thread: gives every gamepad not seen yet its handler.
fn attach() {
    // SAFETY: GameController on the main thread, its handlers' queue.
    unsafe {
        for controller in GCController::controllers() {
            let Some(pad) = controller.extendedGamepad() else { continue };
            if SEEN.with_borrow(|seen| seen.contains(&pad)) {
                continue;
            }
            if let Some(home) = pad.buttonHome() {
                home.setPreferredSystemGestureState(GCSystemGestureState::Disabled);
            }
            let handler = RcBlock::new(|pad: NonNull<GCExtendedGamepad>, _: NonNull<GCControllerElement>| {
                PAD.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(state(pad.as_ref()));
                send();
            });
            pad.setValueChangedHandler(RcBlock::as_ptr(&handler));
            SEEN.with_borrow_mut(|seen| seen.push(pad));
        }
    }
}

/// The pad as the console reads it. Up is negative on the console's sticks, positive here.
fn state(pad: &GCExtendedGamepad) -> ControllerState {
    // SAFETY: reads of the pad's elements, on the main thread (its handlers' queue).
    unsafe { read(pad) }
}

/// # Safety
/// On the main thread.
#[allow(unsafe_op_in_unsafe_fn)] // every line is a GameController getter
unsafe fn read(pad: &GCExtendedGamepad) -> ControllerState {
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
    let mut buttons = 0;
    for (bit, on) in [
        (BUTTON_CROSS, pressed(Some(pad.buttonA()))),
        (BUTTON_MOON, pressed(Some(pad.buttonB()))),
        (BUTTON_BOX, pressed(Some(pad.buttonX()))),
        (BUTTON_PYRAMID, pressed(Some(pad.buttonY()))),
        (BUTTON_DPAD_LEFT, pressed(Some(dpad.left()))),
        (BUTTON_DPAD_RIGHT, pressed(Some(dpad.right()))),
        (BUTTON_DPAD_UP, pressed(Some(dpad.up()))),
        (BUTTON_DPAD_DOWN, pressed(Some(dpad.down()))),
        (BUTTON_L1, pressed(Some(pad.leftShoulder()))),
        (BUTTON_R1, pressed(Some(pad.rightShoulder()))),
        (BUTTON_L3, pressed(pad.leftThumbstickButton())),
        (BUTTON_R3, pressed(pad.rightThumbstickButton())),
        (BUTTON_OPTIONS, pressed(Some(pad.buttonMenu()))),
        (BUTTON_SHARE, pressed(pad.buttonOptions())),
        (BUTTON_TOUCHPAD, pressed(touchpad)),
        (BUTTON_PS, pressed(pad.buttonHome())),
    ] {
        if on {
            buttons |= bit;
        }
    }
    let (left, right) = (pad.leftThumbstick(), pad.rightThumbstick());
    ControllerState {
        buttons,
        l2: trigger(pad.leftTrigger().value()),
        r2: trigger(pad.rightTrigger().value()),
        left_x: axis(left.xAxis().value()),
        left_y: axis(-left.yAxis().value()),
        right_x: axis(right.xAxis().value()),
        right_y: axis(-right.yAxis().value()),
        ..ControllerState::default()
    }
}
