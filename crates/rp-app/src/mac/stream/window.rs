//! The stream window: an NSWindow without a title bar of its own (the overlay draws the
//! window's buttons into the picture, so nothing sits over the layer and the picture can go
//! straight to the display), a view that hosts the `CAMetalLayer` and reports the pointer, and
//! the window's delegate: full screen without the menu bar, closing.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSApplicationPresentationOptions, NSBackingStoreType, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindow, NSWindowButton, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSString,
    NSTimer,
};
use objc2_quartz_core::{CALayer, CAMetalLayer};

/// What the window reports to the app, on the main thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// A click on the picture, not on the overlay's buttons.
    Click,
    /// A right click on the picture.
    RightClick,
    /// The pointer moved over the picture.
    Moved,
    /// The window starts going into or out of full screen (`true`) or has arrived (`false`).
    FullScreenMoving(bool),
    /// The person closed the window.
    Closed,
}

/// The strip a title bar would have: it drags the window.
const DRAG_STRIP: f64 = 28.0;
/// A press there held longer than this (seconds), or moved farther (points), is a drag, not a
/// click.
const CLICK_HOLD: f64 = 0.3;
const CLICK_SLOP: f64 = 4.0;

/// A press in the drag strip: when (the event clock), where on the screen, and where the window
/// was.
#[derive(Clone, Copy)]
struct Press {
    at: f64,
    pointer: CGPoint,
    origin: CGPoint,
}

impl Press {
    /// Quick and still, and the window where it was: a click, not a drag.
    fn is_click(&self, window: &NSWindow) -> bool {
        let held = objc2_foundation::NSProcessInfo::processInfo().systemUptime() - self.at;
        let now = NSEvent::mouseLocation();
        let moved = (now.x - self.pointer.x).hypot(now.y - self.pointer.y);
        window.frame().origin == self.origin && held <= CLICK_HOLD && moved <= CLICK_SLOP
    }
}

thread_local! {
    /// Where the window's events go (main thread).
    static HANDLER: Cell<Option<fn(Event)>> = const { Cell::new(None) };
    /// Draws the picture while the window changes size (`follow_window`).
    static RESIZE_TIMER: Cell<Option<Retained<NSTimer>>> = const { Cell::new(None) };
    /// A press in the drag strip still held as the window drag returned (`mouseDown:`).
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
    /// Growing into full screen: the drawables keep their size and are fitted to the view,
    /// made anew only at the end. Made anew at every step, ever larger, the growth went by fits.
    static GROWING: Cell<bool> = const { Cell::new(false) };
    /// The picture goes with the window's size changes, see `follow_window`.
    static FOLLOWING: Cell<bool> = const { Cell::new(false) };
}

/// Hands `event` to the app on the next turn of the main loop, never from inside the AppKit
/// call that raised it: the app may be in the middle of a call into AppKit itself (a button of
/// the overlay toggling full screen, which tells the delegate at once), and handling it there
/// borrowed the app's state twice and aborted.
fn send(event: Event) {
    if let Some(handler) = HANDLER.get() {
        rp_media::apple::window::run_on_main(move || handler(event));
    }
}

fn overlay(input: crate::overlay::link::Input) {
    crate::overlay::link::push(input);
}

