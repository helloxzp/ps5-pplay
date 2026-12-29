//! The app on the Mac: one stream window over an engine session, and the stream screen drawn
//! into it ([`screen`]).
//!
//! Threads: AppKit, the session's controls and all state here on the main thread; a driver
//! thread forwards the session's events here (`run_on_main`), and the overlay's buttons report
//! from the thread that draws.
//!
//! Laid out by layer: [`pages`] (each window), [`components`] (what pages are drawn from),
//! [`data`] (what the app keeps), [`common`] (the window host, the Dock, the menu bar) and
//! [`controller`] (game controllers). The short names below (`settings`, `host`, `library`, …)
//! are what the code says.

mod common;
mod components;
mod controller;
mod data;
mod pages;

use common::{dock, host, menubar, symbols, view};
use components::{gloss, ui};
use data::{psn, report, settings};
use pages::{about, calibration, library, setting, stream};

use std::cell::RefCell;
use std::net::IpAddr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use playstation::{Codec, RegistFile, Session, SessionConfig, SessionEvent};
use media::apple::VtMetalSink;
use media::apple::window::run_on_main;

use crate::tr;
use controller::{feedback, pad};
use screen::App;
use stream::source::{self, Connect, Stream};
use stream::{cover, screen, window};
use window::{Event, StreamWindow};

/// What the window plays.
pub enum Source {
    /// A console: its address and pairing.
    Console { host: IpAddr, regist: RegistFile },
    /// An H.265 Annex-B clip, looped at 60 fps: the window and its overlay without a console.
    Clip(std::path::PathBuf),
}

/// What to play, and the name the bar shows.
pub struct Target {
    pub source: Source,
    pub name: String,
    /// The console's own stream settings (Edit), over Settings › Picture.
    pub profile: Profile,
}

pub use data::profile::Profile;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with_borrow_mut(|app| {
        if let Some(app) = app {
            f(app);
        }
    });
}

/// Runs the app: straight into `target`'s game, the window closing with it, or else the
/// library. Main thread.
pub fn run(target: Option<Target>) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("the app must start on the main thread")?;
    report::keep_panics();
    // `RP_REPORT=1`: Copy Report's text on stdout, to check it, and nothing else.
    if std::env::var_os("RP_REPORT").is_some() {
        println!("{}", report::current(library::secrets()));
        return Ok(());
    }
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    view::apply_appearance(mtm);
    // 16:9.5 gave way to 16:9 (2026-12-13): a picture kept as it was chosen.
    if settings::string(settings::PICTURE_FIT, "fit") == "16:9.5" {
        settings::set_string(settings::PICTURE_FIT, "16:9");
    }
    crate::overlay::link::set_actions(Some(Box::new(|id, _frame| {
        run_on_main(move || with_app(|app| app.action(&id)));
    })));
    screen::apply_output();
    watch_activity();
    watch_lock();
    dock::install(mtm);
    pad::watch();
    menubar::install(mtm, menubar::Hooks {
        pick: |id| match id {
            "settings" => setting::open(MainThreadMarker::new().expect("menus run on the main thread")),
            "about" => about::open(MainThreadMarker::new().expect("menus run on the main thread")),
            // Quit with no game open: nothing to say goodbye to.
            "end" if !playing() => std::process::exit(0),
            _ => with_app(|app| app.action(id)),
        },
        game: || {
            let mut sections = serde_json::Value::Null;
            with_app(|app| sections = app.game_menu());
            sections
        },
    });
    match target {
        Some(target) => play(mtm, target)?,
        None => library::open(mtm),
    }
    // `RP_SETTINGS=<page>`: Settings opens with the app on that page, for screenshots.
    if let Ok(page) = std::env::var("RP_SETTINGS") {
        settings::set_string(settings::SETTINGS_PAGE, &page);
        setting::open(mtm);
    }
    #[allow(deprecated)] // no non-deprecated call forces activation
    app.activateIgnoringOtherApps(true);
    app.run();
    Ok(())
}

