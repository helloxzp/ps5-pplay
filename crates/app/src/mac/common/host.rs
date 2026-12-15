//! A view drawn with egui: the stream's cover now, the library, Settings and the sheets next, as
//! the SwiftUI app's windows were. The view hosts a `CAMetalLayer`; the overlay's painter draws egui into it. The pointer,
//! the scroll wheel, keys, the clipboard and the cursor go between AppKit and egui here, and a
//! frame is drawn only when something changed or egui asked for one (an animation).
//!
//! ponytail: no input method (typing Chinese into a field), no accessibility tree; add with
//! `NSTextInputClient` and egui's AccessKit output when a field needs them.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSCursor, NSEvent, NSEventModifierFlags, NSPasteboard, NSPasteboardTypeString, NSToolbar, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSWindow, NSWindowStyleMask, NSWindowTitleVisibility, NSWindowToolbarStyle, NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSString, NSTimer, NSURL};
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable,
    MTLLoadAction, MTLPixelFormat, MTLRenderPassDescriptor, MTLStoreAction,
};
use objc2_quartz_core::{CALayer, CAMetalDrawable, CAMetalLayer};

use crate::mac::settings;
use crate::overlay::paint::{Painter, Place};

/// Lays out and paints a frame.
pub type Draw = Box<dyn FnMut(&mut egui::Ui)>;

struct State {
    ctx: egui::Context,
    painter: Painter,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    layer: Retained<CAMetalLayer>,
    clear: Retained<MTLRenderPassDescriptor>,
    draw: Draw,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    started: Instant,
    /// When the next frame is due; none until something happens.
    due: Option<Instant>,
}

define_class!(
    /// The window's content: egui's, from the top left.
    // SAFETY: NSView has no subclassing requirements; no Drop.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPEguiView"]
    #[ivars = RefCell<Option<State>>]
    struct HostView;

    impl HostView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.push(egui::Event::PointerMoved(self.point(event)));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.push(egui::Event::PointerMoved(self.point(event)));
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            self.push(egui::Event::PointerMoved(self.point(event)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.push(egui::Event::PointerGone);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.button(event, egui::PointerButton::Primary, true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.button(event, egui::PointerButton::Primary, false);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.button(event, egui::PointerButton::Secondary, true);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.button(event, egui::PointerButton::Secondary, false);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let (dx, dy) = (event.scrollingDeltaX() as f32, event.scrollingDeltaY() as f32);
            // A mouse wheel's line steps, in points as a trackpad's are.
            let lines = if event.hasPreciseScrollingDeltas() { 1.0 } else { 16.0 };
            let modifiers = self.modifiers();
            self.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(dx, dy) * lines,
                phase: egui::TouchPhase::Move,
                modifiers,
                source: egui::MouseWheelSource::Unknown,
            });
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.key(event, true);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            self.key(event, false);
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            let modifiers = modifiers(event.modifierFlags());
            if let Some(state) = &mut *self.ivars().borrow_mut() {
                state.modifiers = modifiers;
            }
        }

        // The Edit menu's rows, sent here as the first responder.
        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            self.push(egui::Event::Copy);
        }

        #[unsafe(method(cut:))]
        fn cut(&self, _sender: Option<&AnyObject>) {
            self.push(egui::Event::Cut);
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            // SAFETY: AppKit's constant.
            let text = NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString });
            if let Some(text) = text {
                self.push(egui::Event::Paste(text.to_string()));
            }
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            let modifiers = egui::Modifiers::COMMAND;
            self.push(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers });
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn did_change_backing(&self) {
            self.paint();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: CGSize) {
            // SAFETY: NSView's own, with the size AppKit gave.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            // At once, so a resize never shows a stretched frame.
            self.paint();
        }
    }
);

impl HostView {
    fn point(&self, event: &NSEvent) -> egui::Pos2 {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        egui::pos2(p.x as f32, p.y as f32)
    }

    fn modifiers(&self) -> egui::Modifiers {
        self.ivars().borrow().as_ref().map_or_else(egui::Modifiers::default, |s| s.modifiers)
    }

