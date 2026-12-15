//! PlayStation Remote Play, whole: the one package an app depends on for it, beside
//! gamestream for a PC. Both bring a stream to the app as session describes one.
//!
//! Three crates stay behind this one, each with its own boundary the compiler keeps:
//! - the session engine, at the root: [`Session`], [`SessionConfig`], pairing, the pairing file;
//! - [`proto`]: the wire protocol, sans-IO (discovery, registration, Takion, frames);
//! - [`psn`]: the PlayStation Network account and play over the internet.

pub use engine::*;
pub use {proto, psn};