/// The game window is gone (the person ended it, or it failed and was closed): the library
/// comes back, or without one the app ends. Not inside `with_app`.
pub(crate) fn stream_closed() {
    let Some(app) = APP.take() else { return };
    if let Some(mtm) = MainThreadMarker::new() {
        library::follow(mtm, app.window.window.frame());
    }
    // Its close reports `Closed` to an app that is no longer there.
    app.window.window.close();
    drop(app);
    if !library::show() {
        std::process::exit(0);
    }
}

/// A game is open already: one at a time.
pub(crate) fn playing() -> bool {
    APP.with_borrow(Option::is_some)
}

/// Opens the stream window and starts the session into it. Main thread.
pub(crate) fn play(mtm: MainThreadMarker, target: Target) -> Result<(), String> {
    let window = StreamWindow::open(mtm, &target.name, 1280.0, 720.0, on_window);
    let (stream, connect): (Arc<dyn Stream>, Option<Connect>);
    let mut ps5 = true;
    // The console's own settings (Edit) over Settings › Picture, as a stream asks.
    let own = &target.profile;
    let asked_hdr = matches!(target.source, Source::Console { .. })
        && own.hdr.unwrap_or_else(|| settings::bool(settings::HDR, true))
        && window.screen().1;
    match target.source {
        Source::Console { host, regist } => {
            // The picture and bitrate the person chose, as StreamView asks for them.
            let quality = own.quality.clone().unwrap_or_else(|| settings::string(settings::QUALITY, "auto"));
            let picture = screen::picture(&quality);
            let bitrate = own.bitrate_kbps(settings::bool(settings::BITRATE_MANUAL, false), settings::int(settings::BITRATE_MBPS, 15));
            // The pairing's target says which console it is (`Ps4_…`, `Ps5_…`).
            ps5 = !regist.target.as_deref().is_some_and(|t| t.to_ascii_lowercase().starts_with("ps4"));
            // For a wake through PSN, should the console not answer on this network.
            psn::aim(regist.mac.clone(), regist.nickname.clone());
            let cfg = SessionConfig {
                host,
                regist_key: regist.regist_key,
                rp_key: regist.rp_key,
                height: picture.height,
                // Settings › Frame rate: 60 or 30.
                fps: if own.fps.unwrap_or_else(|| settings::int(settings::FRAME_RATE, 60)) == 30 { 30 } else { 60 },
                // `askedHDR`: the HDR setting, on a screen that shows it.
                // ponytail: StreamView also needs a PS5 from the library; there is none yet.
                hdr: asked_hdr,
                // Streaming Codec: AVC asks for H.264; HDR wins over it.
                codec_pref: if settings::bool(settings::H264, false) && !asked_hdr { Codec::H264 } else { Codec::H265 },
                bitrate_kbps: bitrate,
                high_quality: picture.high_quality,
                microphone: false,
            };
            // A new report for Settings › Help (`DiagnosticsLog.begin`).
            let (model, firmware) = library::known(&host.to_string()).unwrap_or((if ps5 { "PS5" } else { "PS4" }, String::new()));
            let on_off = |b: bool| if b { "on" } else { "off" };
            let asked = format!(
                "{}p, {} fps, HDR {}, more bitrate {}, bitrate {}, microphone off",
                cfg.height,
                cfg.fps,
                on_off(cfg.hdr),
                on_off(cfg.high_quality),
                cfg.bitrate_kbps.map_or_else(|| "automatic".into(), |k| format!("manual {} Mbps", k / 1000))
            );
            report::begin(model, &firmware, asked, vec![target.name.clone(), host.to_string()]);
            // A new game: its summary starts here and runs through restarts (Picture changes).
            *GAME.lock().unwrap_or_else(|e| e.into_inner()) = (host.to_string(), library::Summary::default());
            let start: Connect = Box::new(move |window| start_session(window, cfg.clone()));
            stream = start(&window)?;
            connect = Some(start);
        }
        Source::Clip(path) => {
            let data = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            // SAFETY: the window's own live CAMetalLayer; the sink retains it.
            let sink = unsafe { VtMetalSink::with_layer(window.layer_ptr()) }.map_err(|e| format!("video sink: {e}"))?;
            let (stop, inbox) = mpsc::channel();
            std::thread::Builder::new()
                .name("app-clip".into())
                .spawn(move || play_clip(sink, &data, inbox))
                .map_err(|e| format!("spawn: {e}"))?;
            stream = Arc::new(source::Clip(Mutex::new(stop)));
            connect = None;
        }
    }
    // The connecting screen until the first picture is in.
    let cover = connect
        .as_ref()
        .and_then(|_| cover::CoverView::new(mtm, cover::Cover::Connecting { name: target.name.clone(), step: tr::tr("Connecting…"), waking: false }));
    window.cover(cover.as_ref().map(|c| c.view()));

    APP.set(Some(App {
        window,
        stream: Some(stream),
        name: target.name,
        format: None,
        playing_since: None,
        stats: Default::default(),
        net_check: None,
        fps_history: Vec::new(),
        chrome_visible: false,
        outputs: Vec::new(),
        hide_task: 0,
        quick_open: false,
        details_open: false,
        full_screen_moving: false,
        turning_off: false,
        turn_off_error: None,
        asked_hdr,
        switching_to: None,
        toast: None,
        toasts: 0,
        held_notice: None,
        told_framegen: false,
        was_quick: false,
        in_front: true,
        locked: false,
        awake: None,
        cover,
        connect,
        ps5,
        stopping: false,
    }));
    with_app(|app| {
        app.apply_sound();
        app.keep_awake();
        app.publish();
    });
    Ok(())
}

