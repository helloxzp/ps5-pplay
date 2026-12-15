//! Keys and the mouse as a controller (Quick menu › Keyboard), after the SwiftUI app's
//! `Controllers` and `ButtonMap`: WASD is the left stick, the mouse looks (the right stick),
//! its buttons are R2, L2 and R3, and the keys below are the buttons.
//!
//! While they play, the pointer is held: hidden and still, so the mouse can turn without end.
//! [`hold`] takes it (the game comes up, or a click on it) and gives it back (Option with
//! Command, the quick menu, another app in front, the game ending). Keys with Command are
//! never the game's: they stay Couchjet's and the system's shortcuts.
//!
//! ponytail: one fixed layout (`KeyboardKey.standard`); the SwiftUI app's per-key remapping
//! and look-speed setting are not carried over. Add them with a Settings page for them.

use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2_app_kit::{NSCursor, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
use session::controller::*;

use super::pad;

/// What a key is to the game.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    Button(u32),
    /// A push of the left stick, +y up.
    Stick(f32, f32),
}

/// macOS virtual key codes (`kVK_*`) in the layout common to PC shooters: WASD walks, Space
/// jumps (Cross), Control crouches (Circle), Shift sprints (L3).
fn key(code: u16) -> Option<Does> {
    use Does::{Button, Stick};
    Some(match code {
        13 => Stick(0.0, 1.0),             // W
        0 => Stick(-1.0, 0.0),             // A
        1 => Stick(0.0, -1.0),             // S
        2 => Stick(1.0, 0.0),              // D
        49 => Button(BUTTON_CROSS),        // Space
        14 => Button(BUTTON_BOX),          // E
        12 => Button(BUTTON_PYRAMID),      // Q
        15 | 59 | 62 => Button(BUTTON_MOON), // R, either Control
        56 | 60 => Button(BUTTON_L3),      // either Shift
        48 => Button(BUTTON_TOUCHPAD),     // Tab
        53 => Button(BUTTON_OPTIONS),      // Esc
        126 => Button(BUTTON_DPAD_UP),
        125 => Button(BUTTON_DPAD_DOWN),
        123 => Button(BUTTON_DPAD_LEFT),
        124 => Button(BUTTON_DPAD_RIGHT),
        18 => Button(BUTTON_L1),           // 1
        19 => Button(BUTTON_R1),           // 2
        _ => return None,
    })
}

/// The layout as the quick menu shows it beside its panel: each PS5 button in the catalog's
/// words (games prompt with the button, so it leads), the shape a face button wears, and the
/// keys and clicks that press it. The same layout as [`key`] and [`Held::merge`], by hand.
pub const GUIDE: &[(&str, Option<&str>, &[&str])] = &[
    ("Move", None, &["W", "A", "S", "D"]),
    ("Look", None, &["Mouse"]),
    ("Cross", Some("xmark"), &["Space"]),
    ("Circle", Some("circle"), &["R", "Control"]),
    ("Square", Some("square"), &["E"]),
    ("Triangle", Some("triangle"), &["Q"]),
    ("D-pad up", None, &["Up arrow"]),
    ("D-pad down", None, &["Down arrow"]),
    ("D-pad left", None, &["Left arrow"]),
    ("D-pad right", None, &["Right arrow"]),
    ("L1", None, &["1"]),
    ("R1", None, &["2"]),
    ("L2", None, &["Right click"]),
    ("R2", None, &["Left click"]),
    ("L3 (press left stick)", None, &["Shift"]),
    ("R3 (press right stick)", None, &["Middle click"]),
    ("Options", None, &["Esc"]),
    ("Touchpad press", None, &["Tab"]),
];

const MOUSE_LEFT: u8 = 1;
const MOUSE_RIGHT: u8 = 2;
const MOUSE_MIDDLE: u8 = 4;

/// Mouse movement as the right stick (`MouseLook`). A stick holds a position while a mouse
/// reports movement, so the stick follows the mouse's speed: smoothed over a few reports, then
/// shaped by a curve that starts past the dead zone games keep around centre and eases into
/// the edge. When the mouse stops, the stick is back at centre in about a tenth of a second.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Look {
    /// Smoothed speed in mouse counts per second, +y up.
    vx: f32,
    vy: f32,
}

impl Look {
    /// Speed at which the stick is about three quarters out: a brisk flick.
    const BRISK: f32 = 1200.0;
    /// Where the stick starts once the mouse moves at all.
    const START: f32 = 0.12;
    /// Slower than this (counts per second) is stopped.
    const STILL: f32 = 15.0;
    /// How quickly the smoothed speed follows the mouse, in seconds.
    const SMOOTHING: f32 = 0.02;

    fn stick(self) -> (f32, f32) {
        let speed = self.vx.hypot(self.vy);
        if speed < Self::STILL {
            return (0.0, 0.0);
        }
        let out = Self::START + (1.0 - Self::START) * (speed / Self::BRISK).tanh();
        (self.vx / speed * out, self.vy / speed * out)
    }

