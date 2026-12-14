//! The app's delegate (`AppDelegate` in CouchjetApp.swift): a click on the Dock icon brings the
//! game forward while one is live, else the library back. Closing the library ends the app
//! (library `quit_with`), unless Settings says to keep it running, as a Mac app does.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSObject, NSObjectProtocol};

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPAppDelegate"]
    struct Delegate;

    // SAFETY: no requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the signature matches NSApplicationDelegate's.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            let mtm = self.mtm();
            if crate::mac::playing() {
                crate::mac::with_app(|app| app.window.window.makeKeyAndOrderFront(None));
            } else if !crate::mac::library::show() {
                crate::mac::library::open(mtm);
            }
            false
        }
    }
);

thread_local! {
    /// NSApplication holds its delegate weakly.
    static DELEGATE: std::cell::OnceCell<Retained<Delegate>> = const { std::cell::OnceCell::new() };
}

/// Becomes the app's delegate. Once, at launch.
pub fn install(mtm: MainThreadMarker) {
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    NSApplication::sharedApplication(mtm).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| {
        let _ = d.set(delegate);
    });
}