/// `AppActivity`: the app coming to the front or going behind another. Sound follows Mute When
/// in the Background, and the game's trigger effects are set again on return in case the pad
/// dropped them. The observers stay for the app's life.
fn watch_activity() {
    use objc2_app_kit::{NSApplicationDidBecomeActiveNotification, NSApplicationDidResignActiveNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: AppKit's notification names.
    let names = unsafe { [(NSApplicationDidBecomeActiveNotification, true), (NSApplicationDidResignActiveNotification, false)] };
    for (name, front) in names {
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
            with_app(|app| {
                app.in_front = front;
                app.apply_sound();
            });
            if front {
                feedback::reapply();
            } else {
                // Another app is in front: it gets its pointer, and no key stays held down.
                controller::keys::hold(false);
            }
        });
        // SAFETY: no object or queue: the block runs on the posting thread, AppKit's main one.
        let observer = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) };
        std::mem::forget(observer);
    }
    // The display's brightness (and so its HDR headroom) or arrangement changed: the game's
    // layer takes its keys again.
    let block = block2::RcBlock::new(|_: std::ptr::NonNull<NSNotification>| with_app(|app| app.window.picture_changed()));
    // SAFETY: AppKit's notification name; the block runs on the main thread, as above.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(objc2_app_kit::NSApplicationDidChangeScreenParametersNotification), None, None, &block)
    };
    std::mem::forget(observer);
}

/// Tells the game when the Mac is locked and unlocked. The observers stay for the app's life.
fn watch_lock() {
    use objc2_core_foundation::{CFDictionary, CFNotificationCenter, CFNotificationName, CFNotificationSuspensionBehavior, CFString};
    use std::ffi::c_void;
    unsafe extern "C-unwind" fn locked(_: *mut CFNotificationCenter, _: *mut c_void, _: *const CFNotificationName, _: *const c_void, _: *const CFDictionary) {
        with_app(|app| app.set_locked(true));
    }
    unsafe extern "C-unwind" fn unlocked(_: *mut CFNotificationCenter, _: *mut c_void, _: *const CFNotificationName, _: *const c_void, _: *const CFDictionary) {
        with_app(|app| app.set_locked(false));
    }
    let Some(center) = CFNotificationCenter::distributed_center() else { return };
    // At once: by default AppKit holds these back while another app is in front, as the lock
    // screen is.
    let now = CFNotificationSuspensionBehavior::DeliverImmediately;
    // SAFETY: the callbacks touch none of their arguments and run on this, the main thread.
    unsafe {
        center.add_observer(std::ptr::null(), Some(locked), Some(&CFString::from_static_str("com.apple.screenIsLocked")), std::ptr::null(), now);
        center.add_observer(std::ptr::null(), Some(unlocked), Some(&CFString::from_static_str("com.apple.screenIsUnlocked")), std::ptr::null(), now);
    }
}

