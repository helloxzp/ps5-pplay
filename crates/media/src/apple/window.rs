//! A bare macOS window around a `CAMetalLayer`, for the CLI and examples (the real app brings its
//! own window and only hands over the layer).
//!
//! AppKit is main-thread only, so the pattern is:
//!
//! ```no_run
//! # use media::apple::{VtMetalSink, window::{Window, run_app}};
//! // main thread
//! let window = Window::open("rp", 1280.0, 720.0)?;
//! // SAFETY: the window's own live CAMetalLayer.
//! let sink = unsafe { VtMetalSink::with_layer(window.layer_ptr())? };
//! std::thread::spawn(move || {
//!     let mut sink = sink; // the sink is Send: configure / submit from this thread
//!     # let _ = &mut sink;
//! });
//! run_app()?; // main thread pumps AppKit; returns when the window closes or on ⌘Q
//! # Ok::<(), media::Error>(())
//! ```
//!
//! Only [`Window::open`] and [`run_app`] need the main thread. Everything on the sink, present
//! included, runs elsewhere.

use std::ffi::c_void;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent,
    NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem, NSWindow, NSWindowOcclusionState,
    NSWindowStyleMask, NSWindowWillCloseNotification,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};
use objc2_quartz_core::{CALayer, CAMetalLayer};

use crate::{Error, Result};

const NOT_MAIN: Error = Error::Unsupported("AppKit windows need the main thread");

/// A titled, resizable window whose content view is backed by a `CAMetalLayer`.
/// Main-thread only (it is neither `Send` nor `Sync`); dropping it closes the window.
pub struct Window {
    window: Retained<NSWindow>,
    layer: Retained<CAMetalLayer>,
    close_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Window {
    /// Opens a `width` × `height` point window and brings the app to the front. Must be called
    /// on the main thread. Closing the window makes [`run_app`] return.
    pub fn open(title: &str, width: f64, height: f64) -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or(NOT_MAIN)?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.setMainMenu(Some(&quit_menu(mtm, title)));

        let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::Miniaturizable;
        // SAFETY: plain initialiser with valid arguments, on the main thread.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: we hold a strong reference, so AppKit must not also release on close.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));

        // Layer-hosting view: set the layer first, then ask for layer backing. AppKit then keeps
        // the layer sized to the view, and CAMetalLayer derives `drawableSize` from its bounds
        // and `contentsScale` for as long as nobody sets it explicitly.
        let layer = CAMetalLayer::new();
        layer.setContentsScale(window.backingScaleFactor());
        let view = window
            .contentView()
            .ok_or(Error::Unsupported("window has no content view"))?;
        let as_layer: &CALayer = &layer;
        view.setLayer(Some(as_layer));
        view.setWantsLayer(true);

        let on_close = RcBlock::new(|_: NonNull<NSNotification>| stop_now());
        let window_object: &AnyObject = &window;
        // SAFETY: valid notification name and object; with a nil queue the block runs on the
        // posting thread, which for window notifications is the main thread, so it does not
        // need to be sendable.
        let close_observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSWindowWillCloseNotification),
                Some(window_object),
                None,
                &on_close,
            )
        };

        window.center();
        window.makeKeyAndOrderFront(None);
        // `activate()` alone is a request another active app may ignore, which leaves the window
        // behind that app's windows (and a covered Metal layer is composited differently, or
        // not at all). A video window the user just asked for should come up in front.
        window.orderFrontRegardless();
        #[allow(deprecated)] // no non-deprecated call forces activation
        app.activateIgnoringOtherApps(true);
        Ok(Self {
            window,
            layer,
            close_observer,
        })
    }

    /// The window's `CAMetalLayer *`, for [`VtMetalSink::with_layer`](super::VtMetalSink::with_layer).
    /// Valid while the window (or a sink built from it) is alive.
    pub fn layer_ptr(&self) -> *mut c_void {
        Retained::as_ptr(&self.layer).cast_mut().cast()
    }

    /// Minimises the window to the Dock (main thread, like every `Window` method).
    pub fn miniaturize(&self) {
        self.window.miniaturize(None);
    }

    /// Brings a minimised window back.
    pub fn deminiaturize(&self) {
        self.window.deminiaturize(None);
    }

    /// The highest refresh rate of the window's screen in Hz (120 on ProMotion), if it has one.
    pub fn screen_max_fps(&self) -> Option<isize> {
        self.window.screen().map(|s| s.maximumFramesPerSecond())
    }

    /// The content area as `[x, y, width, height]` in points, `y` measured down from the top of
    /// the window's screen, plus the backing scale: where the picture sits in a screen capture.
    pub fn content_rect(&self) -> Option<([f64; 4], f64)> {
        let screen = self.window.screen()?.frame();
        let content = self.window.contentRectForFrameRect(self.window.frame());
        let top = screen.origin.y + screen.size.height;
        let rect = [
            content.origin.x - screen.origin.x,
            top - (content.origin.y + content.size.height),
            content.size.width,
            content.size.height,
        ];
        Some((rect, self.window.backingScaleFactor()))
    }

    /// False when no part of the window is on screen (covered, minimised, on another Space).
    pub fn is_visible(&self) -> bool {
        self.window
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible)
    }

    /// True when this app is the active one and the window is its key window: nothing of another
    /// app is in front of it.
    pub fn is_frontmost(&self) -> bool {
        let app = NSApplication::sharedApplication(self.window.mtm());
        app.isActive() && self.window.isKeyWindow()
    }

    /// The window number, e.g. for `screencapture -l`.
    pub fn number(&self) -> isize {
        self.window.windowNumber()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let observer: &AnyObject = self.close_observer.as_ref();
        // SAFETY: `observer` is the token `addObserverForName…` returned.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(observer) };
        self.window.close();
    }
}

