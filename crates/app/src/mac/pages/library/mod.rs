//! The library window: Library.swift's list and what it does (search this network, play, the
//! default console, remove), and LibraryView's window. The page itself is drawn in [`view`].
//!
//! ponytail: not carried over yet, each where Library.swift has it: setup through the account
//! and play over the internet.

mod add;
mod crop;
mod edit;
mod setup;
mod summary;
mod transfer;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use objc2::MainThreadMarker;
use media::apple::window::run_on_main;

use crate::mac::host::{HostWindow, Placement, WindowSpec};
use crate::mac::settings::{self, HIDE_LIBRARY, LIBRARY_CONSOLES as CONSOLES, LIBRARY_DEFAULT as DEFAULT, LIBRARY_LAST_PLAYED as LAST_PLAYED, LIBRARY_SELECTION as SELECTION};
use crate::mac::components::sheet;
use crate::mac::data::consoles::{self, Console, State};
use crate::mac::data::backdrop::{self, Backdrop, Choice};
use crate::mac::data::profile::{self, Profile};
pub(in crate::mac) use summary::Summary;

struct Library {
    window: HostWindow,
    consoles: Vec<Console>,
    selection: Option<String>,
    default: Option<String>,
    scanning: bool,
    /// A search has finished since launch: a console that didn't answer is offline, not unknown.
    scanned: bool,
    /// Searches while the list is empty (`keepSearchingWhileEmpty`).
    empty_searches: u32,
    /// The quick connection check: each console's round trip in milliseconds, and whether this
    /// Mac is on a cable.
    rtt: HashMap<String, (f32, bool)>,
    testing: Option<String>,
    /// The sidebar shown or hidden by hand; none until then, when it follows the list's length.
    sidebar: Option<bool>,
    /// Add PlayStation's sheet, while it is up.
    adding: Option<add::Add>,
    /// Set Up's sheet, and Edit's.
    setting_up: Option<setup::Setup>,
    /// The backdrop's picture being cropped.
    cropping: Option<crop::Crop>,
    editing: Option<edit::Edit>,
    /// Each console's last game since launch (`lastGames`, with its `verdicts`).
    last_games: HashMap<String, Summary>,
    /// Local Network is off for this app, as the last search found.
    denied: bool,
    /// The first-launch page is up (`needsWelcome`): no search until it is passed.
    welcome: bool,
    /// A console just added, whose setup opens once Add's sheet has gone (`pairingAfterAdd`).
    set_up_after_add: Option<String>,
    /// The default console was played this launch, or Quick Launch did it (`playedDefault`).
    played_default: bool,
    /// The console whose menu is open, and the control its arrow points at (followed as it moves).
    menu: Option<(String, egui::Id)>,
    /// A closed menu fading out, and since when (egui's clock; none until its first frame).
    leaving: Option<((String, egui::Id), Option<f64>)>,
}

impl Library {
    /// The console's menu fades out.
    fn close_menu(&mut self) {
        if let Some(menu) = self.menu.take() {
            self.leaving = Some((menu, None));
        }
    }

    /// A sheet is up: one at a time.
    fn sheet_open(&self) -> bool {
        self.adding.is_some() || self.setting_up.is_some() || self.editing.is_some() || self.cropping.is_some()
    }
}

thread_local! {
    static LIBRARY: RefCell<Option<Library>> = const { RefCell::new(None) };
}

/// `f` on the library, if there is one and it isn't in use (a frame being drawn).
fn with<R>(f: impl FnOnce(&mut Library) -> R) -> Option<R> {
    super::with(&LIBRARY, f)
}

