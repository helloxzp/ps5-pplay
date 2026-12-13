//! What lies over the picture while there is no game to see, from StreamView.swift: the
//! connecting screen (`ConnectingView`, its ring `Vortex` and the arrival that opens onto the
//! game), `Reconnecting`, and the failure's `MessageScreen`. Drawn with egui in a view of its own
//! over the picture ([`super::window::StreamWindow::cover`]): the overlay is drawn into the
//! video's frames, and there is none before the first.
//!
//! ponytail: no Gloss backdrop behind the failure (a flat dark gradient), no glass (a flat
//! translucent fill), no blur on the ring's glow (wide faint strokes), no connect chime; the
//! failure has no VPN note, no last game's summary and no Sign In.

use std::cell::RefCell;
use std::f32::consts::TAU;
use std::rc::Rc;

use egui::text::LayoutJob;
use egui::{Align, Color32, FontFamily, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};

use crate::mac::host::Host;
use crate::tr::tr;

#[derive(Debug, Clone, PartialEq)]
pub enum Cover {
    /// `ConnectingView`: the console's name and what is happening now ("Connecting…").
    Connecting { name: String, step: String, waking: bool },
    Reconnecting,
    /// The failure's `MessageScreen`: Try Again (or Reconnect) and Close.
    Failed { title: String, message: String, retry: String },
}

struct Shown {
    cover: Cover,
    /// When the first picture came in (egui's clock): the arrival plays from then.
    arriving: Option<f64>,
    /// The arrival's end was reported.
    arrived: bool,
    flow: Flow,
}

/// The cover's view; its buttons report to [`super::screen::App::cover_action`].
pub struct CoverView {
    host: Host,
    shown: Rc<RefCell<Shown>>,
}

impl CoverView {
    pub fn new(mtm: MainThreadMarker, cover: Cover) -> Option<Self> {
        let shown = Rc::new(RefCell::new(Shown { cover, arriving: None, arrived: false, flow: Flow::default() }));
        let drawn = Rc::clone(&shown);
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(320.0, 180.0));
        let host = Host::new(mtm, rect, false, Box::new(move |ui| draw(ui, &mut drawn.borrow_mut())))?;
        Some(Self { host, shown })
    }

    pub fn view(&self) -> &NSView {
        self.host.view()
    }

    pub fn cover(&self) -> Cover {
        self.shown.borrow().cover.clone()
    }

    /// Shows `cover` in place of what was shown; the ring keeps turning.
    pub fn set(&self, cover: Cover) {
        let mut shown = self.shown.borrow_mut();
        shown.cover = cover;
        shown.arriving = None;
        shown.arrived = false;
        drop(shown);
        self.host.redraw();
    }

    /// The first picture is in: the arrival plays, then reports `arrived`.
    pub fn arrive(&self) {
        self.shown.borrow_mut().arriving = Some(f64::NAN);
        self.host.redraw();
    }
}

fn report(id: &'static str) {
    rp_media::apple::window::run_on_main(move || crate::mac::with_app(|app| app.cover_action(id)));
}

/// `Color.ink`.
const INK: Color32 = Color32::from_rgb(3, 5, 9);
/// `Color.playStationBlue`.
const BLUE: [f32; 3] = [0.0, 0x70 as f32 / 255.0, 0xD1 as f32 / 255.0];
/// The accent colour, as the prominent capsule fills.
const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
const SECONDARY: Color32 = crate::overlay::ui::SECONDARY;
const SEMIBOLD: f32 = crate::overlay::ui::SEMIBOLD;
/// The Mac's `.title3`, `.body`; `screenTitle`.
const TITLE3: f32 = 15.0;
const BODY: f32 = 13.0;
const SCREEN_TITLE: f32 = 32.0;

fn draw(ui: &mut egui::Ui, shown: &mut Shown) {
    let rect = ui.ctx().content_rect();
    let now = ui.input(|i| i.time);
    match shown.cover.clone() {
        Cover::Connecting { name, step, waking } => connecting(ui, rect, now, shown, &name, &step, waking),
        Cover::Reconnecting => reconnecting(ui, rect, now),
        Cover::Failed { title, message, retry } => failed(ui, rect, &title, &message, &retry),
    }
}

// MARK: Connecting