    fn button(&self, event: &NSEvent, button: egui::PointerButton, pressed: bool) {
        let (pos, modifiers) = (self.point(event), modifiers(event.modifierFlags()));
        self.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
    }

    fn key(&self, event: &NSEvent, pressed: bool) {
        let modifiers = modifiers(event.modifierFlags());
        let chars = event.charactersIgnoringModifiers().map(|c| c.to_string()).unwrap_or_default();
        if let Some(key) = key(event.keyCode(), &chars) {
            self.push(egui::Event::Key { key, physical_key: None, pressed, repeat: pressed && event.isARepeat(), modifiers });
        }
        if pressed && !modifiers.command && !modifiers.ctrl {
            let text: String = event.characters().map(|c| c.to_string()).unwrap_or_default();
            // Not the arrows' and function keys' private characters, nor control ones.
            let text: String = text.chars().filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c)).collect();
            if !text.is_empty() {
                self.push(egui::Event::Text(text));
            }
        }
    }

    fn push(&self, event: egui::Event) {
        if let Some(state) = &mut *self.ivars().borrow_mut() {
            state.events.push(event);
            state.due = Some(Instant::now());
        }
    }

    /// A frame if one is due.
    fn tick(&self) {
        let due = self.ivars().borrow().as_ref().and_then(|s| s.due);
        if due.is_some_and(|d| d <= Instant::now()) {
            self.paint();
        }
    }

    /// Lays out and draws a frame now.
    fn paint(&self) {
        let Some(window) = self.window() else { return };
        let scale = window.backingScaleFactor();
        let size = self.bounds().size;
        let mut slot = self.ivars().borrow_mut();
        let Some(state) = slot.as_mut() else { return };
        let pixels = CGSize::new((size.width * scale).round().max(1.0), (size.height * scale).round().max(1.0));
        if state.layer.drawableSize() != pixels {
            state.layer.setContentsScale(scale);
            state.layer.setDrawableSize(pixels);
        }
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.width as f32, size.height as f32))),
            time: Some(state.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut state.events),
            focused: window.isKeyWindow(),
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale as f32);
        let draw = &mut state.draw;
        let mut output = state.ctx.run_ui(input, |ui| draw(ui));
        let primitives = state.ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        autoreleasepool(|_| {
            let (Some(drawable), Some(commands)) = (state.layer.nextDrawable(), state.queue.commandBuffer()) else { return };
            let texture = drawable.texture();
            // SAFETY: index 0 is always a valid colour attachment slot.
            let attachment = unsafe { state.clear.colorAttachments().objectAtIndexedSubscript(0) };
            attachment.setTexture(Some(&texture));
            if let Some(encoder) = commands.renderCommandEncoderWithDescriptor(&state.clear) {
                encoder.endEncoding();
            }
            attachment.setTexture(None);
            let place = Place::new([0.0, 0.0], scale as f32, [pixels.width as f32, pixels.height as f32], false);
            state.painter.paint(&commands, &texture, place, &primitives, &output.textures_delta, None);
            let drawable: &ProtocolObject<dyn MTLDrawable> = ProtocolObject::from_ref(&*drawable);
            commands.presentDrawable(drawable);
            commands.commit();
        });
        output.textures_delta.clear();
        let delay = output.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        state.due = (delay < Duration::from_secs(3600)).then(|| Instant::now() + delay);
        let platform = std::mem::take(&mut output.platform_output);
        drop(slot);
        apply(platform);
    }
}

/// egui's asks of the platform: the cursor, the clipboard, a link opened.
fn apply(platform: egui::PlatformOutput) {
    let cursor = match platform.cursor_icon {
        egui::CursorIcon::PointingHand => NSCursor::pointingHandCursor(),
        egui::CursorIcon::Text => NSCursor::IBeamCursor(),
        egui::CursorIcon::NotAllowed | egui::CursorIcon::NoDrop => NSCursor::operationNotAllowedCursor(),
        _ => NSCursor::arrowCursor(),
    };
    cursor.set();
    for command in platform.commands {
        match command {
            egui::OutputCommand::CopyText(text) => {
                let board = NSPasteboard::generalPasteboard();
                board.clearContents();
                // SAFETY: AppKit's constant.
                board.setString_forType(&NSString::from_str(&text), unsafe { NSPasteboardTypeString });
            }
            egui::OutputCommand::OpenUrl(open) => {
                if let Some(url) = NSURL::URLWithString(&NSString::from_str(&open.url)) {
                    NSWorkspace::sharedWorkspace().openURL(&url);
                }
            }
            _ => {}
        }
    }
}

