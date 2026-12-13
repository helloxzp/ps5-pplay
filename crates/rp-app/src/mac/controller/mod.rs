//! Game controllers: their input to the session ([`pad`]), the battery a DualSense reports
//! itself ([`dualsense`]) or over Bluetooth ([`bluetooth`]), and the game's rumble and trigger
//! effects back to them ([`feedback`]).

mod bluetooth;
mod dualsense;
pub mod feedback;
pub mod pad;
