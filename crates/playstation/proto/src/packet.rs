//! What every Takion packet layer shares: packet types, the wire MAC size, serial-number
//! arithmetic and key position reconstruction. A leaf module: it imports nothing from the crate.

pub const PACKET_TYPE_CONTROL: u8 = 0;
pub const PACKET_TYPE_FEEDBACK_HISTORY: u8 = 1;
pub const PACKET_TYPE_VIDEO: u8 = 2;
pub const PACKET_TYPE_AUDIO: u8 = 3;
pub const PACKET_TYPE_HANDSHAKE: u8 = 4;
pub const PACKET_TYPE_CONGESTION: u8 = 5;
pub const PACKET_TYPE_FEEDBACK_STATE: u8 = 6;
pub const PACKET_TYPE_CLIENT_INFO: u8 = 8;
pub const PACKET_BASE_TYPE_MASK: u8 = 0x0f;
/// GMAC bytes carried on the wire.
pub const GMAC_SIZE: usize = 4;

/// Big-endian reads from the front of `b`. Panic when `b` is too short, like indexing.
pub(crate) fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

pub(crate) fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

// ---------------------------------------------------------------------------------------------
// Serial-number arithmetic (RFC 1982). Exactly half the space apart is neither
// less nor greater.

pub fn seq16_lt(a: u16, b: u16) -> bool {
    if a == b {
        return false;
    }
    let d = b as i32 - a as i32;
    (a < b && d < 0x8000) || (a > b && -d > 0x8000)
}

pub fn seq16_gt(a: u16, b: u16) -> bool {
    if a == b {
        return false;
    }
    let d = b as i32 - a as i32;
    (a < b && d > 0x8000) || (a > b && -d < 0x8000)
}

pub fn seq32_lt(a: u32, b: u32) -> bool {
    if a == b {
        return false;
    }
    let d = b as i64 - a as i64;
    (a < b && d < 0x8000_0000) || (a > b && -d > 0x8000_0000)
}

pub fn seq32_gt(a: u32, b: u32) -> bool {
    if a == b {
        return false;
    }
    let d = b as i64 - a as i64;
    (a < b && d > 0x8000_0000) || (a > b && -d < 0x8000_0000)
}

// ---------------------------------------------------------------------------------------------
// Key position reconstruction

/// Rebuilds the 64-bit GCM key position from the 32-bit field carried in packets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyState {
    prev: u64,
}

impl KeyState {
    pub fn new() -> Self {
        Self { prev: 0 }
    }

    /// Extend `low` to 64 bits; store it only if `commit` (after the MAC verified).
    pub fn request_pos(&mut self, low: u32, commit: bool) -> u64 {
        let prev_low = self.prev as u32;
        let mut high = (self.prev >> 32) as u32;
        if seq32_gt(low, prev_low) && low < prev_low {
            high = high.wrapping_add(1);
        } else if seq32_lt(low, prev_low) && low > prev_low && high != 0 {
            high -= 1;
        }
        let res = ((high as u64) << 32) | low as u64;
        if commit {
            self.prev = res;
        }
        res
    }

    pub fn commit(&mut self, pos: u64) {
        self.prev = pos;
    }
}