define_class!(
    /// Hosts the `CAMetalLayer`, with its origin at the top left as the overlay's.
    // SAFETY: NSView has no subclassing requirements; no Drop.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPStreamPictureView"]
    struct PictureView;

    impl PictureView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.moved(event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            overlay(crate::overlay::link::Input::Left);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            use crate::overlay::link::{Input, wants_pointer};
            let (x, y) = self.point(event);
            PRESS.set(None);
            overlay(Input::Button { x, y, pressed: true });
            if wants_pointer() {
                return;
            }
            let Some(window) = self.window() else { return };
            if f64::from(y) < DRAG_STRIP && !window.styleMask().contains(NSWindowStyleMask::FullScreen) {
                let press = Press { at: event.timestamp(), pointer: NSEvent::mouseLocation(), origin: window.frame().origin };
                window.performWindowDragWithEvent(event);
                overlay(Input::Button { x, y, pressed: false });
                // A press held or moved to drag the window is no click, even if the window ends
                // where it was (the person asked, 2026-12-13): only a quick, still press is. The
                // drag may still be going on here (the button still down): then it is judged
                // as it is let go.
                if NSEvent::pressedMouseButtons() & 1 != 0 {
                    PRESS.set(Some(press));
                } else if press.is_click(&window) {
                    send(Event::Click);
                }
                return;
            }
            send(Event::Click);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let (x, y) = self.point(event);
            overlay(crate::overlay::link::Input::Button { x, y, pressed: false });
            if let (Some(press), Some(window)) = (PRESS.take(), self.window())
                && press.is_click(&window)
            {
                send(Event::Click);
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            // Where the pointer is, for the overlay: the quick menu this opens then knows it is
            // under it, and the next left click (the pointer hidden and unmoved while playing)
            // only closes the menu, not also toggling the bar.
            let (x, y) = self.point(event);
            overlay(crate::overlay::link::Input::Moved { x, y });
            send(Event::RightClick);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            overlay(crate::overlay::link::Input::Scroll {
                dx: event.scrollingDeltaX() as f32,
                dy: event.scrollingDeltaY() as f32,
            });
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn did_change_backing(&self) {
            if let (Some(window), Some(layer)) = (self.window(), self.layer()) {
                layer.setContentsScale(window.backingScaleFactor());
            }
            self.place();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: CGSize) {
            // SAFETY: NSView's own setFrameSize:.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.place();
            // The last frame at the new size, presented with this step of the drag so it lands
            // with the window's frame; stretched until the next picture, the content shook as
            // the edge was dragged (2026-12-13).
            if !(FOLLOWING.get() && rp_media::apple::overlay::draw_now()) {
                rp_media::apple::overlay::changed();
            }
        }

        #[unsafe(method(viewWillStartLiveResize))]
        fn will_start_live_resize(&self) {
            // SAFETY: NSView's own.
            let _: () = unsafe { msg_send![super(self), viewWillStartLiveResize] };
            follow_window(true);
        }

        #[unsafe(method(viewDidEndLiveResize))]
        fn did_end_live_resize(&self) {
            // SAFETY: NSView's own.
            let _: () = unsafe { msg_send![super(self), viewDidEndLiveResize] };
            follow_window(false);
        }
    }
);

/// While the window changes size (a drag on its edge, full screen's way in or out), every
/// picture goes with the window's own transactions: the pace thread's own presents landed
/// between the window's steps, and the picture flickered against the window. The timer keeps
/// the picture moving while the size holds still; it runs in every mode of the run loop (the
/// tracking mode of a drag among them).
fn follow_window(on: bool) {
    FOLLOWING.set(on);
    rp_media::apple::overlay::set_resizing(on);
    let timer = on.then(|| {
        let block = block2::RcBlock::new(|_: std::ptr::NonNull<NSTimer>| {
            rp_media::apple::overlay::draw_now();
        });
        // SAFETY: a repeating timer on the main run loop, in its common modes; invalidated when
        // the change ends.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(1.0 / 120.0, true, &block);
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        }
    });
    if let Some(old) = RESIZE_TIMER.replace(timer) {
        old.invalidate();
    }
}

