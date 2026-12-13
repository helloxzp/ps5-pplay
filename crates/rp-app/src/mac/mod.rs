//! The app on the Mac: one stream window over an rp-core session, and what its overlay shows.
//!
//! Threads: AppKit and all state here on the main thread; the session's driver thread forwards
//! its events here (`run_on_main`), and the overlay's buttons report from the thread that draws.

mod pad;
mod symbols;
pub mod window;

use std::cell::RefCell;
use std::net::IpAddr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use rp_core::{RegistFile, Session, SessionConfig, SessionEvent};
use rp_media::apple::VtMetalSink;
use rp_media::apple::window::run_on_main;
use serde_json::json;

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
}

/// What the main thread asks of the session's driver.
enum Command {
    Muted(bool),
    Stop,
}

/// The app's state, on the main thread.
struct App {
    window: StreamWindow,
    commands: Sender<Command>,
    name: String,
    /// The stream's size and codec, once it runs.
    streaming: Option<String>,
    bar_shown: bool,
    muted: bool,
    /// On the way into or out of full screen: AppKit scales a snapshot of the window then, so
    /// the overlay draws nothing.
    moving: bool,
    /// The quick menu is open.
    quick: bool,
    /// Performance Monitor's one line at the top right.
    monitor: bool,
    /// The session's last figures, a second apart.
    stats: Option<rp_core::SessionStats>,
}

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

/// Opens the stream window, starts the session into it and runs AppKit until the session ends.
/// Main thread.
pub fn run(target: Target) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("the app must start on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app.setMainMenu(Some(&menu(mtm)));

    let window = StreamWindow::open(mtm, &target.name, 1280.0, 720.0, on_window);
    // SAFETY: the window's own live CAMetalLayer; the sink retains it.
    let sink = unsafe { VtMetalSink::with_layer(window.layer_ptr()) }.map_err(|e| format!("video sink: {e}"))?;
    let (commands, inbox) = mpsc::channel();
    let thread = std::thread::Builder::new().name("rp-app-session".into());
    match target.source {
        Source::Console { host, regist } => {
            let cfg = SessionConfig {
                host,
                regist_key: regist.regist_key,
                rp_key: regist.rp_key,
                height: 1080,
                fps: 60,
                hdr: false,
                codec_pref: rp_core::Codec::H265,
                bitrate_kbps: None,
                high_quality: false,
                microphone: false,
            };
            pad::watch();
            thread.spawn(move || drive(cfg, sink, inbox))
        }
        Source::Clip(path) => {
            let data = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            thread.spawn(move || play_clip(sink, &data, inbox))
        }
    }
    .map_err(|e| format!("spawn: {e}"))?;

    crate::overlay::link::set_actions(Some(Box::new(|id, _frame| {
        run_on_main(move || with_app(|app| app.action(&id)));
    })));
    APP.set(Some(App {
        window,
        commands,
        name: target.name,
        streaming: None,
        bar_shown: true,
        muted: false,
        moving: false,
        quick: false,
        monitor: false,
        stats: None,
    }));
    with_app(App::publish);
    #[allow(deprecated)] // no non-deprecated call forces activation
    app.activateIgnoringOtherApps(true);
    app.run();
    Ok(())
}

