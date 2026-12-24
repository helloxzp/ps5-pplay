//! What every page stands on: the window an egui page draws in and where it opens ([`host`]),
//! what a Metal view needs of AppKit ([`view`]), where the app meets macOS (the Dock, [`dock`];
//! the menu bar, [`menubar`]), and SF Symbols and the app's icon as pictures ([`symbols`]).

pub mod dock;
pub mod host;
pub mod menubar;
pub mod symbols;
pub mod view;

/// Runs `f` on the main thread, `delay` from now.
pub fn after(delay: std::time::Duration, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        media::apple::window::run_on_main(f);
    });
}

/// Opens `url` in whatever app is for it: a page, a pane of System Settings.
pub fn open_url(url: &str) {
    if let Some(url) = objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(url)) {
        objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&url);
    }
}