impl PictureView {
    /// VideoLayer.swift `place()`: the drawable's size and the part of it shown, for the view's
    /// size and the Picture Fit setting.
    fn place(&self) {
        use crate::mac::settings::{self as s, bool, int, string};
        let Some(layer) = self.layer().and_then(|l| l.downcast::<CAMetalLayer>().ok()) else { return };
        self.apply_keys(&layer);
        let scale = self.window().map_or(2.0, |w| w.backingScaleFactor());
        let size = self.bounds().size;
        let fit = crate::picture::Fit::from_setting(&string(s::PICTURE_FIT, "fit"));
        // `SuperSampling.factor`, `SuperResolution.height`.
        let sampling = [1.0, 1.25, 1.5, 1.75, 2.0].get(int(s::SUPER_SAMPLING, 0) as usize).copied().unwrap_or(1.0);
        let rows = match int(s::SUPER_RESOLUTION, 0) {
            1 => Some(1440.0),
            2 => Some(1620.0),
            3 => Some(1800.0),
            4 => Some(2160.0),
            5 => Some(2880.0),
            _ => None,
        };
        let Some(((w, h), (x, y, cw, ch))) = crate::picture::layer((size.width, size.height), fit, scale * sampling, rows)
        else {
            return;
        };
        objc2_quartz_core::CATransaction::begin();
        objc2_quartz_core::CATransaction::setDisableActions(true);
        // Settings › Enhancement › Vertical Sync, off by default: synced, a frame the GPU had
        // finished waited ~10 ms more for the display in full screen (decode to glass 12.5
        // against 6.2 ms unsynced, 120 Hz, 2026-12-14). Unsynced it may tear.
        let sync = bool(s::VSYNC, false);
        if layer.displaySyncEnabled() != sync {
            layer.setDisplaySyncEnabled(sync);
        }
        // Fit's drawable has the view's shape and is stretched to it (fitted, it left black
        // edges as the window widened); a fixed shape is narrower than the view and stays fitted.
        // Growing into full screen, the window's drawable is kept fitted too: stretched to the
        // screen's shape, it jumped back to its own as full screen's drawable came.
        // SAFETY: Core Animation's constants.
        let gravity = unsafe {
            if fit == crate::picture::Fit::Fit && !GROWING.get() {
                objc2_quartz_core::kCAGravityResize
            } else {
                objc2_quartz_core::kCAGravityResizeAspect
            }
        };
        if *layer.contentsGravity() != *gravity {
            layer.setContentsGravity(gravity);
        }
        // Only on a real change: layout runs far more often than the size changes.
        if layer.drawableSize() != CGSize::new(w, h) && !GROWING.get() {
            layer.setDrawableSize(CGSize::new(w, h));
        }
        let shown = CGRect::new(CGPoint::new(x, y), CGSize::new(cw, ch));
        if layer.contentsRect() != shown {
            layer.setContentsRect(shown);
        }
        objc2_quartz_core::CATransaction::commit();
    }

    /// The keys rp-media reads off the layer every frame (VideoLayer.swift `update`,
    /// `applySharpen`, `applyGeneratedFrames`), from the settings and the window's screen.
    fn apply_keys(&self, layer: &CAMetalLayer) {
        use crate::mac::settings::{self as s, bool, int};
        use objc2_foundation::{NSNumber, NSObjectNSKeyValueCoding};
        let screen = self.window().and_then(|w| w.screen());
        // `NSScreen.isBuiltIn`.
        let built_in = screen.as_ref().is_some_and(|screen| {
            let number = screen.deviceDescription().objectForKey(&NSString::from_str("NSScreenNumber"));
            number.and_then(|n| n.downcast::<NSNumber>().ok()).is_some_and(|n| objc2_core_graphics::CGDisplayIsBuiltin(n.unsignedIntValue()))
        });
        let refresh = screen.as_ref().map_or(60, |s| s.maximumFramesPerSecond());
        let range = |key| int(key, 0);
        let keys: [(&str, Retained<NSNumber>); 9] = [
            ("rpUpscale", NSNumber::new_bool(int(s::SUPER_RESOLUTION, 0) != 0 || int(s::SUPER_SAMPLING, 0) != 0)),
            ("rpDeband", NSNumber::new_bool(bool(s::DEBAND, false))),
            ("rpChroma", NSNumber::new_bool(bool(s::CHROMA, false))),
            // `PictureColor.layerCode`: range + 4 × gamut.
            ("rpColor", NSNumber::new_isize((range(s::COLOR_RANGE) + 4 * int(s::COLOR_GAMUT, 0)) as isize)),
            ("rpColorHdr", NSNumber::new_isize(range(s::HDR_COLOR_RANGE) as isize)),
            // `LatencyMode.bufferMs`: Lowest 0 (the default), Balanced 50, Smoothest 100, Automatic -1.
            ("rpBuffer", NSNumber::new_isize(match int(s::LATENCY_MODE, 0) {
                1 => 50,
                2 => 100,
                3 => -1,
                _ => 0,
            })),
            ("rpSharpen", NSNumber::new_isize(if built_in { int(s::SHARPEN, 0) as isize } else { 0 })),
            ("rpRefresh", NSNumber::new_f64(refresh as f64)),
            ("rpFrameGen", NSNumber::new_bool(bool(s::GENERATED_FRAMES, false) && refresh >= 60)),
        ];
        for (key, value) in keys {
            // SAFETY: plain numbers under keys of the layer's own, which rp-media reads.
            unsafe { layer.setValue_forKey(Some(&value), &NSString::from_str(key)) };
        }
    }

