//! What a pad's state needs beyond what the app reads off the pad: a touch id for each finger
//! for as long as it stays down, and the pose fused from gyro and accel. One per stream, shared
//! by every shell (ffi for the SwiftUI apps, app on the Mac).

use crate::proto::controller::{ControllerState, TOUCHES_MAX};
use crate::proto::discovery::Console;

use crate::orientation::Orientation;

/// A finger on the touchpad: which of the pad's touch slots, and where, 0...1 from the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finger {
    pub slot: u8,
    pub x: f32,
    pub y: f32,
}

/// Per-stream controller state the app doesn't read: touch ids and the fused pose.
pub struct PadTrack {
    touchpad: Touchpad,
    orientation: Orientation,
    started: std::time::Instant,
}

impl Default for PadTrack {
    fn default() -> Self {
        Self { touchpad: Touchpad::default(), orientation: Orientation::default(), started: std::time::Instant::now() }
    }
}

impl PadTrack {
    /// Fills `state`'s touches from `fingers` (the fingers down now) and its pose from its gyro
    /// and accel when `motion` (the app read the pad's motion); without it the pose is idle and
    /// the next sample starts a fresh one.
    pub fn apply(&mut self, fingers: &[Finger], console: Console, motion: bool, state: &mut ControllerState) {
        self.touchpad.apply(fingers, console, state);
        if motion {
            let now_us = self.started.elapsed().as_micros() as u64;
            state.orient = self.orientation.update(state.gyro, state.accel, now_us);
        } else {
            // Motion stopped (focus lost, input released): the next sample starts a fresh pose.
            self.orientation = Orientation::default();
        }
    }
}

/// The far corner of the console's touchpad grid, which touch positions are scaled to:
/// DualShock 4 on a PS4, DualSense on a PS5 (picked by the console's target).
fn touch_max(console: Console) -> (f32, f32) {
    match console {
        Console::Ps4 => (1920.0, 942.0),
        Console::Ps5 => (1919.0, 1079.0),
    }
}

/// Gives each finger a touch id for as long as it stays down; the app only sends positions.
#[derive(Default)]
struct Touchpad {
    state: ControllerState,
    ids: [Option<u8>; TOUCHES_MAX],
}

impl Touchpad {
    fn apply(&mut self, fingers: &[Finger], console: Console, out: &mut ControllerState) {
        let (max_x, max_y) = touch_max(console);
        for (slot, id) in self.ids.iter_mut().enumerate() {
            let now = fingers.iter().find(|t| usize::from(t.slot) == slot).map(|t| {
                // NaN becomes 0 in the casts.
                ((t.x.clamp(0.0, 1.0) * max_x).round() as u16, (t.y.clamp(0.0, 1.0) * max_y).round() as u16)
            });
            match (*id, now) {
                (None, Some((x, y))) => *id = self.state.start_touch(x, y),
                (Some(i), Some((x, y))) => self.state.set_touch_pos(i, x, y),
                (Some(i), None) => {
                    self.state.stop_touch(i);
                    *id = None;
                }
                (None, None) => {}
            }
        }
        out.touches = self.state.touches;
        out.touch_id_next = self.state.touch_id_next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(slot: u8, x: f32, y: f32) -> Finger {
        Finger { slot, x, y }
    }

    #[test]
    fn a_finger_keeps_its_touch_id_until_it_lifts() {
        let mut pad = Touchpad::default();
        let mut out = ControllerState::idle();
        pad.apply(&[touch(0, 0.5, 0.0)], Console::Ps4, &mut out);
        let first = out.touches[0];
        assert!(first.active);
        assert_eq!((first.x, first.y), (960, 0));

        pad.apply(&[touch(0, 1.0, 1.0), touch(1, 0.0, 0.5)], Console::Ps4, &mut out);
        assert_eq!(out.touches[0].id, first.id);
        assert_eq!((out.touches[0].x, out.touches[0].y), (1920, 942));
        assert!(out.touches[1].active);
        assert_ne!(out.touches[1].id, first.id);

        pad.apply(&[touch(1, 0.0, 0.5)], Console::Ps4, &mut out);
        assert!(!out.touches[0].active);
        assert!(out.touches[1].active);

        // A new touch is a new finger to the console.
        pad.apply(&[touch(0, 0.2, 0.2), touch(1, 0.0, 0.5)], Console::Ps4, &mut out);
        assert!(out.touches[0].active);
        assert_ne!(out.touches[0].id, first.id);
    }

    #[test]
    fn out_of_range_touch_positions_clamp_to_the_pad() {
        let mut pad = Touchpad::default();
        let mut out = ControllerState::idle();
        pad.apply(&[touch(0, -3.0, f32::NAN), touch(7, 0.5, 0.5)], Console::Ps5, &mut out);
        assert_eq!((out.touches[0].x, out.touches[0].y), (0, 0));
        assert!(!out.touches[1].active, "slots past the second finger are ignored");
    }

    #[test]
    fn touch_reaches_each_consoles_far_corner() {
        let corner = |console| {
            let mut out = ControllerState::idle();
            Touchpad::default().apply(&[touch(0, 1.0, 1.0)], console, &mut out);
            (out.touches[0].x, out.touches[0].y)
        };
        assert_eq!(corner(Console::Ps5), (1919, 1079));
        assert_eq!(corner(Console::Ps4), (1920, 942));
    }
}