fn modifiers(flags: NSEventModifierFlags) -> egui::Modifiers {
    let command = flags.contains(NSEventModifierFlags::Command);
    egui::Modifiers {
        alt: flags.contains(NSEventModifierFlags::Option),
        ctrl: flags.contains(NSEventModifierFlags::Control),
        shift: flags.contains(NSEventModifierFlags::Shift),
        mac_cmd: command,
        command,
    }
}

/// The egui key of a Mac key code; a letter or digit by its character.
fn key(code: u16, chars: &str) -> Option<egui::Key> {
    use egui::Key;
    Some(match code {
        36 | 76 => Key::Enter,
        48 => Key::Tab,
        49 => Key::Space,
        51 => Key::Backspace,
        53 => Key::Escape,
        117 => Key::Delete,
        115 => Key::Home,
        119 => Key::End,
        116 => Key::PageUp,
        121 => Key::PageDown,
        123 => Key::ArrowLeft,
        124 => Key::ArrowRight,
        125 => Key::ArrowDown,
        126 => Key::ArrowUp,
        _ => return Key::from_name(&chars.to_uppercase()),
    })
}

/// egui content in a view of its own: a window's, or laid over another view.
pub struct Host {
    view: Retained<HostView>,
    timer: Retained<NSTimer>,
}

impl Host {
    /// A view `rect` in size drawn by `draw`. `opaque`: on black; else on nothing, over what is
    /// under it.
    pub fn new(mtm: MainThreadMarker, rect: CGRect, opaque: bool, draw: Draw) -> Option<Self> {
        let device = MTLCreateSystemDefaultDevice()?;
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setOpaque(opaque);
        let clear = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 is always a valid colour attachment slot.
        let attachment = unsafe { clear.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setStoreAction(MTLStoreAction::Store);
        attachment.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: if opaque { 1.0 } else { 0.0 } });
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::overlay::fonts::definitions());
        let state = State {
            ctx,
            painter: Painter::new(device.clone())?,
            queue: device.newCommandQueue()?,
            layer: layer.clone(),
            clear,
            draw,
            events: Vec::new(),
            modifiers: egui::Modifiers::default(),
            started: Instant::now(),
            due: Some(Instant::now()),
        };
        let view: Retained<HostView> = {
            let alloc = HostView::alloc(mtm).set_ivars(RefCell::new(Some(state)));
            // SAFETY: NSView's designated initialiser.
            unsafe { msg_send![super(alloc), initWithFrame: rect] }
        };
        // A layer-hosting view, as the stream window's.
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
        // Each screen refresh at most: draws only when a frame is due.
        let ticking = view.clone();
        let block = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| ticking.tick());
        // SAFETY: the block keeps the view; the timer runs on this (main) thread's loop, in
        // every mode, so it draws through a live resize too.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(1.0 / 120.0, true, &block) };
        // SAFETY: the main run loop, and its common modes constant.
        unsafe { objc2_foundation::NSRunLoop::mainRunLoop().addTimer_forMode(&timer, objc2_foundation::NSRunLoopCommonModes) };
        Some(Self { view, timer })
    }

    pub fn view(&self) -> &NSView {
        &self.view
    }

    /// Something the drawing reads changed: a frame now.
    pub fn redraw(&self) {
        if let Some(state) = &mut *self.view.ivars().borrow_mut() {
            state.due = Some(Instant::now());
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The timer's block holds the view: stopped, both go.
        self.timer.invalidate();
    }
}

/// Where a window of the app goes as it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Centred on the main window (Settings › Center the Game Window on the Main Window, on by
    /// default), or in the middle of the display in use.
    Middle,
    /// Where it was last left, on the same display (Settings › Remember Window Position, on by
    /// default), saved under this name as it moves; `Middle` the first time.
    Remembered(&'static str),
}