/// Opens the library window and searches this network.
pub fn open(mtm: MainThreadMarker) {
    let draw = super::drawer(&LIBRARY, view::draw);
    let spec = WindowSpec {
        title: crate::tr::APP_NAME,
        size: (1120.0, 740.0),
        min: (860.0, 600.0),
        max: None,
        toolbar: true,
        placement: Placement::Remembered("main"),
    };
    let Some(window) = HostWindow::open(mtm, spec, true, draw) else { return };
    quit_with(&window.window);
    let consoles = consoles::decode(settings::data(CONSOLES).as_deref());
    let saved = settings::string(SELECTION, "");
    let selection = consoles.iter().find(|c| c.id == saved).or(consoles.first()).map(|c| c.id.clone());
    let default = Some(settings::string(DEFAULT, "")).filter(|d| !d.is_empty());
    // `RP_SHEET=setup` or `edit` opens that sheet for the selected console, for screenshots.
    let sheet = std::env::var("RP_SHEET").unwrap_or_default();
    let selected = consoles.iter().find(|c| Some(&c.id) == selection.as_ref());
    let setting_up = selected.filter(|_| sheet == "setup").map(|c| setup::Setup::new(c.id.clone()));
    let editing = selected.filter(|_| sheet == "edit").map(edit::Edit::new);
    let menu = selected
        .zip(match sheet.as_str() {
            "menu" => Some(egui::Id::unique("more")),
            "switch" => Some(switcher()),
            "backdrop" => Some(backdrop_button()),
            _ => None,
        })
        .map(|(c, at)| (c.id.clone(), at));
    let selected_id = selected.map(|c| c.id.clone());
    // The first launch says what the console needs before anything touches the network.
    let welcome = consoles.is_empty() && !settings::bool(settings::LIBRARY_WELCOMED, false);
    // Settings › Quick Launch, with a default console set up: the game opens straight away,
    // without waiting for the search, and the library stays out of sight until it closes.
    // A sheet asked for at launch (`RP_SHEET`, `RP_ADD`, for screenshots) keeps the library up.
    let quick = default.clone().filter(|id| {
        settings::bool(settings::QUICK_LAUNCH, true)
            && sheet.is_empty()
            && std::env::var_os("RP_ADD").is_none()
            && consoles.iter().any(|c| &c.id == id && c.paired)
    });
    if quick.is_none() {
        window.show();
    }
    LIBRARY.set(Some(Library {
        window,
        consoles,
        selection,
        default,
        scanning: false,
        scanned: false,
        empty_searches: 0,
        rtt: HashMap::new(),
        testing: None,
        // `RP_SIDEBAR=1` opens it at launch, for screenshots.
        sidebar: std::env::var_os("RP_SIDEBAR").map(|_| true),
        // `RP_ADD=1` opens the sheet at launch, for screenshots.
        adding: std::env::var_os("RP_ADD").map(|_| add::Add::default()),
        setting_up,
        // `RP_SHEET=crop`: the kept picture's.
        cropping: selected_id.filter(|_| sheet == "crop").and_then(|id| crop::Crop::new(id.clone(), Backdrop::load(&id).path()?)),
        editing,
        last_games: HashMap::new(),
        denied: false,
        welcome,
        set_up_after_add: None,
        // A screenshot sheet asked for at launch plays nothing on its own either.
        played_default: quick.is_some() || !sheet.is_empty() || std::env::var_os("RP_ADD").is_some(),
        // `RP_SHEET=menu`, `switch` or `backdrop`: that menu, for screenshots.
        menu,
        leaving: None,
    }));
    if let Some(id) = quick {
        play(&id);
    }
    if !welcome {
        scan();
    }
}

/// `playDefaultOnce`: once per launch, after the first search, plays the default console if it
/// is set up and answered on this network (asleep is fine: playing wakes it).
fn play_default_once() {
    let id = with(|l| {
        if std::mem::replace(&mut l.played_default, true) {
            return None;
        }
        let id = l.default.as_ref()?;
        l.consoles.iter().find(|c| &c.id == id && c.paired && c.state != State::Unreachable).map(|c| c.id.clone())
    })
    .flatten();
    if let Some(id) = id {
        play(&id);
    }
}

