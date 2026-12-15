//! GameStream, the protocol Moonlight speaks to Sunshine (and Apollo, and NVIDIA's old
//! GameStream): a PC streams its games to Couchjet as a PS5 does.
//!
//! Named for the client people know the protocol by. It is written here from the protocol;
//! none of Moonlight's code (moonlight-common-c) is in it.
//!
//! This crate is the first part: who we are to the host ([`Identity`]), what the host says about
//! itself ([`ServerInfo`]), and pairing with a PIN typed into the host ([`Pairing`], sans-IO, after
//! moonlight-common-c's `Pairing.c`). [`http`] runs a pairing over the network. Launch, RTSP, the
//! control stream and the video and audio streams come next.

pub mod http;
mod identity;
mod pair;
mod serverinfo;
mod xml;

pub use identity::Identity;
pub use pair::{PairError, Pairing, Request, Step};
pub use serverinfo::ServerInfo;

/// The host's plain HTTP port (serverinfo and the first pairing steps).
pub const HTTP_PORT: u16 = 47989;
/// The host's HTTPS port (the last pairing step, the app list, launch), with client certificates.
pub const HTTPS_PORT: u16 = 47984;