/// What a window of the app is like, before its content.
#[derive(Debug, Clone, Copy)]
pub struct WindowSpec<'a> {
    pub title: &'a str,
    /// Points, its content.
    pub size: (f64, f64),
    pub min: (f64, f64),
    /// Points, its content at most; none, as large as the person makes it.
    pub max: Option<(f64, f64)>,
    /// The taller title bar of a window with a unified toolbar, as SwiftUI's library.
    pub toolbar: bool,
    pub placement: Placement,
}

/// Every window of the app: titled, closable, resizable, its content under a transparent title
/// bar with no title, no smaller than `min` points, in its place. `HostWindow` (egui) and the
/// game window (`StreamWindow`, the picture) are this with content of their own.
pub fn new_window(mtm: MainThreadMarker, spec: WindowSpec) -> Retained<NSWindow> {
    let WindowSpec { title, size: (width, height), min, max, toolbar, placement } = spec;
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width.max(min.0), height.max(min.1)));
    // SAFETY: plain initialiser with valid arguments, on the main thread.
    let window =
        unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect, style, NSBackingStoreType::Buffered, false) };
    // SAFETY: we hold a strong reference, so AppKit must not also release it on close.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str(title));
    // A document window's own appearing and closing: it grows into place, and shrinks and
    // fades away, as Finder's and Safari's do.
    window.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::DocumentWindow);
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    if toolbar {
        window.setToolbar(Some(&NSToolbar::new(mtm)));
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
    }
    window.setContentMinSize(CGSize::new(min.0, min.1));
    if let Some((w, h)) = max {
        window.setContentMaxSize(CGSize::new(w, h));
    }
    middle(mtm, &window);
    if let Placement::Remembered(name) = placement
        && settings::bool(settings::REMEMBER_WINDOW_PLACE, true)
    {
        // AppKit keeps it on a connected display, and saves each move from here.
        let saved = remembered(mtm, name);
        let name = NSString::from_str(name);
        window.setFrameUsingName(&name);
        window.setFrameAutosaveName(&name);
        // AppKit also saves the display's usable area with the frame, and moves the window
        // to the display in use when that area is not what it was: the menu bar shows on the
        // display with the focus only, so a window left on the MacBook's screen came back on
        // the monitor the person was typing on (2026-12-16). The place itself still holds.
        if let Some(frame) = saved {
            window.setFrame_display(frame, false);
        }
    }
    window
}

/// The frame AppKit saved under `name` (`NSWindow Frame <name>`: x, y, width, height, then the
/// display's area), when its middle is on a display that is connected now.
fn remembered(mtm: MainThreadMarker, name: &str) -> Option<CGRect> {
    let key = NSString::from_str(&format!("NSWindow Frame {name}"));
    let text = objc2_foundation::NSUserDefaults::standardUserDefaults().stringForKey(&key)?.to_string();
    let n: Vec<f64> = text.split_whitespace().take(4).filter_map(|v| v.parse().ok()).collect();
    let [x, y, w, h] = n[..] else { return None };
    let middle = CGPoint::new(x + w / 2.0, y + h / 2.0);
    let on_a_display = objc2_app_kit::NSScreen::screens(mtm).iter().any(|s| {
        let r = s.frame();
        (r.origin.x..r.origin.x + r.size.width).contains(&middle.x) && (r.origin.y..r.origin.y + r.size.height).contains(&middle.y)
    });
    (w > 0.0 && h > 0.0 && on_a_display).then(|| CGRect::new(CGPoint::new(x, y), CGSize::new(w, h)))
}

/// `window` centred on the main window (Settings › Center the Game Window on the Main Window, on by
/// default), or, with that setting off or no main window, on the display in use (`center`,
/// which took the key window's: the person's other monitor, at times).
fn middle(mtm: MainThreadMarker, window: &NSWindow) {
    let main = settings::bool(settings::CENTER_ON_MAIN_WINDOW, true).then(crate::mac::library::frame).flatten();
    if !main.is_some_and(|f| center_on(mtm, window, f)) {
        window.center();
    }
}