/// A session for `cfg` playing into `window`, its events driven to the main thread.
pub(crate) fn start_session(window: &StreamWindow, cfg: SessionConfig) -> Result<Arc<dyn Stream>, String> {
    // SAFETY: the window's own live CAMetalLayer; the sink retains it.
    let sink = unsafe { VtMetalSink::with_layer(window.layer_ptr()) }.map_err(|e| format!("video sink: {e}"))?;
    let (tx, events) = mpsc::channel();
    // `RP_VERBOSE=1`: the session's control-plane lines on stderr, as in the SwiftUI app.
    let tuning = playstation::Tuning {
        verbose: std::env::var_os("RP_VERBOSE").is_some(),
        // Diagnostic: `RP_RECORD=<file.rprec>` records the stream's media for bench.
        record: std::env::var_os("RP_RECORD").map(Into::into),
        // Each second's frames for the stutter log, and with `RP_STATS_LOG=1` on stderr too.
        report: {
            let print = std::env::var_os("RP_STATS_LOG").is_some();
            (print || data::stutter::on()).then(|| drop_report(cfg.fps, print))
        },
        // Diagnostic: `RP_DROP_FRAME_EVERY=<n>` drops every nth frame, to see loss concealment.
        drop_frame_every: std::env::var("RP_DROP_FRAME_EVERY").ok().and_then(|n| n.parse().ok()),
        ..Default::default()
    };
    let started: Arc<dyn Stream> = Arc::new(Session::start_with(cfg, Arc::new(Events(Mutex::new(tx))), Box::new(sink), tuning));
    pad::set_session(Some(Arc::clone(&started)));
    feedback::apply_session(started.as_ref());
    std::thread::Builder::new()
        .name("app-session".into())
        .spawn(move || drive(events))
        .map_err(|e| format!("spawn: {e}"))?;
    Ok(started)
}

/// The game being played: its console's address and its summary so far.
static GAME: Mutex<(String, library::Summary)> = Mutex::new((String::new(), library::Summary::EMPTY));

/// The driver thread: the session's events to the main thread, until it ends.
fn drive(events: Receiver<SessionEvent>) {
    while let Ok(event) = events.recv() {
        keep_for_report(&event);
        {
            let mut game = GAME.lock().unwrap_or_else(|e| e.into_inner());
            match &event {
                SessionEvent::Stats(s) => game.1.add(s),
                SessionEvent::Reconnecting => game.1.reconnected(),
                SessionEvent::NetCheck(c) => game.1.measured(c.clone()),
                SessionEvent::Ended { .. } => {
                    let (host, summary) = game.clone();
                    run_on_main(move || library::remember(&host, summary));
                }
                _ => {}
            }
        }
        match event {
            SessionEvent::Ended { error } => {
                if let Some(e) = &error {
                    eprintln!("session ended: {e}");
                }
                pad::set_session(None);
                // Ended by the person: the PSN wake too. A console that didn't answer in time is
                // left to finish waking through PSN, for the next try.
                if error.is_none() {
                    psn::stop_waking();
                }
                run_on_main(|| {
                    feedback::reset();
                    with_app(|app| app.on_ended(error));
                });
                return;
            }
            SessionEvent::Waking => {
                psn::wake();
                run_on_main(|| with_app(|app| app.on_connecting(true)))
            }
            SessionEvent::Connecting => {
                psn::stop_waking();
                run_on_main(|| with_app(|app| app.on_connecting(false)))
            }
            SessionEvent::Reconnecting => run_on_main(|| with_app(|app| app.on_reconnecting())),
            SessionEvent::Streaming { width, height, codec, hdr } => {
                // `StreamFormat.summary`.
                let format = format!(
                    "{width} × {height} · {}{}",
                    if codec == Codec::H264 { "H.264" } else { "H.265" },
                    if hdr { " · HDR" } else { "" }
                );
                run_on_main(move || with_app(|app| app.on_streaming(format)));
            }
            SessionEvent::Stats(stats) => run_on_main(move || with_app(|app| app.on_stats(stats))),
            SessionEvent::NetCheck(check) => run_on_main(move || with_app(|app| app.on_net_check(check))),
            _ => {}
        }
    }
}

