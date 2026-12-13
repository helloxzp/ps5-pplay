//! The stream page: its window ([`window`]), what the bar and the quick menu show and do
//! ([`screen`]), and what covers the picture while there is no game to see ([`cover`]). The
//! pieces drawn into the picture itself are `crate::overlay`'s, shared with the iPad.

pub mod cover;
pub mod screen;
pub mod source;
pub mod window;