    fn moved(&self, event: &NSEvent) {
        let (x, y) = self.point(event);
        overlay(crate::overlay::link::Input::Moved { x, y });
        send(Event::Moved);
    }

    /// The event's place in the view's points, from the top left.
    fn point(&self, event: &NSEvent) -> (f32, f32) {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        (p.x as f32, p.y as f32)
    }
}

#[derive(Default)]
struct DelegateIvars {
    /// The window's frame before full screen, to go back to.
    windowed: Cell<CGRect>,
}

/// The window grown or shrunk to `to`, live: the picture is redrawn at each size, not AppKit's
/// snapshots of before and after faded into each other (they showed two pictures at once, and
/// black where the snapshot didn't reach).
fn animate_frame(window: &NSWindow, to: CGRect, duration: f64) {
    /// Quicker than AppKit allows (0.5 s, which felt slow): within it, it's ours to time.
    const SPEED: f64 = 0.6;
    let window = window.retain();
    let change = block2::RcBlock::new(move |context: std::ptr::NonNull<objc2_app_kit::NSAnimationContext>| {
        // SAFETY: AppKit passes the group's context, valid for the call.
        let context = unsafe { context.as_ref() };
        context.setDuration(duration * SPEED);
        // Eased in and out, as AppKit's own: at an even pace it started and stopped with a jolt.
        // SAFETY: Core Animation's constant.
        let ease = unsafe { objc2_quartz_core::kCAMediaTimingFunctionEaseInEaseOut };
        context.setTimingFunction(Some(&objc2_quartz_core::CAMediaTimingFunction::functionWithName(ease)));
        // SAFETY: `animator` is the window's own proxy, which takes NSWindow's messages.
        let animator: Retained<NSWindow> =
            unsafe { Retained::cast_unchecked(objc2_app_kit::NSAnimatablePropertyContainer::animator(&*window)) };
        animator.setFrame_display(to, true);
    });
    objc2_app_kit::NSAnimationContext::runAnimationGroup_completionHandler(&change, None);
}

/// The picture view, the window's content's first subview.
fn picture_of(window: &NSWindow) -> Option<Retained<PictureView>> {
    window.contentView()?.subviews().firstObject()?.downcast::<PictureView>().ok()
}