/// The session's thread: starts it, forwards its events to the main thread and the main
/// thread's commands to it, and ends the app when it ends.
fn drive(cfg: SessionConfig, sink: VtMetalSink, inbox: Receiver<Command>) {
    let (tx, events) = mpsc::channel();
    // `RP_VERBOSE=1`: the session's control-plane lines on stderr, as in the SwiftUI app.
    let tuning = rp_core::Tuning { verbose: std::env::var_os("RP_VERBOSE").is_some(), ..Default::default() };
    let session = Arc::new(Session::start_with(cfg, Arc::new(Events(Mutex::new(tx))), Box::new(sink), tuning));
    pad::set_session(Some(Arc::clone(&session)));
    loop {
        match events.recv_timeout(Duration::from_millis(50)) {
            Ok(SessionEvent::Ended { error }) => {
                if let Some(e) = error {
                    eprintln!("session ended: {e}");
                }
                pad::set_session(None);
                run_on_main(|| std::process::exit(0));
                return;
            }
            Ok(SessionEvent::Streaming { width, height, codec, hdr }) => {
                let line = format!("{width} × {height} · {codec:?}{}", if hdr { " HDR" } else { "" });
                run_on_main(move || {
                    with_app(|app| {
                        app.streaming = Some(line);
                        app.publish();
                    })
                });
            }
            Ok(SessionEvent::Stats(stats)) => run_on_main(move || {
                with_app(|app| {
                    app.stats = Some(stats);
                    if app.quick || app.monitor {
                        app.publish();
                    }
                })
            }),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(command) = inbox.try_recv() {
            match command {
                Command::Muted(muted) => session.set_audio_muted(muted),
                Command::Stop => session.stop(),
            }
        }
    }
}

/// Loops `data` into the sink at 60 fps until told to stop.
fn play_clip(mut sink: VtMetalSink, data: &[u8], inbox: Receiver<Command>) {
    use rp_media::VideoSink;
    let aus: Vec<&[u8]> = rp_media::annexb::access_units(true, data).collect();
    let Some(first) = aus.first() else { return };
    if let Err(e) = sink.configure(rp_media::Codec::H265, first) {
        eprintln!("clip: {e}");
        return;
    }
    run_on_main(|| {
        with_app(|app| {
            app.streaming = Some("Clip".into());
            app.publish();
        })
    });
    let interval = Duration::from_micros(16_667);
    let mut due = std::time::Instant::now();
    loop {
        for (i, au) in aus.iter().enumerate() {
            if matches!(inbox.try_recv(), Ok(Command::Stop)) {
                run_on_main(|| std::process::exit(0));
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

/// Passes the session's state events on (not the per-second stats or the pad's feedback).
struct Events(Mutex<Sender<SessionEvent>>);

impl rp_core::EventSink for Events {
    fn on_event(&self, ev: SessionEvent) {
        if !matches!(ev, SessionEvent::Stats(_) | SessionEvent::Rumble(_) | SessionEvent::Triggers(_)) {
            let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).send(ev);
        }
    }
}

fn on_window(event: Event) {
    with_app(|app| match event {
        Event::Click => {
            app.bar_shown = !app.bar_shown;
            app.publish();
        }
        Event::RightClick => {
            app.quick = !app.quick;
            app.publish();
        }
        Event::FullScreenMoving(moving) => {
            app.moving = moving;
            app.publish();
        }
        Event::Closed => app.quit(),
    });
}

impl App {
    fn action(&mut self, id: &str) {
        match id {
            "win.close" | "quit" => self.quit(),
            "win.minimize" => self.window.minimize(),
            "win.fullscreen" | "fullscreen" => self.window.toggle_full_screen(),
            "mute" => {
                self.muted = !self.muted;
                let _ = self.commands.send(Command::Muted(self.muted));
                self.publish();
            }
            "quick" | "resume" => {
                self.quick = id == "quick";
                self.publish();
            }
            "monitor" => {
                self.monitor = !self.monitor;
                self.publish();
            }
            _ => eprintln!("overlay action not handled yet: {id}"),
        }
    }

    /// Ends the session; the app quits once it has said goodbye to the console.
    fn quit(&mut self) {
        let _ = self.commands.send(Command::Stop);
    }

    /// Hands the overlay what to show now.
    fn publish(&mut self) {
        if self.moving {
            crate::overlay::link::set_state(String::new());
            return;
        }
        let full = self.window.is_full_screen();
        let sound = if self.muted { "speaker.slash.fill" } else { "speaker.wave.2.fill" };
        let screen = if full { "arrow.down.right.and.arrow.up.left" } else { "arrow.up.left.and.arrow.down.right" };
        let status = self.streaming.clone().unwrap_or_else(|| "正在连接…".into());
        let gauge = "gauge.with.dots.needle.33percent";
        symbols::ensure(["wifi", sound, screen, "xmark", "play.fill", gauge]);
        let s = self.stats.unwrap_or_default();
        let fps = s.fps_presented.round() as u32;
        // The engine reports an unknown round trip as 0.
        let delay = if s.rtt_ms > 0.0 { format!("{:.0}", s.rtt_ms) } else { "–".into() };
        let quick = self.quick.then(|| {
            let stage = |name: &str, ms: f32| json!({ "name": name, "ms": ms, "text": format!("{ms:.1} ms") });
            json!({
                "readout": {
                    "title": self.name,
                    "status": status,
                    "headlines": [["帧率", fps.to_string(), "fps"], ["延迟", delay, "ms"], ["数据", format!("{:.1}", s.mbps), "Mbps"]],
                    "timing": "每帧各环节耗时",
                    "stages": [stage("接收", s.assembly_ms), stage("解码", s.decode_ms), stage("显示", s.glass_ms)],
                },
                "controls": [
                    { "id": "resume", "title": "继续游戏", "icon": "play.fill", "primary": true },
                    { "id": "mute", "title": if self.muted { "取消静音" } else { "静音" }, "icon": sound, "widest": "取消静音" },
                    { "id": "fullscreen", "title": if full { "退出全屏" } else { "全屏" }, "icon": screen, "widest": "退出全屏" },
                    { "id": "monitor", "title": if self.monitor { "隐藏监视器" } else { "性能监视器" }, "icon": gauge, "widest": "性能监视器" },
                    { "id": "quit", "title": "断开连接", "icon": "xmark", "lead": 16 },
                ],
            })
        });
        // Out of the quick menu's way; its middle level with the bar's (bar.rs: 2 + 52 / 2).
        let monitor = (self.monitor && !self.quick).then(|| {
            json!({ "minimal": { "mid": 28, "text": format!("{fps} fps · {delay} ms · {:.1} Mbps", s.mbps) } })
        });
        let state = json!({
            "quick": quick,
            "monitor": monitor,
            "bar": {
                "shown": self.bar_shown,
                "status": { "icon": "wifi", "text": self.name, "detail": status, "help": "" },
                "buttons": [
                    { "id": "mute", "icon": sound, "dim": self.muted, "help": "Sound" },
                    { "id": "fullscreen", "icon": screen, "help": "Full Screen" },
                    { "id": "quit", "icon": "xmark", "help": "Stop" },
                ],
                "windowControls": !full,
            },
        });
        crate::overlay::link::set_state(state.to_string());
    }
}

/// The menu bar: Quit (⌘Q, which ends the session first) and Enter Full Screen (⌃⌘F).
fn menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let item = |title: &str, action, key: &str| {
        // SAFETY: plain initialiser; the actions go up the responder chain.
        unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        }
    };
    let bar = NSMenu::new(mtm);
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);
    app_menu.addItem(&item("Quit Couchjet", sel!(performClose:), "q"));
    app_item.setSubmenu(Some(&app_menu));
    bar.addItem(&app_item);
    let view_item = NSMenuItem::new(mtm);
    let view_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("View"));
    let full = item("Enter Full Screen", sel!(toggleFullScreen:), "f");
    full.setKeyEquivalentModifierMask(
        objc2_app_kit::NSEventModifierFlags::Command | objc2_app_kit::NSEventModifierFlags::Control,
    );
    view_menu.addItem(&full);
    view_item.setSubmenu(Some(&view_menu));
    bar.addItem(&view_item);
    bar
}
