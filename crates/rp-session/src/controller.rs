//! A controller's state: buttons, sticks, triggers, touchpad and motion, in a DualSense's own
//! terms. Each protocol encodes it for its wire (rp-proto's `controller` for Remote Play).
//! Pure: no sockets, no clocks, no heap.

pub const BUTTON_CROSS: u32 = 1 << 0;
pub const BUTTON_MOON: u32 = 1 << 1;
pub const BUTTON_BOX: u32 = 1 << 2;
pub const BUTTON_PYRAMID: u32 = 1 << 3;
pub const BUTTON_DPAD_LEFT: u32 = 1 << 4;
pub const BUTTON_DPAD_RIGHT: u32 = 1 << 5;
pub const BUTTON_DPAD_UP: u32 = 1 << 6;
pub const BUTTON_DPAD_DOWN: u32 = 1 << 7;
pub const BUTTON_L1: u32 = 1 << 8;
pub const BUTTON_R1: u32 = 1 << 9;
pub const BUTTON_L3: u32 = 1 << 10;
pub const BUTTON_R3: u32 = 1 << 11;
pub const BUTTON_OPTIONS: u32 = 1 << 12;
pub const BUTTON_SHARE: u32 = 1 << 13;
pub const BUTTON_TOUCHPAD: u32 = 1 << 14;
pub const BUTTON_PS: u32 = 1 << 15;
/// Number of digital buttons in `buttons`.
pub const BUTTONS_COUNT: u32 = 16;
/// Analog trigger ids for Remote Play's history events; never set in `buttons`.
pub const ANALOG_BUTTON_L2: u32 = 1 << 16;
pub const ANALOG_BUTTON_R2: u32 = 1 << 17;

/// Maximum simultaneous touches.
pub const TOUCHES_MAX: usize = 2;
const TOUCH_ID_MASK: u8 = 0x7f;

/// One touchpad finger. The wire encodes "up" as `id == -1`; here that is `active == false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Touch {
    pub active: bool,
    /// 0..=127, only meaningful while `active`.
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

impl Touch {
    /// Signed wire id: -1 when up.
    pub fn id_i8(&self) -> i8 {
        if self.active {
            self.id as i8
        } else {
            -1
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControllerState {
    /// Bitmask of `BUTTON_*`.
    pub buttons: u32,
    pub l2: u8,
    pub r2: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
    pub touch_id_next: u8,
    pub touches: [Touch; TOUCHES_MAX],
    pub gyro: [f32; 3],
    pub accel: [f32; 3],
    /// Quaternion x, y, z, w.
    pub orient: [f32; 4],
}

impl Default for ControllerState {
    /// Idle state: accel (0,1,0), orientation identity.
    fn default() -> Self {
        Self {
            buttons: 0,
            l2: 0,
            r2: 0,
            left_x: 0,
            left_y: 0,
            right_x: 0,
            right_y: 0,
            touch_id_next: 0,
            touches: [Touch::default(); TOUCHES_MAX],
            gyro: [0.0; 3],
            accel: [0.0, 1.0, 0.0],
            orient: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

const F_EPS: f32 = 0.0000001;

fn f_eq(a: f32, b: f32) -> bool {
    !(a < b - F_EPS || a > b + F_EPS)
}

fn fs_eq(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| f_eq(*a, *b))
}

impl ControllerState {
    /// Idle state, the same as [`Default`].
    pub fn idle() -> Self {
        Self::default()
    }

    /// Starts a touch: returns the new touch id, or `None` if both slots are used.
    pub fn start_touch(&mut self, x: u16, y: u16) -> Option<u8> {
        for t in &mut self.touches {
            if !t.active {
                t.active = true;
                t.id = self.touch_id_next;
                self.touch_id_next = self.touch_id_next.wrapping_add(1) & TOUCH_ID_MASK;
                t.x = x;
                t.y = y;
                return Some(t.id);
            }
        }
        None
    }

    /// Ends the touch with this id.
    pub fn stop_touch(&mut self, id: u8) {
        if let Some(t) = self.touches.iter_mut().find(|t| t.active && t.id == id) {
            t.active = false;
        }
    }

    /// Moves the touch with this id (id is masked to 7 bits).
    pub fn set_touch_pos(&mut self, id: u8, x: u16, y: u16) {
        let id = id & TOUCH_ID_MASK;
        if let Some(t) = self.touches.iter_mut().find(|t| t.active && t.id == id) {
            t.x = x;
            t.y = y;
        }
    }

    /// Floats compare with a 1e-7 tolerance, inactive touch
    /// positions are ignored. Differs from `==`, which is exact.
    pub fn equals(&self, o: &Self) -> bool {
        if self.buttons != o.buttons
            || self.l2 != o.l2
            || self.r2 != o.r2
            || !self.sticks_eq(o)
        {
            return false;
        }
        for (a, b) in self.touches.iter().zip(&o.touches) {
            if a.id_i8() != b.id_i8() {
                return false;
            }
            if a.active && (a.x != b.x || a.y != b.y) {
                return false;
            }
        }
        self.motion_eq(o)
    }

    fn sticks_eq(&self, o: &Self) -> bool {
        self.left_x == o.left_x
            && self.left_y == o.left_y
            && self.right_x == o.right_x
            && self.right_y == o.right_y
    }

    fn motion_eq(&self, o: &Self) -> bool {
        fs_eq(&self.gyro, &o.gyro) && fs_eq(&self.accel, &o.accel) && fs_eq(&self.orient, &o.orient)
    }

    /// `controller_state_equals_for_feedback_state`: sticks and motion only.
    pub fn feedback_state_eq(&self, o: &Self) -> bool {
        self.sticks_eq(o) && self.motion_eq(o)
    }

    /// Union of two controllers. Motion is taken whole from `a` if it
    /// differs from the idle motion values, else whole from `b`.
    pub fn or(a: &Self, b: &Self) -> Self {
        fn max_abs(a: i16, b: i16) -> i16 {
            if (a as i32).abs() > (b as i32).abs() {
                a
            } else {
                b
            }
        }
        let mut out = Self {
            buttons: a.buttons | b.buttons,
            l2: a.l2.max(b.l2),
            r2: a.r2.max(b.r2),
            left_x: max_abs(a.left_x, b.left_x),
            left_y: max_abs(a.left_y, b.left_y),
            right_x: max_abs(a.right_x, b.right_x),
            right_y: max_abs(a.right_y, b.right_y),
            touch_id_next: 0,
            ..Self::default()
        };
        for i in 0..TOUCHES_MAX {
            out.touches[i] = if a.touches[i].active {
                a.touches[i]
            } else if b.touches[i].active {
                b.touches[i]
            } else {
                Touch::default()
            };
        }
        let chooser = !fs_eq(&a.gyro, &[0.0; 3]) || !fs_eq(&a.accel, &[0.0, 1.0, 0.0]);
        let src = if chooser { a } else { b };
        out.gyro = src.gyro;
        out.accel = src.accel;
        out.orient = src.orient;
        out
    }
}
