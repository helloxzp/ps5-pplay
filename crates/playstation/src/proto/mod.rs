//! PlayStation Remote Play protocol.

pub mod discovery;
pub mod regist;
pub mod rpcrypt;
mod rpcrypt_tables;
pub mod target;
pub mod session;
pub mod ctrl;
pub mod stream;
pub mod gkcrypt;
pub mod ecdh;
/// The Takion protobuf messages (`proto` until this crate's wire protocol became the module
/// of that name; `tkproto` is the schema's package).
pub mod tkproto;
pub mod packet;
pub mod takion;
pub mod av;
pub mod fec;
pub mod frame;
pub mod hevc;
// `::session` is the crate; plain `session` here is this crate's own module of that name.
pub use ::session::feedback;
pub mod mic;
pub mod controller;
pub mod senkusha;
pub mod rudp;
