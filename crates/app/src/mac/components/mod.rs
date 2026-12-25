//! The pieces pages are drawn from: capsule buttons, symbols and the message screen ([`ui`]),
//! how things move ([`motion`]), the moving backdrop ([`gloss`], a film in it [`movie`]), Settings' grouped form rows
//! ([`form`]) and the library's sheets ([`sheet`]). Colours and type sizes are
//! `overlay::theme`'s, shared with what is drawn over a game.

pub mod form;
pub mod gloss;
pub mod motion;
pub mod movie;
pub mod sheet;
pub mod ui;