    /// Takes the movement seen over the last `dt` seconds (counts, +y up).
    fn step(&mut self, dx: f32, dy: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let k = 1.0 - (-dt / Self::SMOOTHING).exp();
        self.vx += (dx / dt - self.vx) * k;
        self.vy += (dy / dt - self.vy) * k;
        if dx == 0.0 && dy == 0.0 && self.vx.hypot(self.vy) < Self::STILL {
            (self.vx, self.vy) = (0.0, 0.0);
        }
    }
}

/// What the keyboard and mouse hold now.
#[derive(Default)]
struct Held {
    /// The pointer is held and the keys are the game's.
    on: bool,
    /// Key codes held, each once.
    keys: Vec<u16>,
    mouse: u8,
    look: Look,
    /// Mouse movement since the last tick, +y up.
    moved: (f32, f32),
}

static HELD: Mutex<Held> = Mutex::new(Held { on: false, keys: Vec::new(), mouse: 0, look: Look { vx: 0.0, vy: 0.0 }, moved: (0.0, 0.0) });

fn held() -> std::sync::MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

impl Held {
    /// Adds what is held to `state`: buttons are ORed, each trigger takes the further pull and
    /// each stick the further push, so a pad at rest never takes a stick from the keys or the
    /// mouse, nor they from a pad in use (`PadState.merged`).
    fn merge(&self, state: &mut ControllerState) {
        let (mut x, mut y) = (0.0f32, 0.0f32);
        for does in self.keys.iter().filter_map(|&k| key(k)) {
            match does {
                Does::Button(b) => state.buttons |= b,
                Does::Stick(dx, dy) => (x, y) = (x + dx, y + dy),
            }
        }
        // Opposite keys cancel, and a diagonal reaches the edge of the stick's circle, not past it.
        let (x, y) = (x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0));
        let scale = if x != 0.0 && y != 0.0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        further((x * scale, y * scale), &mut state.left_x, &mut state.left_y);
        further(self.look.stick(), &mut state.right_x, &mut state.right_y);
        if self.mouse & MOUSE_LEFT != 0 {
            state.r2 = 255;
        }
        if self.mouse & MOUSE_RIGHT != 0 {
            state.l2 = 255;
        }
        if self.mouse & MOUSE_MIDDLE != 0 {
            state.buttons |= BUTTON_R3;
        }
    }
}

/// `stick` (+y up) onto a pad's axes (+y down) when it is pushed further than they are.
fn further(stick: (f32, f32), x: &mut i16, y: &mut i16) {
    let pushed = f32::from(*x).hypot(f32::from(*y)) / 32767.0;
    if stick.0.hypot(stick.1) > pushed {
        (*x, *y) = ((stick.0 * 32767.0).round() as i16, (-stick.1 * 32767.0).round() as i16);
    }
}

/// What the keys and the mouse hold, onto the state about to be sent.
pub(super) fn merge(state: &mut ControllerState) {
    let h = held();
    if h.on {
        h.merge(state);
    }
}

/// How often the mouse's movement becomes a stick position while the pointer is held.
const TICK: Duration = Duration::from_millis(8);

/// Takes the pointer for the game (`on`), or gives it back and lets go of every key and
/// button on the console. Main thread.
pub fn hold(on: bool) {
    install();
    {
        let mut h = held();
        if h.on == on {
            return;
        }
        *h = Held { on, ..Held::default() };
    }
    // The pointer stays where it is and out of sight while the mouse turns the camera.
    objc2_core_graphics::CGAssociateMouseAndMouseCursorPosition(!on);
    if on {
        NSCursor::hide();
        let _ = std::thread::Builder::new().name("keys".into()).spawn(tick);
    } else {
        NSCursor::unhide();
    }
    pad::send();
}

/// Whether the keys and the mouse are the game's now.
pub fn holding() -> bool {
    held().on
}

/// While the pointer is held: the mouse's movement since the last tick into the look stick,
/// and the state sent, so the stick comes back to centre when the mouse stops.
fn tick() {
    let mut last = Instant::now();
    loop {
        std::thread::sleep(TICK);
        let now = Instant::now();
        {
            let mut h = held();
            if !h.on {
                return;
            }
            let (dx, dy) = std::mem::take(&mut h.moved);
            h.look.step(dx, dy, (now - last).as_secs_f32());
        }
        last = now;
        pad::send();
    }
}

/// Once: the keys and the mouse of this app's windows pass through here before the windows
/// see them. While the pointer is held they are the game's and go no further.
fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mask = NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::FlagsChanged
            | NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::RightMouseDown
            | NSEventMask::RightMouseUp
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp
            | NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDragged
            | NSEventMask::ScrollWheel;
        let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit passes a live event for the length of the call.
            if taken(unsafe { event.as_ref() }) { std::ptr::null_mut() } else { event.as_ptr() }
        });
        // SAFETY: a block of the signature AppKit expects; the monitor lives as long as the app.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
        std::mem::forget(monitor);
    });
}

