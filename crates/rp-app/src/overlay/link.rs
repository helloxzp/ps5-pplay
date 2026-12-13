//! The app's side of the overlay: what to show, the pointer, and the actions it takes back.
//! Process-wide, like Picture in Picture's renderer: the app shows one stream at a time, and the
//! overlay outlives a stream's restarts (a Picture switch).
//!
//! Anything that changes what the overlay shows tells rp-media (`overlay::changed`), whose pace
//! thread draws the last picture again with it when no new frame is coming to carry the change.
//! The first thing the app sends installs the overlay in rp-media ([`super::install`]).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

/// What the app reports of the pointer, in the video view's points from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    Moved { x: f32, y: f32 },
    /// The primary button, pressed or let go.
    Button { x: f32, y: f32, pressed: bool },
    /// Scrolled by (`dx`, `dy`) points.
    Scroll { dx: f32, dy: f32 },
    /// The pointer left the view.
    Left,
}

/// A picture the app drew for the overlay (an SF Symbol), by name: premultiplied RGBA rows.
#[derive(Debug, PartialEq)]
pub struct Image {
    /// In pixels.
    pub size: [usize; 2],
    /// Pixels a point.
    pub scale: f32,
    pub rgba: Vec<u8>,
}

/// An image and its name.
pub(super) type Named = (String, std::sync::Arc<Image>);

/// A button's id and its frame (x, y, width, height) in the view's points, for a menu to open
/// beside it.
type Actions = Box<dyn Fn(String, [f32; 4]) + Send + Sync>;

#[derive(Default)]
struct Pending {
    /// A new state from the app, not read yet.
    json: Option<String>,
    events: Vec<Input>,
}

#[derive(Default)]
pub(super) struct Link {
    pending: Mutex<Pending>,
    /// Kept for every overlay to come (one a sink), and counted, so each loads what it lacks.
    images: Mutex<(u64, std::collections::HashMap<String, std::sync::Arc<Image>>)>,
    actions: Mutex<Option<Actions>>,
    wants_pointer: AtomicBool,
}

static LINK: std::sync::LazyLock<Link> = std::sync::LazyLock::new(Link::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn link() -> &'static Link {
    &LINK
}

/// What to show, as the app's JSON (`ui::State`).
pub fn set_state(json: String) {
    LINK.set_state(json);
}

/// The pointer, as the app saw it.
pub fn push(input: Input) {
    LINK.push(input);
}

/// A picture `name` in the state stands for, drawn by the app.
pub fn set_image(name: String, image: Image) {
    {
        let mut images = lock(&LINK.images);
        images.0 += 1;
        images.1.insert(name, std::sync::Arc::new(image));
    }
    LINK.touch();
}

/// Where the overlay's buttons report: their ids and frames, on the thread that draws. `None`
/// stops it.
pub fn set_actions(actions: Option<Actions>) {
    *lock(&LINK.actions) = actions;
}

/// Whether the pointer is over something of the overlay's, as of the last frame drawn: the app
/// then keeps its clicks from the game.
pub fn wants_pointer() -> bool {
    LINK.wants_pointer.load(Relaxed)
}

impl Link {
    fn set_state(&self, json: String) {
        lock(&self.pending).json = Some(json);
        self.touch();
    }

    fn push(&self, input: Input) {
        lock(&self.pending).events.push(input);
        self.touch();
    }

    fn touch(&self) {
        super::install();
        rp_media::apple::overlay::changed();
    }

    /// The new state, if any, and the pointer since the last frame.
    pub(super) fn take(&self) -> (Option<String>, Vec<Input>) {
        let mut p = lock(&self.pending);
        (p.json.take(), std::mem::take(&mut p.events))
    }

    /// The images, if their count moved past `seen`, and the new count.
    pub(super) fn images_since(&self, seen: u64) -> Option<(u64, Vec<Named>)> {
        let images = lock(&self.images);
        (images.0 != seen).then(|| (images.0, images.1.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
    }

    pub(super) fn act(&self, id: String, frame: [f32; 4]) {
        if let Some(actions) = &*lock(&self.actions) {
            actions(id, frame);
        }
    }

    pub(super) fn set_wants_pointer(&self, wants: bool) {
        self.wants_pointer.store(wants, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// On a link of its own.
    #[test]
    fn what_the_app_sends_reaches_the_frame_and_its_buttons_report() {
        let link = Link::default();
        link.set_state("{}".into());
        link.push(Input::Moved { x: 1.0, y: 2.0 });
        link.push(Input::Left);
        assert_eq!(link.take(), (Some("{}".into()), vec![Input::Moved { x: 1.0, y: 2.0 }, Input::Left]));
        assert_eq!(link.take(), (None, vec![]));

        let pressed = Arc::new(Mutex::new(Vec::new()));
        let p = Arc::clone(&pressed);
        *lock(&link.actions) = Some(Box::new(move |id, frame| lock(&p).push((id, frame))));
        link.act("end".into(), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(*lock(&pressed), [("end".to_string(), [1.0, 2.0, 3.0, 4.0])]);
    }
}
