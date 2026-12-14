//! What a game window plays, whatever brings it there: a PlayStation (rp-core's Remote Play
//! session), a clip from disk, and next a PC through GameStream (rp-gamestream). The window,
//! the controllers and the sound talk to a [`Stream`] only; each protocol is one implementation,
//! and [`Connect`] starts it (again, on Try Again).

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use rp_proto::controller::ControllerState;
use rp_proto::discovery::Console;

use super::window::StreamWindow;

pub trait Stream: Send + Sync {
    /// Ends it. The end comes back to the window as the protocol reports it.
    fn stop(&self);
    /// The controller as it is now.
    fn set_controller(&self, state: &ControllerState);
    fn set_sound(&self, muted: bool, volume: f32);
    /// The controller's own haptics (a DualSense on USB) at `gain`, or rumble instead.
    fn set_haptics(&self, on: bool, gain: f32);
    /// Restarts into another picture (size, HDR).
    fn change_picture(&self, picture: rp_core::Picture) -> Result<(), String>;
    /// Puts the machine to sleep (a PlayStation's rest mode), then ends.
    fn rest(&self) -> Result<(), String>;
    /// The PlayStation it is, for its touchpad and its menus; `None` for anything else.
    fn console(&self) -> Option<Console>;
}

/// Starts a stream into the window.
pub type Connect = Box<dyn Fn(&StreamWindow) -> Result<Arc<dyn Stream>, String>>;

impl Stream for rp_core::Session {
    fn stop(&self) {
        rp_core::Session::stop(self);
    }

    fn set_controller(&self, state: &ControllerState) {
        rp_core::Session::set_controller(self, state);
    }

    fn set_sound(&self, muted: bool, volume: f32) {
        self.set_audio_muted(muted);
        self.set_audio_volume(volume);
    }

    fn set_haptics(&self, on: bool, gain: f32) {
        self.set_haptics_enabled(on);
        self.set_haptics_gain(gain);
    }

    fn change_picture(&self, picture: rp_core::Picture) -> Result<(), String> {
        rp_core::Session::change_picture(self, picture).map_err(|e| e.to_string())
    }

    fn rest(&self) -> Result<(), String> {
        rp_core::Session::rest(self).map_err(|e| e.to_string())
    }

    fn console(&self) -> Option<Console> {
        Some(rp_core::Session::console(self))
    }
}

/// A clip looped from disk (`couchjet --clip`): the window without a console. Only stops.
pub struct Clip(pub Mutex<Sender<()>>);

impl Stream for Clip {
    fn stop(&self) {
        let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }

    fn set_controller(&self, _: &ControllerState) {}

    fn set_sound(&self, _: bool, _: f32) {}

    fn set_haptics(&self, _: bool, _: f32) {}

    fn change_picture(&self, _: rp_core::Picture) -> Result<(), String> {
        Err("a clip has one picture".into())
    }

    fn rest(&self) -> Result<(), String> {
        Err("a clip has no console".into())
    }

    fn console(&self) -> Option<Console> {
        None
    }
}
