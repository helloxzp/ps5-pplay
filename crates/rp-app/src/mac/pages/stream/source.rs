//! What a game window plays, whatever brings it there: a PlayStation (rp-core's Remote Play
//! session), a clip from disk, and next a PC through GameStream (rp-gamestream). The window,
//! the controllers and the sound talk to a [`Stream`] (rp-session's) only; each protocol is one
//! implementation, and [`Connect`] starts it (again, on Try Again).

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub use rp_session::{ControllerState, Kind, Picture, Stream};

use super::window::StreamWindow;

/// Starts a stream into the window.
pub type Connect = Box<dyn Fn(&StreamWindow) -> Result<Arc<dyn Stream>, String>>;

/// A clip looped from disk (`couchjet --clip`): the window without a console. Only stops.
pub struct Clip(pub Mutex<Sender<()>>);

impl Stream for Clip {
    fn stop(&self) {
        let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }

    fn set_controller(&self, _: &ControllerState) {}

    fn set_sound(&self, _: bool, _: f32) {}

    fn set_haptics(&self, _: bool, _: f32) {}

    fn change_picture(&self, _: Picture) -> Result<(), String> {
        Err("a clip has one picture".into())
    }

    fn rest(&self) -> Result<(), String> {
        Err("a clip has no console".into())
    }

    fn kind(&self) -> Kind {
        Kind::Other
    }
}
