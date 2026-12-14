//! What every page stands on: the window an egui page draws in and where it opens ([`host`]),
//! where the app meets macOS (the Dock, [`dock`]; the menu bar, [`menubar`]), and SF Symbols
//! and the app's icon as pictures ([`symbols`]).

pub mod dock;
pub mod host;
pub mod menubar;
pub mod symbols;