/// `keepForReport`: the event, as a line of Settings › Help's report.
fn keep_for_report(event: &SessionEvent) {
    let line = match event {
        SessionEvent::Waking => "waking the console".to_owned(),
        SessionEvent::Connecting => "connecting".to_owned(),
        SessionEvent::Reconnecting => "reconnecting".to_owned(),
        SessionEvent::PasscodeNeeded { wrong } => format!("passcode needed wrong={wrong}"),
        SessionEvent::Streaming { width, height, codec, hdr } => {
            let summary = format!(
                "{width} × {height} · {}{}",
                if *codec == Codec::H264 { "H.264" } else { "H.265" },
                if *hdr { " · HDR" } else { "" }
            );
            report::picture(&summary);
            format!("streaming {summary}")
        }
        SessionEvent::Stats(s) => format!(
            "stats fps_presented={} fps_net={} fps_generated={} dropped={} lost_net={} late={} dropped_display={} glass_ms={} \
             decode_ms={} assembly_ms={} rtt_ms={} mbps={} loss_pct={} framegen_behind={}",
            s.fps_presented,
            s.fps_net,
            s.fps_generated,
            s.frames_dropped,
            s.frames_lost_network,
            s.frames_late,
            s.frames_dropped_display,
            s.glass_ms,
            s.decode_ms,
            s.assembly_ms,
            s.rtt_ms,
            s.mbps,
            s.loss_pct,
            s.framegen_behind
        ),
        SessionEvent::NetCheck(c) => {
            let rtt = c.rtt_ms.map_or_else(|| "none".into(), |r| r.to_string());
            let measured = format!("rtt_ms={rtt} mtu={} loss_pct={} jitter_ms={}", c.mtu, c.loss_pct, c.jitter_ms);
            report::net_check(format!("{} ({measured})", c.advice));
            format!("net check: {} {measured}", c.advice)
        }
        SessionEvent::Ended { error } => {
            let how = error.as_ref().map_or_else(|| "stopped".to_owned(), ToString::to_string);
            report::end(how.clone());
            format!("ended: {how}")
        }
        SessionEvent::Rumble(_) | SessionEvent::Triggers(_) => return,
    };
    // Diagnostic: `RP_STATS_LOG=1` also prints each line (stats every second), for measuring.
    if std::env::var_os("RP_STATS_LOG").is_some() {
        eprintln!("{line}");
    }
    data::stutter::event(&line);
    report::note(line);
}