/// The smallest the window goes, at 16:9.
const MIN_SIZE: CGSize = CGSize { width: 1280.0, height: 720.0 };

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPStreamWindowDelegate"]
    #[ivars = DelegateIvars]
    struct Delegate;

    // SAFETY: no requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        /// After leaving full screen, once AppKit is done (see `did_exit`): no strip over the
        /// bar, the window key, the picture and the bar laid out for the window's size.
        #[unsafe(method(settle:))]
        fn settle(&self, window: &NSWindow) {
            hide_title_bar_strip(&Some(window.retain()));
            window.makeKeyAndOrderFront(None);
            if let Some(view) = picture_of(window) {
                view.place();
            }
            rp_media::apple::overlay::changed();
        }
    }

    // SAFETY: the signatures match NSWindowDelegate's.
    unsafe impl NSWindowDelegate for Delegate {
        /// Full screen hides the menu bar and the Dock for good, not just until the pointer
        /// comes near (the menu bar sliding down over the picture kept it from the display).
        #[unsafe(method(window:willUseFullScreenPresentationOptions:))]
        fn full_screen_options(
            &self,
            _window: &NSWindow,
            proposed: NSApplicationPresentationOptions,
        ) -> NSApplicationPresentationOptions {
            (proposed - NSApplicationPresentationOptions::AutoHideDock - NSApplicationPresentationOptions::AutoHideMenuBar)
                | NSApplicationPresentationOptions::FullScreen
                | NSApplicationPresentationOptions::HideDock
                | NSApplicationPresentationOptions::HideMenuBar
        }

        #[unsafe(method(windowWillEnterFullScreen:))]
        fn will_enter(&self, n: &NSNotification) {
            if let Some(window) = window_of(n) {
                self.ivars().windowed.set(window.frame());
            }
            send(Event::FullScreenMoving(true));
        }

        // Full screen's way in and out drawn by the window itself, see `animate_frame`.
        #[unsafe(method_id(customWindowsToEnterFullScreenForWindow:))]
        fn windows_to_enter(&self, window: &NSWindow) -> Option<Retained<objc2_foundation::NSArray<NSWindow>>> {
            Some(objc2_foundation::NSArray::from_retained_slice(&[window.retain()]))
        }

        #[unsafe(method(window:startCustomAnimationToEnterFullScreenWithDuration:))]
        fn animate_enter(&self, window: &NSWindow, duration: f64) {
            let Some(screen) = window.screen() else { return };
            GROWING.set(true);
            follow_window(true);
            let start = window.frame();
            window.setStyleMask(window.styleMask() | NSWindowStyleMask::FullScreen);
            // Back where it was, now in the full-screen space, so the growth starts from there
            // (Apple's custom full-screen sample): without it the window was full at once.
            window.setFrame_display(start, true);
            animate_frame(window, screen.frame(), duration);
        }

        #[unsafe(method_id(customWindowsToExitFullScreenForWindow:))]
        fn windows_to_exit(&self, window: &NSWindow) -> Option<Retained<objc2_foundation::NSArray<NSWindow>>> {
            Some(objc2_foundation::NSArray::from_retained_slice(&[window.retain()]))
        }

        #[unsafe(method(window:startCustomAnimationToExitFullScreenWithDuration:))]
        fn animate_exit(&self, window: &NSWindow, duration: f64) {
            follow_window(true);
            window.setStyleMask(window.styleMask() - NSWindowStyleMask::FullScreen);
            animate_frame(window, self.ivars().windowed.get(), duration);
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn did_enter(&self, n: &NSNotification) {
            GROWING.set(false);
            follow_window(false);
            if let Some(view) = window_of(n).and_then(|w| picture_of(&w)) {
                view.place();
            }
            send(Event::FullScreenMoving(false));
        }

        #[unsafe(method(windowWillExitFullScreen:))]
        fn will_exit(&self, _n: &NSNotification) {
            send(Event::FullScreenMoving(true));
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn did_exit(&self, n: &NSNotification) {
            follow_window(false);
            send(Event::FullScreenMoving(false));
            let window = window_of(n);
            hide_title_bar_strip(&window);
            // Once more after AppKit is done: it puts a title bar strip back over the picture
            // after this, and the window wasn't key, so the first click on the bar's buttons
            // went nowhere until the window was left and come back to.
            let Some(window) = window else { return };
            // SAFETY: our own `settle:`, taking the window; called on the main run loop.
            unsafe {
                let _: () = msg_send![self, performSelector: objc2::sel!(settle:), withObject: &*window, afterDelay: 0.0f64];
            }
        }

        // When AppKit may have brought the title bar back (`TitleBarMoments`): the window coming
        // to the front, a resize, the Dock.
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, n: &NSNotification) {
            hide_title_bar_strip(&window_of(n));
        }

        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, n: &NSNotification) {
            hide_title_bar_strip(&window_of(n));
        }

        #[unsafe(method(windowDidDeminiaturize:))]
        fn did_deminiaturize(&self, n: &NSNotification) {
            hide_title_bar_strip(&window_of(n));
        }

        /// Sharpening and the refresh rate are the screen's (`applyScreen`).
        #[unsafe(method(windowDidChangeScreen:))]
        fn did_change_screen(&self, n: &NSNotification) {
            let picture = window_of(n).and_then(|w| w.contentView()).and_then(|c| c.subviews().firstObject());
            if let Some(view) = picture.and_then(|v| v.downcast::<PictureView>().ok()) {
                view.place();
            }
        }

        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _n: &NSNotification) {
            send(Event::Closed);
        }
    }
);

fn window_of(n: &NSNotification) -> Option<Retained<NSWindow>> {
    n.object().and_then(|o| o.downcast::<NSWindow>().ok())
}

define_class!(
    /// Hides the title bar's container again the moment AppKit shows it (StreamView's
    /// `titleBarWatch`): at once, in the same transaction, or the strip is on screen for a frame.
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPTitleBarWatch"]
    struct TitleBarWatch;

    impl TitleBarWatch {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut std::ffi::c_void,
        ) {
            if let Some(view) = object.and_then(|o| o.downcast_ref::<NSView>())
                && !view.isHidden()
            {
                view.setHidden(true);
                eprintln!("title bar shown again over the picture: hidden");
            }
        }
    }
);

