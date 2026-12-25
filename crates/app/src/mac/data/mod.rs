//! What the app keeps and reads: the settings ([`settings`]), the consoles and each one's
//! stream settings and backdrop ([`consoles`], [`profile`], [`backdrop`]), the PSN sign-in ([`psn`]) and the
//! diagnostics report ([`report`]).

pub mod backdrop;
pub mod consoles;
pub mod profile;
pub mod psn;
pub mod report;
pub mod settings;
pub mod stutter;