fn connecting(ui: &mut egui::Ui, rect: Rect, now: f64, shown: &mut Shown, name: &str, step: &str, waking: bool) {
    let painter = ui.painter().clone();
    let size = rect.size();
    let middle = rect.center();
    // The arrival: beat one lifts (the controls fall away, the light crosses), beat two opens.
    if shown.arriving.is_some_and(f64::is_nan) {
        shown.arriving = Some(now);
    }
    let t = shown.arriving.map(|at| (now - at) as f32);
    let lift = t.map_or(0.0, |t| ease_out((t / 0.35).min(1.0)));
    let open = t.map_or(0.0, |t| ease_out(((t - 0.35) / 0.7).clamp(0.0, 1.0)));
    if t.is_some_and(|t| t >= 1.1) && !shown.arrived {
        shown.arrived = true;
        report("arrived");
    }
    let reach = size.length() * 1.3;

    // The dark, with a widening hole the game shows through.
    if open <= 0.0 {
        painter.rect_filled(rect, 0.0, INK);
    } else {
        painter.add(hole(middle, open * reach / 2.0, reach));
    }
    // The arrival's light: one band entering off one edge and leaving off the other.
    if let Some(t) = t {
        let across = ease_in_out((t / 1.0).min(1.0));
        let x = middle.x + (across * 2.0 - 1.0) * size.x;
        painter.add(band(pos2(x, middle.y), size.x * 0.3, size.y * 2.0, lift));
    }

    // The ring.
    let side = Vortex::width(size);
    let target = if t.is_some() { (1.35, 0.7) } else if waking { (0.4, 3.5) } else { (1.0, 0.7) };
    let (turn, energy) = shown.flow.advance(now, target);
    let scale = lerp(lerp(1.0, 0.94, lift), reach / side, open);
    Vortex::draw(&painter, middle, side * scale, turn, energy, 1.0 - open);

    // The name inside the ring, then what is happening and Cancel.
    let room = Vortex::room(size);
    let fade = 1.0 - open;
    let title = galley(ui, name, SCREEN_TITLE * lerp(1.0, 1.12, lift), 700.0, Color32::WHITE.gamma_multiply(fade), room);
    let below = 1.0 - lift;
    let step = galley(ui, step, TITLE3, 400.0, SECONDARY.gamma_multiply(below), room);
    let cancel = tr("Cancel");
    let button = button_size(ui, &[&cancel]);
    let height = title.size().y + 6.0 + step.size().y + 28.0 + button.y;
    let mut y = middle.y - height / 2.0;
    centred(&painter, &title, middle.x, y);
    y += title.size().y + 6.0 + lift * 10.0;
    centred(&painter, &step, middle.x, y);
    y += step.size().y + 28.0;
    let at = Rect::from_min_size(pos2(middle.x - button.x / 2.0, y), button);
    if below > 0.0 && capsule(ui, at, &cancel, false, below, t.is_none()) {
        report("cancel");
    }
    if t.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        report("cancel");
    }
    ui.ctx().request_repaint();
}

/// Ink everywhere but a circle of `radius` about `centre`, its last fifth a soft edge.
fn hole(centre: Pos2, radius: f32, far: f32) -> Shape {
    const STEPS: u32 = 72;
    let mut mesh = Mesh::default();
    for i in 0..STEPS {
        let a = i as f32 / STEPS as f32 * TAU;
        let d = vec2(a.cos(), a.sin());
        mesh.colored_vertex(centre + d * radius * 0.8, Color32::TRANSPARENT);
        mesh.colored_vertex(centre + d * radius, INK);
        mesh.colored_vertex(centre + d * (radius + far), INK);
    }
    for i in 0..STEPS {
        let (a, b) = (i * 3, (i + 1) % STEPS * 3);
        for k in 0..2 {
            mesh.add_triangle(a + k, b + k, a + k + 1);
            mesh.add_triangle(b + k, b + k + 1, a + k + 1);
        }
    }
    Shape::mesh(mesh)
}

/// The arrival's light: `width` wide and `height` tall about `centre`, turned 16°, clear at its
/// edges and lit in its middle, adding to what is under it.
fn band(centre: Pos2, width: f32, height: f32, opacity: f32) -> Shape {
    let [r, g, b] = BLUE.map(|c| lerp(c, 1.0, 0.35));
    let lit = additive([r, g, b], 0.5 * opacity);
    let (sin, cos) = 16f32.to_radians().sin_cos();
    let turn = |x: f32, y: f32| centre + vec2(x * cos - y * sin, x * sin + y * cos);
    let mut mesh = Mesh::default();
    for (x, color) in [(-width / 2.0, Color32::TRANSPARENT), (0.0, lit), (width / 2.0, Color32::TRANSPARENT)] {
        mesh.colored_vertex(turn(x, -height / 2.0), color);
        mesh.colored_vertex(turn(x, height / 2.0), color);
    }
    for k in [0, 2] {
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    Shape::mesh(mesh)
}

/// `rgb` at `alpha`, added to what is under it (`.plusLighter`): premultiplied with no alpha.
fn additive([r, g, b]: [f32; 3], alpha: f32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0) * 255.0;
    Color32::from_rgba_premultiplied((r * a) as u8, (g * a) as u8, (b * a) as u8, 0)
}