/// `RP_STATS_LOG`'s second line each second: the frames in and out of the sink and, of those
/// not shown, why (as `rp play` prints them), with the slowest frame to the glass. Also the
/// stutter log's line, for a second that lost, gave up or didn't show frames of `fps`.
fn drop_report(fps: u32, print: bool) -> playstation::ReportHook {
    let mut prev = playstation::Report::default();
    let mut draws = crate::overlay::DRAWS.load(std::sync::atomic::Ordering::Relaxed);
    Box::new(move |r: &playstation::Report| {
        let s = r.sink.since(&prev.sink);
        let all = crate::overlay::DRAWS.load(std::sync::atomic::Ordering::Relaxed);
        let (pool, gated) = (r.dropped_pool - prev.dropped_pool, r.dropped_gated - prev.dropped_gated);
        let line = format!(
            "drops overlay_draws={} net_fps={:.1} lost={} fec={} reordered={} corrupt={} concealed={} decoded={} presented={} pool={} gated={} idr_wait={} decoder={} superseded={} replaced_held={} {} on_glass={} glass_zero={} \
             claim_shown_p90_ms={:.1} claim_shown_max_ms={:.1} decode_present_ms={:.2} decode_glass_ms={:.2} \
             submit_ms={:.3} arrival_present_ms={:.2}",
            all - std::mem::replace(&mut draws, all),
            r.net.frames as f64 / r.interval.as_secs_f64().max(1e-6),
            r.net.lost,
            r.net.fec,
            r.net.reordered,
            r.net.corrupt,
            r.net.concealed,
            s.frames_decoded,
            s.frames_presented,
            pool,
            gated,
            s.dropped_waiting_idr,
            s.dropped_by_decoder,
            s.dropped_superseded,
            s.replaced_held,
            s.skips.log_fields(),
            // What `presented` has over these two got no "shown" callback (or not yet).
            s.frames_on_glass,
            s.frames_glass_unreported,
            r.sink.claim_shown_p90_us as f64 / 1000.0,
            r.sink.max_claim_to_shown_us as f64 / 1000.0,
            // Where the display time goes: to the hand-over to the compositor, then to the glass.
            s.avg_present_us() as f64 / 1000.0,
            s.avg_glass_us() as f64 / 1000.0,
            // The decode chain: how long handing a frame to the decoder kept the decode
            // thread, and the first packet's arrival to the hand-over to the compositor.
            s.avg_submit_us() as f64 / 1000.0,
            s.avg_total_us() as f64 / 1000.0,
        );
        if print {
            eprintln!("{line}");
        }
        let n = &r.net;
        let given_up = n.lost + n.corrupt + n.concealed + pool + gated > 0;
        // A second short of the stream's rate (3 frames of slack for a second's edge), but not
        // for frames nobody could see (the Mac locked).
        data::stutter::second(&line, given_up || s.frames_presented + s.skipped_hidden + 3 < u64::from(fps));
        let rate = s.display_rate;
        if print && rate.windows > prev.sink.display_rate.windows {
            eprintln!(
                "display fps={} min={} max={} windows={} glass_p50_us={} glass_p95_us={}",
                rate.current, rate.min, rate.max, rate.windows, s.glass_p50_us, s.glass_p95_us,
            );
        }
        prev = *r;
    })
}

/// Loops `data` into the sink at 60 fps until told to stop.
fn play_clip(mut sink: VtMetalSink, data: &[u8], stop: Receiver<()>) {
    use media::VideoSink;
    let aus: Vec<&[u8]> = media::annexb::access_units(true, data).collect();
    let Some(first) = aus.first() else { return };
    if let Err(e) = sink.configure(media::Codec::H265, first) {
        eprintln!("clip: {e}");
        return;
    }
    run_on_main(|| with_app(|app| app.on_streaming("Clip".into())));
    let interval = Duration::from_micros(16_667);
    let mut due = std::time::Instant::now();
    loop {
        for (i, au) in aus.iter().enumerate() {
            if stop.try_recv().is_ok() {
                run_on_main(stream_closed);
                return;
            }
            if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(wait);
            }
            due += interval;
            let _ = sink.submit(au, i as u16, None, std::time::Instant::now());
        }
    }
}

/// Passes the session's events on; the pad's feedback goes straight to the main thread.
struct Events(Mutex<Sender<SessionEvent>>);

impl playstation::EventSink for Events {
    fn on_event(&self, ev: SessionEvent) {
        match ev {
            SessionEvent::Rumble(r) => run_on_main(move || feedback::rumble(r)),
            SessionEvent::Triggers(t) => run_on_main(move || feedback::triggers(t)),
            ev => {
                let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).send(ev);
            }
        }
    }
}

fn on_window(event: Event) {
    with_app(|app| match event {
        // A click on the game shows or hides the bar, unless keys and the mouse play.
        // Over the quick menu it only closes the menu.
        Event::Click if app.quick_open => app.toggle_quick_menu(),
        Event::Click => {
            if settings::bool(settings::KEYBOARD_MOUSE, false) {
                // A click on the game takes the pointer for it (Option-Command gives it back).
                controller::keys::hold(app.playing_since.is_some());
            } else {
                app.toggle_chrome();
            }
        }
        Event::RightClick => app.toggle_quick_menu(),
        Event::Moved => app.pointer_moved(),
        Event::FullScreenMoving(moving) => {
            app.full_screen_moving = moving;
            if !moving {
                // To tell a stutter in a window, composited, from one in full screen.
                data::stutter::event(if app.window.is_full_screen() { "window: full screen" } else { "window: windowed" });
            }
            app.publish();
        }
        Event::Closed => app.stop(),
    });
}