/// `finishWelcome`: from here on the library searches as it opens.
fn finish_welcome() {
    settings::set_bool(settings::LIBRARY_WELCOMED, true);
    with(|l| l.welcome = false);
}

/// Where the main window is (shown or hidden), for the game window to open on its display.
pub(in crate::mac) fn frame() -> Option<objc2_core_foundation::CGRect> {
    with(|l| l.window.window.frame())
}

/// The app ends as `window`, the main window, is closed by the person (Settings › Quit When
/// the Main Window Closes, on by default), no game open. Its own close only: the app's "after
/// the last window" would end it as a game closed, before the library came back.
fn quit_with(window: &objc2_app_kit::NSWindow) {
    let block = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSNotification>| {
        if settings::bool(settings::QUIT_WITH_MAIN_WINDOW, true)
            && !crate::mac::playing()
            && let Some(mtm) = MainThreadMarker::new()
        {
            objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None);
        }
    });
    // SAFETY: a valid block with the signature the centre expects, run on the main queue (the
    // window closes there). The main window lives as long as the app: the observer is kept.
    let observer = unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(objc2_app_kit::NSWindowWillCloseNotification),
            Some(window),
            Some(&objc2_foundation::NSOperationQueue::mainQueue()),
            &block,
        )
    };
    std::mem::forget(observer);
}

/// Centred where the game window, at `game`, was, before it comes back (Settings › Center
/// Windows on the Main Window, on by default): the two share a middle, as the game window
/// opened on the main window's, wherever it was dragged since, another display too.
pub(in crate::mac) fn follow(mtm: MainThreadMarker, game: objc2_core_foundation::CGRect) {
    if settings::bool(settings::CENTER_ON_MAIN_WINDOW, true) {
        with(|l| crate::mac::host::center_on(mtm, &l.window.window, game));
    }
}

/// A game ended: the library comes back if it is there (`showLibraryWindow`), and looks again.
pub(in crate::mac) fn show() -> bool {
    let shown = with(|l| l.window.show()).is_some();
    if shown {
        scan();
    }
    shown
}

impl Library {
    fn selected(&self) -> Option<&Console> {
        self.selection.as_ref().and_then(|id| self.consoles.iter().find(|c| &c.id == id))
    }

    /// `Library.statusLine`: before the first search, a silent console is being checked.
    fn status_line(&self, c: &Console) -> String {
        if c.state == State::Unreachable && !self.scanned {
            crate::tr::tr("Checking…")
        } else {
            c.status_line()
        }
    }

    fn save(&self) {
        settings::set_data(CONSOLES, &consoles::encode(&self.consoles));
        settings::set_string(SELECTION, self.selection.as_deref().unwrap_or(""));
        settings::set_string(DEFAULT, self.default.as_deref().unwrap_or(""));
    }
}

/// `scan`: this network asked in the background; the answers folded in on the main thread.
fn scan() {
    let Some(asked) = with(|l| {
        // Nothing touches the network before the first-launch page is passed.
        if l.scanning || l.welcome {
            return None;
        }
        l.scanning = true;
        l.window.redraw();
        Some(l.consoles.clone())
    })
    .flatten() else {
        return;
    };
    std::thread::spawn(move || {
        let addresses: Vec<String> = asked.iter().map(|c| c.address.clone()).filter(|a| !a.is_empty()).collect();
        let (found, ok) = consoles::search(&addresses);
        let denied = consoles::local_network_denied();
        run_on_main(move || {
            with(|l| l.denied = denied);
            settle(found, ok, asked);
        });
    });
}