/// `window` with its middle on `other`'s, kept inside the visible part (clear of the menu bar
/// and the Dock) of the display under `other`'s middle. False with no display there.
pub fn center_on(mtm: MainThreadMarker, window: &NSWindow, other: CGRect) -> bool {
    let (x, y) = (other.origin.x + other.size.width / 2.0, other.origin.y + other.size.height / 2.0);
    let screens = objc2_app_kit::NSScreen::screens(mtm);
    let Some(screen) = screens.iter().find(|s| {
        let r = s.frame();
        (r.origin.x..r.origin.x + r.size.width).contains(&x) && (r.origin.y..r.origin.y + r.size.height).contains(&y)
    }) else {
        return false;
    };
    let (area, size) = (screen.visibleFrame(), window.frame().size);
    // Inside the area, the left and top edges winning when the window is the larger.
    let left = (x - size.width / 2.0).min(area.origin.x + area.size.width - size.width).max(area.origin.x);
    let bottom = (y - size.height / 2.0).max(area.origin.y).min(area.origin.y + area.size.height - size.height);
    window.setFrameOrigin(CGPoint::new(left, bottom));
    true
}

/// A window of egui content.
pub struct HostWindow {
    pub window: Retained<NSWindow>,
    host: Host,
    backdrop: Option<crate::mac::gloss::Gloss>,
}

impl HostWindow {
    /// A window as `spec` says ([`new_window`]), drawn by `draw`. `backdrop`: the egui drawn
    /// over a `Gloss`, which the drawing places ([`Self::backdrop`]).
    pub fn open(mtm: MainThreadMarker, spec: WindowSpec, backdrop: bool, draw: Draw) -> Option<Self> {
        let window = new_window(mtm, spec);
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), window.contentRectForFrameRect(window.frame()).size);
        let backdrop = if backdrop { crate::mac::gloss::Gloss::new(mtm) } else { None };
        let host = Host::new(mtm, rect, backdrop.is_none(), draw)?;
        match &backdrop {
            Some(gloss) => {
                // `Color.ink` under it all, where the backdrop hasn't drawn yet.
                window.setBackgroundColor(Some(&objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(
                    3.0 / 255.0,
                    5.0 / 255.0,
                    9.0 / 255.0,
                    1.0,
                )));
                let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
                // Under it all, the desktop behind the window, blurred, as a sidebar's material:
                // what shows wherever the backdrop doesn't cover (the sidebar).
                let behind = objc2_app_kit::NSVisualEffectView::initWithFrame(objc2_app_kit::NSVisualEffectView::alloc(mtm), rect);
                behind.setMaterial(objc2_app_kit::NSVisualEffectMaterial::Sidebar);
                behind.setBlendingMode(objc2_app_kit::NSVisualEffectBlendingMode::BehindWindow);
                behind.setState(objc2_app_kit::NSVisualEffectState::FollowsWindowActiveState);
                // The dark one, as the page is, whatever the system's appearance.
                // SAFETY: an AppKit constant, read on the main thread.
                let dark = objc2_app_kit::NSAppearance::appearanceNamed(unsafe { objc2_app_kit::NSAppearanceNameDarkAqua });
                objc2_app_kit::NSAppearanceCustomization::setAppearance(&*behind, dark.as_deref());
                behind.setAutoresizingMask(
                    objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                content.addSubview(&behind);
                // The whole window until the first pass places it beside the sidebar: a point
                // square, it left the sidebar's grey showing everywhere as the window appeared.
                gloss.view().setFrame(rect);
                content.addSubview(&gloss.view());
                host.view.setAutoresizingMask(
                    objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                content.addSubview(&host.view);
                window.setContentView(Some(&content));
            }
            None => window.setContentView(Some(&host.view)),
        }
        window.makeFirstResponder(Some(&host.view));
        Some(Self { window, host, backdrop })
    }

    /// The window's `Gloss`, if it was opened with one.
    pub fn backdrop(&self) -> Option<&crate::mac::gloss::Gloss> {
        self.backdrop.as_ref()
    }

    /// Something the drawing reads changed: a frame now.
    pub fn redraw(&self) {
        self.host.redraw();
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
    }
}