thread_local! {
    /// The watch, and the container it watches.
    static WATCH: std::cell::RefCell<Option<(Retained<TitleBarWatch>, Retained<NSView>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The title bar's container (the strip's glass, empty here), which AppKit puts back over the
/// picture now and then (the window coming to the front, a resize, the input method): hidden,
/// and watched, so the window can go straight to the display.
fn hide_title_bar_strip(window: &Option<Retained<NSWindow>>) {
    let Some(window) = window else { return };
    // SAFETY: plain view hierarchy reads on the main thread.
    let strip = unsafe {
        window
            .standardWindowButton(NSWindowButton::CloseButton)
            .and_then(|b| b.superview())
            .and_then(|v| v.superview())
    };
    let Some(strip) = strip else { return };
    strip.setHidden(true);
    WATCH.with_borrow_mut(|watch| {
        if watch.as_ref().is_some_and(|(_, watched)| *watched == strip) {
            return;
        }
        let key = NSString::from_str("hidden");
        // SAFETY: KVO on the main thread; the observer is removed before the container changes
        // and outlives its registration (kept here).
        unsafe {
            if let Some((old, watched)) = watch.take() {
                watched.removeObserver_forKeyPath(&old, &key);
            }
            let observer = TitleBarWatch::alloc(MainThreadMarker::from(&*strip)).set_ivars(());
            let observer: Retained<TitleBarWatch> = msg_send![super(observer), init];
            strip.addObserver_forKeyPath_options_context(
                &observer,
                &key,
                objc2_foundation::NSKeyValueObservingOptions::New,
                std::ptr::null_mut(),
            );
            *watch = Some((observer, strip));
        }
    });
}

/// The stream window. Main thread only; the window lives as long as this does.
pub struct StreamWindow {
    pub window: Retained<NSWindow>,
    layer: Retained<CAMetalLayer>,
    _view: Retained<PictureView>,
    _delegate: Retained<Delegate>,
}

impl StreamWindow {
    /// Opens a `width` × `height` point window titled `title`; its events go to `handler`.
    pub fn open(mtm: MainThreadMarker, title: &str, width: f64, height: f64, handler: fn(Event)) -> Self {
        HANDLER.set(Some(handler));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width.max(MIN_SIZE.width), height.max(MIN_SIZE.height)));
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
        // SAFETY: we hold a strong reference, so AppKit must not also release it on close.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(title));
        // Appears and closes as a document window does (`HostWindow`'s too).
        window.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::DocumentWindow);
        window.setTitlebarAppearsTransparent(true);
        // Black until the first picture, not the window's light grey.
        window.setBackgroundColor(Some(&objc2_app_kit::NSColor::blackColor()));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        for button in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
            if let Some(b) = window.standardWindowButton(button) {
                b.setHidden(true);
            }
        }

        let view: Retained<PictureView> = {
            let alloc = PictureView::alloc(mtm).set_ivars(());
            // SAFETY: NSView's designated initialiser.
            unsafe { msg_send![super(alloc), initWithFrame: rect] }
        };
        // A layer-hosting view: the layer first, then layer backing. AppKit keeps the layer
        // sized to the view, and the layer sizes its drawables from its bounds and scale.
        let layer = CAMetalLayer::new();
        layer.setContentsScale(window.backingScaleFactor());
        // SAFETY: a constant of Core Animation's.
        layer.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResizeAspect });
        let as_layer: &CALayer = &layer;
        view.setLayer(Some(as_layer));
        view.setWantsLayer(true);
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let owner: &AnyObject = &view;
        // SAFETY: plain initialiser; the view owns the area and outlives it.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(<NSTrackingArea as objc2::AnyThread>::alloc(), rect, options, Some(owner), None)
        };
        view.addTrackingArea(&area);
        // In a plain container, so a cover (`cover`) can lie over the picture: a layer-hosting
        // view takes no subviews.
        let container = NSView::initWithFrame(NSView::alloc(mtm), rect);
        view.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
        container.addSubview(&view);
        window.setContentView(Some(&container));

        let delegate: Retained<Delegate> = {
            let alloc = Delegate::alloc(mtm).set_ivars(DelegateIvars::default());
            // SAFETY: NSObject's initialiser.
            unsafe { msg_send![super(alloc), init] }
        };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // Always 16:9, held by AppKit as the person drags: the picture spans the width, with no
        // snap to overshoot and spring back. Full screen keeps the screen's own shape.
        window.setContentAspectRatio(CGSize::new(16.0, 9.0));
        window.setContentMinSize(MIN_SIZE);
        // On the main window's display (Settings › Open the Game on the Main Window's Display,
        // on by default): `center` alone put it on the display of whatever window was key, the
        // person's other monitor among them. Off, or with no main window, that display.
        let main = crate::mac::settings::bool(crate::mac::settings::GAME_ON_MAIN_DISPLAY, true)
            .then(crate::mac::library::frame)
            .flatten();
        let screen = main.and_then(|f| {
            let middle = CGPoint::new(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0);
            objc2_app_kit::NSScreen::screens(mtm).iter().find(|s| {
                let r = s.frame();
                (r.origin.x..r.origin.x + r.size.width).contains(&middle.x)
                    && (r.origin.y..r.origin.y + r.size.height).contains(&middle.y)
            })
        });
        match screen {
            Some(screen) => {
                let (area, size) = (screen.visibleFrame(), window.frame().size);
                let origin = CGPoint::new(
                    area.origin.x + (area.size.width - size.width) / 2.0,
                    area.origin.y + (area.size.height - size.height) / 2.0,
                );
                window.setFrameOrigin(origin);
            }
            None => window.center(),
        }
        // Settings › Remember Window Position: where the game window was last left, before all
        // the above; AppKit saves it as the window moves and brings it onto a connected display.
        if crate::mac::settings::bool(crate::mac::settings::REMEMBER_WINDOW_PLACE, true) {
            let name = NSString::from_str("game");
            window.setFrameUsingName(&name);
            window.setFrameAutosaveName(&name);
        }
        window.makeKeyAndOrderFront(None);
        hide_title_bar_strip(&Some(window.clone()));
        Self { window, layer, _view: view, _delegate: delegate }
    }

    /// The picture settings changed: the layer's keys and the drawable again.
    pub fn picture_changed(&self) {
        self._view.place();
    }

    /// The window is on a built-in display (`onBuiltInDisplay`), and its screen shows HDR
    /// brighter than SDR white (`screenShowsHDR`).
    pub fn screen(&self) -> (bool, bool) {
        let Some(screen) = self.window.screen() else { return (false, false) };
        let number = screen.deviceDescription().objectForKey(&NSString::from_str("NSScreenNumber"));
        let built_in = number
            .and_then(|n| n.downcast::<objc2_foundation::NSNumber>().ok())
            .is_some_and(|n| objc2_core_graphics::CGDisplayIsBuiltin(n.unsignedIntValue()));
        (built_in, screen.maximumPotentialExtendedDynamicRangeColorComponentValue() > 1.0)
    }

    /// The window's `CAMetalLayer *`, for `VtMetalSink::with_layer`.
    pub fn layer_ptr(&self) -> *mut std::ffi::c_void {
        Retained::as_ptr(&self.layer).cast_mut().cast()
    }

    pub fn toggle_full_screen(&self) {
        self.window.toggleFullScreen(None);
    }

    pub fn is_full_screen(&self) -> bool {
        self.window.styleMask().contains(objc2_app_kit::NSWindowStyleMask::FullScreen)
    }

    pub fn minimize(&self) {
        self.window.miniaturize(None);
    }

    /// `view` over the picture, sized with the window, taking the keys; `None` takes it away.
    pub fn cover(&self, view: Option<&NSView>) {
        let Some(container) = self.window.contentView() else { return };
        for (i, sub) in container.subviews().iter().enumerate() {
            if i > 0 {
                sub.removeFromSuperview();
            }
        }
        if let Some(view) = view {
            view.setFrame(container.bounds());
            view.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
            container.addSubview(view);
            self.window.makeFirstResponder(Some(view));
        } else {
            self.window.makeFirstResponder(Some(&self._view));
        }
    }
}
