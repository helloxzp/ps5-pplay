//! What a running stream is to the app, whatever protocol brings it there: a PlayStation
//! through Remote Play (playstation), a PC through GameStream (moonlight), a clip from disk.
//!
//! The game window, the controllers and the sound talk to a [`Stream`] and listen to
//! [`SessionEvent`]s; each protocol is one implementation of the trait that sends those
//! events. How a stream is found, paired and started stays with its protocol: that differs
//! too much to share.

pub mod controller;
pub mod feedback;
pub mod netcheck;

use std::fmt;

pub use controller::ControllerState;
pub use netcheck::{Fix, Grade, Link, NetCheck};

/// A running stream.
pub trait Stream: Send + Sync {
    /// Ends it. The end comes back as [`SessionEvent::Ended`].
    fn stop(&self);
    /// The controller as it is now.
    fn set_controller(&self, state: &ControllerState);
    fn set_sound(&self, muted: bool, volume: f32);
    /// The controller's own haptics (a DualSense on USB) at `gain`, or rumble instead.
    fn set_haptics(&self, on: bool, gain: f32);
    /// Whether anyone can see the picture. While not, frames are decoded but neither drawn nor
    /// counted as dropped.
    fn set_visible(&self, _visible: bool) {}
    /// Restarts into another picture (size, HDR).
    fn change_picture(&self, picture: Picture) -> Result<(), String>;
    /// Puts the machine to sleep (a PlayStation's rest mode), then ends.
    fn rest(&self) -> Result<(), String>;
    /// What is on the other end, for what only that machine has (a touchpad, its menus).
    fn kind(&self) -> Kind;
}

/// What a [`Stream`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ps4,
    Ps5,
    /// Not a console: a clip, a PC.
    Other,
}

/// Video codec preference and what the host delivered. HDR is H265 with the HDR flag of the
/// protocol's own start parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionStats {
    pub rtt_ms: f32,
    pub fps_net: f32,
    pub fps_presented: f32,
    /// Of `fps_presented`, the frames made between real ones (smoother motion).
    pub fps_generated: f32,
    pub mbps: f32,
    pub loss_pct: f32,
    /// Frames of the stream that never reached the screen, since the session began: the sum of
    /// the three counts below.
    pub frames_dropped: u64,
    /// Lost on the network: a frame that never fully arrived or that FEC could not rebuild, and
    /// the frames held back after it because they predict from it. A lower bound: one loss that
    /// spans several frames (one corrupt report for a frame-index gap) counts as one.
    pub frames_lost_network: u64,
    /// Late: decoded, then replaced by a newer frame before the display took it. Frames that
    /// arrive bunched (jitter) end here; so does a stream faster than the display.
    pub frames_late: u64,
    /// Dropped at the display: no free buffer, held back until the next IDR after such a drop,
    /// skipped by the decoder, or no drawable in time.
    pub frames_dropped_display: u64,
    pub assembly_ms: f32,
    pub decode_ms: f32,
    pub glass_ms: f32,
    /// Smoother motion is held back because this machine makes generated frames too slowly
    /// (media's `SinkStats::framegen_behind`): set at the first slow run, cleared after
    /// about ten seconds of keeping up.
    pub framegen_behind: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Waking,
    Connecting,
    /// What the host accepted. `hdr`: the accepted attempt was H.265 HDR, whatever was
    /// asked first. Sent again by each attempt that comes up.
    Streaming { width: u32, height: u32, codec: Codec, hdr: bool },
    /// Link dropped, retrying.
    Reconnecting,
    /// The console asks for its 4-digit login passcode before it starts the session. Answer
    /// with playstation's `Session::submit_passcode`, or cancel with [`Stream::stop`]. `wrong`: the
    /// last passcode sent was refused. Ends with an error if nothing is sent within 3 minutes of
    /// this request (each request, so each wrong passcode, restarts the 3 minutes).
    PasscodeNeeded { wrong: bool },
    /// About 2 Hz.
    Stats(SessionStats),
    /// The connection verdict, once per stream that ran long enough (about 6 s after its
    /// first frame). A reconnect or restart measures again; until then the last one is stale.
    NetCheck(NetCheck),
    /// Remote Play: DATA type 7.
    Rumble(feedback::Rumble),
    /// Remote Play: DATA type 11, raw.
    Triggers(feedback::TriggerEffects),
    /// Always the last event.
    Ended { error: Option<SessionError> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    Unreachable,
    CannotWake,
    Busy,
    RemotePlayOff,
    ConnectionLost,
    Other(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable => f.write_str("console unreachable"),
            Self::CannotWake => f.write_str("console did not wake from rest mode"),
            Self::Busy => f.write_str("console busy: another Remote Play session is active"),
            Self::RemotePlayOff => f.write_str("Remote Play is off on the console"),
            Self::ConnectionLost => f.write_str("connection lost"),
            Self::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for SessionError {}

/// Called from one dedicated event thread of the protocol (never its receive or decode
/// thread). Must return quickly.
pub trait EventSink: Send + Sync + 'static {
    fn on_event(&self, event: SessionEvent);
}

/// What [`Stream::change_picture`] asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    /// 540 | 720 | 1080 | 1440 | 2160.
    pub height: u32,
    /// 50 Mbps at 1080p instead of the 30 Mbps preset (playstation's `SessionConfig::high_quality`).
    pub high_quality: bool,
    /// PS5 only; implies H265Hdr.
    pub hdr: bool,
}