/// Handles `event` while the pointer is held; true when the game took it.
fn taken(event: &NSEvent) -> bool {
    if !holding() {
        return false;
    }
    let flags = event.modifierFlags();
    let command = flags.contains(NSEventModifierFlags::Command);
    // Option with Command gives the pointer back; anything with Command is a shortcut.
    if command && flags.contains(NSEventModifierFlags::Option) {
        hold(false);
        return false;
    }
    let kind = event.r#type();
    let mut h = held();
    let mouse = |h: &mut Held, bit: u8, down: bool| if down { h.mouse |= bit } else { h.mouse &= !bit };
    match kind {
        NSEventType::KeyDown | NSEventType::KeyUp if command => return false,
        NSEventType::KeyDown | NSEventType::KeyUp => {
            let code = event.keyCode();
            h.keys.retain(|&k| k != code);
            if kind == NSEventType::KeyDown {
                h.keys.push(code);
            }
        }
        // Shift and Control come as a change of the flags, with the key that changed.
        NSEventType::FlagsChanged => {
            let code = event.keyCode();
            let down = match code {
                56 | 60 => flags.contains(NSEventModifierFlags::Shift),
                59 | 62 => flags.contains(NSEventModifierFlags::Control),
                _ => return false,
            };
            h.keys.retain(|&k| k != code);
            if down {
                h.keys.push(code);
            }
        }
        NSEventType::LeftMouseDown | NSEventType::LeftMouseUp => mouse(&mut h, MOUSE_LEFT, kind == NSEventType::LeftMouseDown),
        NSEventType::RightMouseDown | NSEventType::RightMouseUp => mouse(&mut h, MOUSE_RIGHT, kind == NSEventType::RightMouseDown),
        NSEventType::OtherMouseDown | NSEventType::OtherMouseUp => mouse(&mut h, MOUSE_MIDDLE, kind == NSEventType::OtherMouseDown),
        NSEventType::MouseMoved | NSEventType::LeftMouseDragged | NSEventType::RightMouseDragged | NSEventType::OtherMouseDragged => {
            // AppKit's y grows downward here; the stick's grows upward.
            h.moved.0 += event.deltaX() as f32;
            h.moved.1 -= event.deltaY() as f32;
            return true;
        }
        _ => return true,
    }
    drop(h);
    pad::send();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(keys: &[u16], mouse: u8) -> ControllerState {
        let mut state = ControllerState::default();
        Held { on: true, keys: keys.to_vec(), mouse, ..Held::default() }.merge(&mut state);
        state
    }

    #[test]
    fn wasd_is_the_left_stick_with_up_negative_and_diagonals_on_the_circle() {
        assert_eq!((with(&[13], 0).left_x, with(&[13], 0).left_y), (0, -32767), "W pushes up");
        assert_eq!((with(&[2], 0).left_x, with(&[2], 0).left_y), (32767, 0), "D pushes right");
        let diagonal = with(&[13, 2], 0);
        assert_eq!((diagonal.left_x, diagonal.left_y), (23170, -23170));
        assert_eq!((with(&[0, 2], 0).left_x, with(&[13, 1], 0).left_y), (0, 0), "opposite keys cancel");
    }

    #[test]
    fn keys_and_mouse_buttons_are_the_pads_buttons_and_triggers() {
        let s = with(&[49, 56, 126, 18], MOUSE_LEFT | MOUSE_MIDDLE);
        assert_eq!(s.buttons, BUTTON_CROSS | BUTTON_L3 | BUTTON_DPAD_UP | BUTTON_L1 | BUTTON_R3);
        assert_eq!((s.l2, s.r2), (0, 255));
        assert_eq!(with(&[], MOUSE_RIGHT).l2, 255);
        assert_eq!(with(&[99], 0), ControllerState::default(), "a key with no button does nothing");
    }

    #[test]
    fn a_pad_pushed_further_keeps_its_stick() {
        let mut state = ControllerState { left_x: 32767, ..ControllerState::default() };
        Held { on: true, keys: vec![13, 2], ..Held::default() }.merge(&mut state);
        assert_eq!((state.left_x, state.left_y), (32767, 0), "the pad's full push wins over the keys' diagonal");
    }

    #[test]
    fn the_look_stick_follows_the_mouses_speed_and_comes_back_when_it_stops() {
        let mut look = Look::default();
        for _ in 0..30 {
            look.step(10.0, 0.0, 0.008);
        }
        let (x, y) = look.stick();
        assert!(x > 0.7 && x < 1.0 && y == 0.0, "a brisk move right: {x}, {y}");
        for _ in 0..15 {
            look.step(0.0, 0.0, 0.008);
        }
        assert_eq!(look.stick(), (0.0, 0.0), "at rest again within about a tenth of a second");
    }
}