/// `Vortex`: a ring of light streams turning about the middle, few and dim while the console
/// wakes, a bright fast ring once Couchjet is reaching it.
struct Vortex;

/// One stream's traits, fixed for every launch.
struct Stream {
    stray: f32,
    speed: f32,
    start: f32,
    length: f32,
    swell_rate: f32,
    swell_start: f32,
    color: [f32; 3],
    glow: f32,
    weight: f32,
}

impl Stream {
    fn all() -> &'static [Stream] {
        static ALL: std::sync::OnceLock<Vec<Stream>> = std::sync::OnceLock::new();
        ALL.get_or_init(|| {
            (0..84)
                .map(|i| {
                    let (a, b, c, d) = (hash(i, 1), hash(i, 2), hash(i, 3), hash(i, 4));
                    let ice = [0.84, 0.92, 1.0];
                    Stream {
                        stray: (2.0 * a - 1.0) * (2.0 * a - 1.0).abs(),
                        speed: 1.0 + 1.3 * b,
                        start: c * TAU,
                        length: 0.35 + 1.1 * c,
                        swell_rate: 0.6 + d,
                        swell_start: b * TAU,
                        color: [0, 1, 2].map(|k| lerp(BLUE[k], ice[k], d * d)),
                        glow: lerp(0.25, 1.0, b),
                        weight: 0.8 + 2.4 * d * d,
                    }
                })
                .collect()
        })
    }
}

/// A fixed number in 0...1 for each stream and trait.
fn hash(stream: u32, trait_: u32) -> f32 {
    let x = (f64::from(stream) * 127.1 + f64::from(trait_) * 311.7).sin() * 43758.5453;
    (x - x.floor()) as f32
}

impl Vortex {
    /// The ring's middle line, as a part of the square it is drawn in.
    const RING: f32 = 0.4;

    /// The side of the square the vortex is drawn in.
    fn width(size: Vec2) -> f32 {
        (size.x.min(size.y) * 0.8).clamp(340.0, 600.0)
    }

    /// How wide the words inside the ring may be.
    fn room(size: Vec2) -> f32 {
        let clear = Self::width(size) * Self::RING * 0.76;
        let rise = 64.0f32;
        2.0 * (clear * clear - rise * rise).max(0.0).sqrt()
    }

    fn draw(painter: &egui::Painter, centre: Pos2, side: f32, turn: f32, energy: f32, opacity: f32) {
        let ring = side * Self::RING;
        let lit = energy.min(1.0);
        let scatter = lerp(0.22, 0.10, lit);
        let reach = lerp(0.45, 1.0, lit);
        let brightness = lerp(0.12, 1.0, energy) * opacity;
        let thickness = side / 360.0;
        let mut glow = Vec::new();
        let mut sharp = Vec::new();
        for s in Stream::all() {
            let stray = s.stray * scatter;
            let head = turn * s.speed * (1.0 - 1.5 * stray) + s.start;
            let length = s.length * reach;
            let middle = 1.0 + stray + 0.012 * (turn * s.swell_rate + s.swell_start).sin();
            let point = |back: f32| {
                let angle = head - back * length;
                let radius = ring * (middle + 0.07 * back * back);
                centre + vec2(angle.cos(), angle.sin()) * radius
            };
            let width = thickness * s.weight;
            for step in 0..10 {
                let (b0, b1) = (step as f32 / 10.0, (step + 1) as f32 / 10.0);
                // Full at the head, clear at the tail.
                let alpha = s.glow * brightness * (1.0 - b0);
                let segment = [point(b0), point(b1)];
                glow.push(Shape::line_segment(segment, Stroke::new(width + side / 24.0, additive(s.color, alpha * 0.08))));
                sharp.push(Shape::line_segment(segment, Stroke::new(width, additive(s.color, alpha))));
            }
        }
        painter.extend(glow);
        painter.extend(sharp);
    }
}

/// How far the ring has turned and how lit it is, eased frame to frame.
#[derive(Default)]
struct Flow {
    last: Option<f64>,
    turn: f32,
    energy: f32,
}

impl Flow {
    /// Toward `target` light in about `seconds`.
    fn advance(&mut self, now: f64, (target, seconds): (f32, f32)) -> (f32, f32) {
        if let Some(last) = self.last {
            let step = ((now - last) as f32).clamp(0.0, 1.0 / 15.0);
            self.energy += (target - self.energy) * (step * 3.0 / seconds).min(1.0);
            self.turn += step * lerp(0.3, 1.0, self.energy);
        }
        self.last = Some(now);
        (self.turn, self.energy)
    }
}

// MARK: Reconnecting

