//! Game controllers: their input to the session ([`pad`]), the battery a DualSense reports
//! itself ([`dualsense`]) or over Bluetooth ([`bluetooth`]), and the game's rumble and trigger
//! effects back to them ([`feedback`]). The keyboard and the mouse play as one too ([`keys`]).

mod bluetooth;
pub mod buttons;
mod dualsense;
pub mod feedback;
pub mod keys;
pub mod pad;