/// Runs the AppKit event loop on the calling (main) thread. Returns when a [`Window`] is closed
/// or the user picks Quit (⌘Q), so the caller can shut its session down cleanly.
pub fn run_app() -> Result<()> {
    let mtm = MainThreadMarker::new().ok_or(NOT_MAIN)?;
    NSApplication::sharedApplication(mtm).run();
    Ok(())
}

/// Runs `work` on the main thread, from any thread, the next time [`run_app`] turns its loop.
/// This is how a session thread touches the [`Window`] or ends the app.
pub fn run_on_main<F: FnOnce() + Send + 'static>(work: F) {
    // objc2 0.3 has no binding for these two in the crates this module already uses; declared
    // from <dispatch/queue.h> (`dispatch_get_main_queue()` is a macro for `&_dispatch_main_q`).
    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }
    extern "C" fn trampoline<F: FnOnce()>(context: *mut c_void) {
        // SAFETY: `context` is the `Box<F>` leaked below, and libdispatch calls this once.
        let work = unsafe { Box::from_raw(context.cast::<F>()) };
        work();
    }
    let context = Box::into_raw(Box::new(work));
    // SAFETY: the main queue is a process-lifetime global; `trampoline::<F>` takes back
    // ownership of `context` exactly once; `F: Send` lets it cross to the main thread.
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, context.cast(), trampoline::<F>) };
}

/// Makes [`run_app`] return. Main thread only; a no-op elsewhere.
fn stop_now() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.stop(None);
    // `stop:` only takes effect once the loop handles another event; give it one.
    let wake = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        CGPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    );
    if let Some(wake) = wake {
        app.postEvent_atStart(&wake, true);
    }
}

/// A one-item menu bar so ⌘Q works. Quit sends `stop:`, which lets [`run_app`] return instead of
/// killing the process.
fn quit_menu(mtm: MainThreadMarker, title: &str) -> Retained<NSMenu> {
    let bar = NSMenu::new(mtm);
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);
    // SAFETY: plain initialiser; `stop:` is an NSApplication action reached through the
    // responder chain (nil target).
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(&format!("Quit {title}")),
            Some(sel!(stop:)),
            &NSString::from_str("q"),
        )
    };
    app_menu.addItem(&quit);
    app_item.setSubmenu(Some(&app_menu));
    bar.addItem(&app_item);
    bar
}