fn settle(found: Vec<consoles::Console>, ok: bool, asked: Vec<Console>) {
    let again = with(|l| {
        l.scanning = false;
        l.scanned = true;
        l.consoles = consoles::merge(&found, &l.consoles, if ok { &asked } else { &[] }, &[]);
        if l.selection.as_ref().is_none_or(|id| !l.consoles.iter().any(|c| &c.id == id)) {
            l.selection = l.consoles.first().map(|c| c.id.clone());
        }
        l.save();
        l.window.redraw();
        // The empty library asks again every 5 s for a minute, then every 30 s; every 30 s
        // while Local Network is off, to see it come back.
        l.consoles.is_empty().then(|| {
            l.empty_searches += 1;
            Duration::from_secs(if l.empty_searches < 12 && !l.denied { 5 } else { 30 })
        })
    })
    .flatten();
    if let Some(delay) = again {
        crate::mac::common::after(delay, scan);
    }
    play_default_once();
    test_connection();
}

/// `testConnection`: the selected console's round trip.
fn test_connection() {
    let Some((id, address)) = with(|l| {
        let c = l.selected()?;
        if !c.paired || c.state == State::Unreachable || l.rtt.contains_key(&c.id) || l.testing.is_some() {
            return None;
        }
        let asked = (c.id.clone(), c.address.clone());
        l.testing = Some(asked.0.clone());
        Some(asked)
    })
    .flatten() else {
        return;
    };
    std::thread::spawn(move || {
        let quickest = address.parse().ok().and_then(round_trip);
        let wired = wired(&address);
        run_on_main(move || {
            with(|l| {
                l.testing = None;
                if let Some(ms) = quickest {
                    l.rtt.insert(id, (ms, wired));
                }
                l.window.redraw();
            });
        });
    });
}

/// The console's round trip in milliseconds, the quickest of three: opening a connection to its
/// session port, which is all network. A resting one takes none and is timed by a search, which a
/// PS5 answers some 100 ms late whatever the network (measured 2026-12-25: 104 to 109 ms, beside
/// 4 to 8 for a connection and 5 for a ping; every console read as Fair).
fn round_trip(ip: std::net::IpAddr) -> Option<f32> {
    const LATE: f32 = 100.0;
    let timed = |reached: &dyn Fn() -> bool| {
        let start = Instant::now();
        reached().then(|| start.elapsed().as_secs_f32() * 1000.0)
    };
    let second = Duration::from_secs(1);
    let connect = || std::net::TcpStream::connect_timeout(&(ip, playstation::proto::session::PORT).into(), second).is_ok();
    let search = || playstation::proto::discovery::probe(ip, second).is_ok_and(|h| h.is_some());
    (0..3).filter_map(|_| timed(&connect)).min_by(f32::total_cmp).or_else(|| timed(&search).map(|ms| (ms - LATE).max(1.0)))
}

/// `macIsWired`: the way to the console is not the Wi-Fi. To it, not out: a VPN or a proxy (Surge)
/// takes the default route, and read as a cable.
// ponytail: asks `route` and `networksetup`; NWPathMonitor if this needs to follow changes.
fn wired(address: &str) -> bool {
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    let route = run("/sbin/route", &["-n", "get", address]);
    let Some(out) = route.lines().find_map(|l| l.trim().strip_prefix("interface: ")).map(str::to_owned) else { return false };
    let ports = run("/usr/sbin/networksetup", &["-listallhardwareports"]);
    let wifi = ports.split("\n\n").find(|p| p.contains("Hardware Port: Wi-Fi")).and_then(|p| p.lines().find_map(|l| l.strip_prefix("Device: ")));
    wifi.is_some_and(|w| w.trim() != out)
}