fn reconnecting(ui: &mut egui::Ui, rect: Rect, now: f64) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, Color32::BLACK.gamma_multiply(0.55));
    let text = galley(ui, &tr("Reconnecting…"), TITLE3, 510.0, Color32::WHITE, f32::INFINITY);
    let inner = vec2(text.size().x.max(30.0), 30.0 + 14.0 + text.size().y);
    let panel = Rect::from_center_size(rect.center(), inner + vec2(56.0, 40.0));
    painter.rect_filled(panel, 16.0, Color32::from_rgba_unmultiplied(40, 40, 44, 235));
    let top = panel.top() + 20.0;
    crate::overlay::switching::spinner(painter, pos2(panel.center().x, top + 15.0), now, 0.6);
    centred(painter, &text, panel.center().x, top + 44.0);
    ui.ctx().request_repaint();
}

// MARK: Failed

fn failed(ui: &mut egui::Ui, rect: Rect, title: &str, message: &str, retry: &str) {
    let painter = ui.painter().clone();
    // `Backdrop(palette: .offline, quiet: true)`, flat.
    let mut mesh = Mesh::default();
    let (top, bottom) = (Color32::from_rgb(0x1D, 0x1C, 0x1B), Color32::from_rgb(0x0B, 0x0B, 0x0B));
    for (p, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.left_bottom(), bottom), (rect.right_bottom(), bottom)] {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));

    let title = galley(ui, title, SCREEN_TITLE, 700.0, Color32::WHITE, rect.width() - 80.0);
    let message = galley(ui, message, BODY, 400.0, SECONDARY, 380.0);
    let height = title.size().y + 8.0 + message.size().y + 32.0 + 40.0 + 12.0 + 40.0;
    let mut y = (rect.center().y - height / 2.0).max(rect.top() + 40.0);
    let x = rect.center().x;
    centred(&painter, &title, x, y);
    y += title.size().y + 8.0;
    centred(&painter, &message, x, y);
    y += message.size().y + 32.0;
    let close_title = tr("Close");
    let size = button_size(ui, &[retry, &close_title]);
    let primary = Rect::from_min_size(pos2(x - size.x / 2.0, y), size);
    let close = primary.translate(vec2(0.0, 52.0));
    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    if capsule(ui, primary, retry, true, 1.0, true) || enter {
        report("retry");
    }
    if capsule(ui, close, &close_title, false, 1.0, true) || escape {
        report("close");
    }
}

// MARK: Pieces

/// Every cover button's size (`glassCapsuleButton`, 40 tall): the longest of `words` with 26
/// either side, and no narrower than 160, so Cancel and the failure's pair are one width.
fn button_size(ui: &egui::Ui, words: &[&str]) -> Vec2 {
    let widest = words.iter().map(|s| galley(ui, s, BODY, SEMIBOLD, Color32::WHITE, f32::INFINITY).size().x).fold(0.0, f32::max);
    vec2((widest + 52.0).max(160.0), 40.0)
}

/// A capsule button: the accent's when `prominent`, else plain translucent white. True when
/// clicked.
fn capsule(ui: &mut egui::Ui, rect: Rect, title: &str, prominent: bool, opacity: f32, enabled: bool) -> bool {
    let response = ui.interact(rect, egui::Id::unique(("cover", title)), if enabled { Sense::click() } else { Sense::hover() });
    let fill = match (prominent, response.is_pointer_button_down_on()) {
        (true, false) => ACCENT,
        (true, true) => ACCENT.gamma_multiply(0.75),
        // `CapsuleButtonStyle`: white at 14%, 30% pressed.
        (false, false) => Color32::from_white_alpha(36),
        (false, true) => Color32::from_white_alpha(77),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, rect.height() / 2.0, fill.gamma_multiply(opacity));
    // Semibold on every one, as the SwiftUI screen's.
    let text = galley(ui, title, BODY, SEMIBOLD,Color32::WHITE.gamma_multiply(opacity), rect.width() - 24.0);
    centred(painter, &text, rect.center().x, rect.center().y - text.size().y / 2.0);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    response.clicked()
}

/// `s` centred in lines no wider than `wrap`, at `size` and `weight` on SF's weight axis.
fn galley(ui: &egui::Ui, s: &str, size: f32, weight: f32, color: Color32, wrap: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob { halign: Align::Center, ..Default::default() };
    job.wrap.max_width = wrap;
    job.append(s, 0.0, crate::overlay::fonts::format(FontId::new(size, FontFamily::Proportional), color, weight));
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

/// `galley` with its middle at `x` and its top at `y`. A centred layout's lines sit about x = 0,
/// so its rect starts left of zero: placed by its own rect, not its size.
fn centred(painter: &egui::Painter, galley: &std::sync::Arc<egui::Galley>, x: f32, y: f32) {
    let rect = galley.rect;
    painter.galley(pos2(x - rect.center().x, y - rect.top()), galley.clone(), Color32::WHITE);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
