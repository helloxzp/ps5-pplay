//! What the app draws over the picture (its stream screen: rp-app's `overlay`), into each
//! frame's drawable after the picture. rp-media knows only this: something to call with the
//! frame's command buffer and texture, and a flag saying it changed, which wakes the pace thread
//! to draw the last picture again when no new frame is coming to carry the change.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLCommandBuffer, MTLDevice, MTLTexture};
use objc2_quartz_core::CAMetalLayer;

/// The picture drawn again, small, for glass to blur; asked for only when glass is shown.
pub type Backdrop<'a> = &'a mut dyn FnMut() -> Option<Retained<ProtocolObject<dyn MTLTexture>>>;

/// Draws over the picture. Made and used on the present thread only.
pub trait Overlay {
    /// Draws into `target`, the drawable's texture of `layer`, after the picture. `hdr`: the
    /// drawable holds extended-range colour.
    fn draw(
        &mut self,
        commands: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        layer: &CAMetalLayer,
        hdr: bool,
        backdrop: Backdrop,
    );
}

/// Makes an overlay for a sink's Metal device; `None` when it cannot.
pub type Maker = Box<dyn Fn(Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Box<dyn Overlay>> + Send + Sync>;
type Waker = Box<dyn Fn() + Send + Sync>;
pub(super) type Now = Box<dyn Fn() -> bool + Send + Sync>;

static MAKER: Mutex<Option<Maker>> = Mutex::new(None);
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);
static NOW: Mutex<Option<Now>> = Mutex::new(None);
static DIRTY: AtomicBool = AtomicBool::new(false);
static RESIZING: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What every sink from now on draws over its picture. Process-wide, like Picture in Picture:
/// the app shows one stream at a time.
pub fn set_maker(maker: Option<Maker>) {
    *lock(&MAKER) = maker;
}

/// An overlay for `device`, if the app gave a maker.
pub(super) fn make(device: Retained<ProtocolObject<dyn MTLDevice>>) -> Option<Box<dyn Overlay>> {
    lock(&MAKER).as_ref().and_then(|make| make(device))
}

/// What the overlay shows changed: draw it again soon, with the last picture if no frame comes.
pub fn changed() {
    DIRTY.store(true, Relaxed);
    if let Some(wake) = &*lock(&WAKER) {
        wake();
    }
}

/// Main thread, while the window is resized live: the last picture and the overlay drawn at the
/// layer's drawable size now and presented with the main thread's Core Animation transaction,
/// so they reach the screen with the window's new frame instead of a refresh or two after it,
/// stretched until then (the content shook as the edge was dragged). False when nothing was
/// drawn (no picture yet, the presenter busy): draw it with [`changed`] then.
pub fn draw_now() -> bool {
    lock(&NOW).as_ref().is_some_and(|now| now())
}

/// The window is being resized live (true until the drag ends): the pace thread presents
/// nothing, because its presents can't go with the main thread's transaction and landed between
/// the window's steps (the content still shook); the app calls [`draw_now`] at each step and on
/// a timer, which shows the newest picture. Frames that come meanwhile are passed over uncounted.
pub fn set_resizing(on: bool) {
    RESIZING.store(on, Relaxed);
    changed();
}

pub(super) fn is_resizing() -> bool {
    RESIZING.load(Relaxed)
}

/// The sink's [`draw_now`]; `None` when the sink goes.
pub(super) fn set_now(now: Option<Now>) {
    *lock(&NOW) = now;
}

/// Draw it again with the next refresh, without waking anyone (it is animating).
pub fn redraw() {
    DIRTY.store(true, Relaxed);
}

/// The sink's pace thread, woken on every change; `None` when the sink goes.
pub(super) fn set_waker(waker: Option<Waker>) {
    *lock(&WAKER) = waker;
}

pub(super) fn is_dirty() -> bool {
    DIRTY.load(Relaxed)
}

/// Clears and returns whether something changed since the last frame drawn.
pub(super) fn take_dirty() -> bool {
    DIRTY.swap(false, Relaxed)
}