/// What the page asks for; run after the frame, outside it.
#[derive(Debug, Clone)]
enum Act {
    Select(String),
    Play(String),
    /// The console's menu, its arrow at this control (`ConsoleActions`).
    Menu(String, egui::Id),
    ToggleDefault(String),
    Remove(String),
    SearchAgain,
    /// The first-launch page's Search This Network.
    Welcome,
    /// Add PlayStation's sheet.
    Add,
    /// The sheet's address asked.
    Probe(String),
    /// Set Up's sheet for the console, and Edit's.
    SetUp(String),
    Edit(String),
    /// Sony's sign-in, over the library (Set Up's first step).
    SignIn,
    /// Set Up's code for the console at the address.
    Pair(String, String, String),
    Import,
    Export,
    /// What is behind this console's page.
    Backdrop(String, Backdrop),
    /// A picture or film of the person's for this console, to choose; and the one to keep.
    Picture(String),
    Keep(Box<Choice>),
    /// One of Edit's stream menus (fps, quality, bitrate, hdr), at a point of the window.
    Choose(&'static str, (f64, f64)),
}

/// Edit's stream menu: the pick goes into the open form.
fn choose(what: &str, at: (f64, f64)) {
    let Some((view, rows)) = with(|l| Some((l.window.window.contentView()?, edit::menu(what, &l.editing.as_ref()?.profile)))).flatten() else {
        return;
    };
    crate::mac::menubar::pop_up(&view, at, &rows, |pick| {
        with(|l| {
            if let Some(e) = &mut l.editing {
                e.pick(pick);
            }
            l.window.redraw();
        });
    });
}

/// The console's menu, drawn as the stream bar's pop-up menu (`view::menu`).
fn menu(id: String, anchor: egui::Id) {
    with(|l| {
        l.menu = Some((id, anchor));
        l.leaving = None;
        l.window.redraw();
    });
}

/// The console's name on its page, whose menu is the consoles themselves.
fn switcher() -> egui::Id {
    egui::Id::unique("switch console")
}

/// The button at the window's top right, whose menu is the backdrops.
fn backdrop_button() -> egui::Id {
    egui::Id::unique("backdrop")
}

/// A backdrop's row in its menu: this and `Backdrop::look`.
const LOOK: &str = "look:";
/// And one of the effects over the person's picture.
const EFFECT: &str = "effect:";
/// A console's row in the switcher's menu: this and its id.
const SWITCH_TO: &str = "to:";

/// The rows of the menu opened from `at`, in the bar's menu JSON: the console's profile, then the
/// list's; or, from the switcher, every console, this one ticked; or what can be behind this
/// console's page.
fn menu_sections(l: &Library, id: &str, at: egui::Id) -> serde_json::Value {
    use crate::tr::system;
    if at == switcher() {
        let row = |c: &Console| serde_json::json!({ "id": format!("{SWITCH_TO}{}", c.id), "title": c.name, "icon": c.state_symbol(), "checked": c.id == id });
        return serde_json::json!([
            { "items": l.consoles.iter().map(row).collect::<Vec<_>>() },
            { "items": [{ "id": "add", "title": crate::tr::tr("Add PlayStation…"), "icon": "plus" }] },
        ]);
    }
    if at == backdrop_button() {
        let b = Backdrop::load(id);
        let row = |look: &str, title: String, icon: &str| serde_json::json!({ "id": format!("{LOOK}{look}"), "title": title, "icon": icon, "checked": look == b.look });
        let mut looks = vec![row("", system("Same as Settings", "跟随设置"), "gearshape")];
        looks.extend(crate::mac::pages::options::looks().into_iter().map(|(look, title, icon)| row(look, title, icon)));
        let mut own = Vec::new();
        if b.path().is_some() {
            own.push(row("picture", b.title(), if b.movie { "play.rectangle" } else { "star" }));
        }
        own.push(serde_json::json!({ "id": "picture", "title": system("Choose", "选择"), "icon": "photo" }));
        // The effects are the picture's: the looks, and a film, move on their own.
        if b.look == "picture" && !b.movie {
            let effect = |(n, (id, title, icon)): (usize, (&str, String, &str))| serde_json::json!({ "id": format!("{EFFECT}{id}"), "title": title, "icon": icon, "checked": n == b.effect() });
            let effects: Vec<_> = crate::mac::pages::options::effects().into_iter().enumerate().map(effect).collect();
            own.push(serde_json::json!({ "id": "effects", "title": system("Effect", "效果"), "icon": "wand.and.stars", "submenu": [{ "items": effects }] }));
        }
        return serde_json::json!([{ "items": looks }, { "items": own }]);
    }
    let default = l.default.as_deref() == Some(id);
    let paired = l.consoles.iter().any(|c| c.id == id && c.paired);
    let row = |id: &str, en: &str, zh: &str, icon: &str| serde_json::json!({ "id": id, "title": system(en, zh), "icon": icon });
    serde_json::json!([
        { "items": [
            row("edit", "Edit Profile", "编辑配置", "pencil"),
            row("remove", "Delete Profile", "删除配置", "trash"),
            if paired { row("setup", "Re-authenticate", "重新认证", "key") } else { row("setup", "Authenticate", "认证", "key") },
            row("default", "Set as Default", "设为默认", if default { "star.fill" } else { "star" }),
        ] },
        { "items": [
            row("add", "Add Profile", "添加配置", "plus"),
            row("export", "Export Profiles", "导出配置", "square.and.arrow.up"),
            row("import", "Import Profiles", "导入配置", "square.and.arrow.down"),
        ] },
    ])
}

/// A row of the console's menu chosen; `act` closes the menu.
fn menu_chosen(id: String, pick: &str) {
    if let Some(to) = pick.strip_prefix(SWITCH_TO) {
        return act(Act::Select(to.to_owned()));
    }
    if let Some(look) = pick.strip_prefix(LOOK) {
        let b = Backdrop { look: look.to_owned(), ..Backdrop::load(&id) };
        return act(Act::Backdrop(id, b));
    }
    if let Some(effect) = pick.strip_prefix(EFFECT) {
        let b = Backdrop { effect: effect.to_owned(), ..Backdrop::load(&id) };
        return act(Act::Backdrop(id, b));
    }
    act(match pick {
        "setup" => Act::SetUp(id),
        "default" => Act::ToggleDefault(id),
        "edit" => Act::Edit(id),
        "remove" => Act::Remove(id),
        "import" => Act::Import,
        "picture" => Act::Picture(id),
        "export" => Act::Export,
        _ => Act::Add,
    });
}

fn act(a: Act) {
    run_on_main(move || {
        // The console's menu closes in the same step, with no frame between: the bare page
        // showed for one between the menu and a sheet.
        with(|l| {
            if l.menu.is_some() {
                l.close_menu();
                l.window.redraw();
            }
        });
        run(a);
    });
}

fn run(a: Act) {
    match a {
        Act::Menu(id, at) => menu(id, at),
        Act::Choose(what, at) => choose(what, at),
        Act::Select(id) => {
            with(|l| {
                l.selection = Some(id);
                l.save();
                l.window.redraw();
            });
            test_connection();
        }
        Act::Play(id) => play(&id),
        Act::ToggleDefault(id) => {
            with(|l| {
                l.default = if l.default.as_ref() == Some(&id) { None } else { Some(id) };
                l.save();
                l.window.redraw();
            });
        }
        Act::Remove(id) => {
            with(|l| {
                l.consoles.retain(|c| c.id != id);
                if l.default.as_ref() == Some(&id) {
                    l.default = None;
                }
                if l.selection.as_ref() == Some(&id) {
                    l.selection = l.consoles.first().map(|c| c.id.clone());
                }
                l.save();
                l.window.redraw();
            });
        }
        Act::SearchAgain => scan(),
        Act::Welcome => {
            finish_welcome();
            scan();
        }
        Act::Add => {
            with(|l| {
                if !l.sheet_open() {
                    l.adding = Some(add::Add::default());
                }
                l.window.redraw();
            });
        }
        Act::SetUp(id) => {
            with(|l| {
                if !l.sheet_open() {
                    l.setting_up = Some(setup::Setup::new(id));
                }
                l.window.redraw();
            });
        }
        Act::Edit(id) => {
            with(|l| {
                if !l.sheet_open()
                    && let Some(c) = l.consoles.iter().find(|c| c.id == id)
                {
                    l.editing = Some(edit::Edit::new(c));
                }
                l.window.redraw();
            });
        }
        Act::SignIn => {
            let Some(mtm) = MainThreadMarker::new() else { return };
            if let Some(window) = with(|l| l.window.window.clone()) {
                crate::mac::psn::sign_in(mtm, &window, redraw);
            }
        }
        Act::Pair(id, address, code) => {
            std::thread::spawn(move || {
                let paired = setup::pair(&address, &code);
                run_on_main(move || {
                    with(|l| {
                        let Some(s) = &mut l.setting_up else { return };
                        s.pairing = false;
                        match paired {
                            Ok(()) => {
                                s.fade.close();
                                if let Some(c) = l.consoles.iter_mut().find(|c| c.id == id) {
                                    c.paired = true;
                                }
                                l.save();
                            }
                            Err(words) => s.error = Some(words),
                        }
                        l.window.redraw();
                    });
                    test_connection();
                });
            });
        }
        Act::Export => {
            let Some(mtm) = MainThreadMarker::new() else { return };
            if let Some(list) = with(|l| l.consoles.clone()) {
                transfer::export(mtm, &list);
            }
        }
        Act::Backdrop(id, b) => {
            b.save(&id);
            redraw();
        }
        Act::Picture(id) => {
            let Some(mtm) = MainThreadMarker::new() else { return };
            // Whatever the system reads: JPEG, PNG, HEIC, AVIF, WebP, JPEG XL, camera RAW, …; and films.
            let Some(path) = transfer::open(mtm, &["public.image", "public.movie"]) else { return };
            let Some(crop) = crop::Crop::new(id, path.into()) else {
                return transfer::tell(mtm, &crate::tr::system("That file couldn't be opened. Videos can be MP4, MOV or M4V.", "无法打开这个文件。视频支持 MP4、MOV 和 M4V。"));
            };
            with(|l| {
                if !l.sheet_open() {
                    l.cropping = Some(crop);
                }
                l.window.redraw();
            });
        }
        Act::Keep(choice) => {
            if backdrop::keep(*choice) {
                redraw();
            } else if let Some(mtm) = MainThreadMarker::new() {
                transfer::tell(mtm, &crate::tr::system("That file couldn't be saved.", "无法保存这个文件。"));
            }
        }
        Act::Import => {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let Some(text) = transfer::choose(mtm) else { return };
            let list = with(|l| l.consoles.clone()).unwrap_or_default();
            std::thread::spawn(move || {
                let (line, found) = transfer::import(&text, &list);
                run_on_main(move || {
                    with(|l| {
                        l.consoles = consoles::merge(&found, &l.consoles, &[], &[]);
                        l.save();
                        l.window.redraw();
                    });
                    if let Some(mtm) = MainThreadMarker::new() {
                        transfer::tell(mtm, &line);
                    }
                    scan();
                });
            });
        }
        Act::Probe(address) => {
            std::thread::spawn(move || {
                let found = consoles::probe(&address);
                // No address can answer while the system keeps this app off the network.
                let denied = found.is_none() && consoles::local_network_denied();
                run_on_main(move || {
                    with(|l| {
                        l.denied |= denied;
                        add::answered(l, &address, found, denied);
                        l.window.redraw();
                    });
                    test_connection();
                });
            });
        }
    }
}

/// A game on the console at `address` ended: its summary for the console's page, when it ran
/// long enough to say something, and its verdict either way.
pub(in crate::mac) fn remember(address: &str, game: Summary) {
    with(|l| {
        let Some(id) = l.consoles.iter().find(|c| c.address == address).map(|c| c.id.clone()) else { return };
        if game.worth_showing() || game.net_check.is_some() {
            l.last_games.insert(id, game);
        }
        l.window.redraw();
    });
}

/// `LocalNetworkAccess.openSettings`: the Local Network list in System Settings.
fn open_local_network_settings() {
    crate::mac::common::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork");
}

/// Draws the library again: the account changed outside a frame (Set Up's sign-in), or the
/// background (Settings).
pub(in crate::mac) fn redraw() {
    with(|l| l.window.redraw());
}

/// `Library.savedSecrets`: every saved console's name, id and address, for the report to cut.
pub(in crate::mac) fn secrets() -> Vec<String> {
    let consoles = with(|l| l.consoles.clone()).unwrap_or_else(|| consoles::decode(settings::data(CONSOLES).as_deref()));
    consoles.into_iter().flat_map(|c| [c.name, c.id, c.address]).collect()
}

/// The saved console at `address`: its model and system software, for the report.
pub(in crate::mac) fn known(address: &str) -> Option<(&'static str, String)> {
    let consoles = with(|l| l.consoles.clone()).unwrap_or_else(|| consoles::decode(settings::data(CONSOLES).as_deref()));
    consoles.into_iter().find(|c| c.address == address).map(|c| (c.model(), c.firmware))
}

/// The consoles set up on this Mac, for Settings' account page: id, name and status line.
pub(in crate::mac) fn paired() -> Vec<(String, String, String)> {
    let consoles = |l: &Library| l.consoles.iter().filter(|c| c.paired).map(|c| (c.id.clone(), c.name.clone(), l.status_line(c))).collect();
    with(|l| consoles(l)).unwrap_or_else(|| {
        let saved = consoles::decode(settings::data(CONSOLES).as_deref());
        saved.into_iter().filter(|c| c.paired).map(|c| (c.id.clone(), c.name.clone(), c.status_line())).collect()
    })
}

/// Each console's id and name, for Settings' list of their backdrops.
pub(in crate::mac) fn names() -> Vec<(String, String)> {
    let consoles = with(|l| l.consoles.clone()).unwrap_or_else(|| consoles::decode(settings::data(CONSOLES).as_deref()));
    consoles.into_iter().map(|c| (c.id, c.name)).collect()
}

/// Play from elsewhere (Settings): as the library's Play.
pub(in crate::mac) fn play_from_settings(id: &str) {
    play(id);
}

/// `quickPlay`, the pad's PS button with no game open: the selected console if it can play,
/// else the only one that can. Waking it from rest mode is the session's.
pub(in crate::mac) fn quick_play() {
    let can_play = |c: &Console| c.paired && c.state != State::Unreachable;
    let target = with(|l| {
        if let Some(c) = l.selected().filter(|c| can_play(c)) {
            return Some(c.id.clone());
        }
        let candidates: Vec<_> = l.consoles.iter().filter(|c| can_play(c)).collect();
        (candidates.len() == 1).then(|| candidates[0].id.clone())
    })
    .flatten();
    if let Some(id) = target {
        play(&id);
    }
}

/// `requestPlay`: a set-up console opens in a game window, the library out of the way.
fn play(id: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if crate::mac::playing() {
        return;
    }
    let Some(console) = with(|l| {
        l.selection = Some(id.to_owned());
        l.consoles.iter().find(|c| c.id == id).cloned()
    })
    .flatten() else {
        return;
    };
    // A console without its pairing goes to setup instead (`requestPlay`).
    let Some(regist) = consoles::regist(&console) else {
        act(Act::SetUp(console.id));
        return;
    };
    let Ok(host) = console.address.parse() else { return };
    let target = crate::mac::Target {
        source: crate::mac::Source::Console { host, regist },
        name: console.name.clone(),
        profile: Profile::load(&console.id),
    };
    if let Err(e) = crate::mac::play(mtm, target) {
        eprintln!("play: {e}");
        return;
    }
    settings::set_string(LAST_PLAYED, id);
    // The library steps aside as the game window comes up.
    with(|l| {
        if settings::bool(HIDE_LIBRARY, true) {
            l.window.window.orderOut(None);
        }
        l.save();
    });
}
