//! The menu bar, as the SwiftUI app has it: the standard menus SwiftUI adds, `AppCommands`
//! (Add, Import and Export PlayStations, Search for PlayStations) and the Game menu
//! (`StreamMenu` in CouchjetApp.swift).
//!
//! The Game menu is made again from the stream's state each time it opens (or a key looks for
//! its shortcut), from sections of the overlay's menu JSON: `{ title?, items: [{ id, title,
//! checked?, enabled?, key?, mods?, submenu? }] }`. A row picked sends its id to the stream, as
//! the overlay's rows do.
//!
//! ponytail: the library's commands, Settings and Check for Updates are there but off until the
//! library, Settings and the updater are carried over.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEventModifierFlags, NSMenu, NSMenuDelegate, NSMenuItem};
use objc2_foundation::NSString;
use serde_json::Value;

use crate::tr::{system, tr};

/// What a row picked does, and the Game menu's sections now.
#[derive(Clone, Copy)]
pub struct Hooks {
    pub pick: fn(&str),
    pub game: fn() -> Value,
}

thread_local! {
    static HOOKS: Cell<Option<Hooks>> = const { Cell::new(None) };
    static TARGET: RefCell<Option<Retained<Target>>> = const { RefCell::new(None) };
    /// Where a popped-up menu's row goes while it is up.
    static POPUP: Cell<Option<fn(&str)>> = const { Cell::new(None) };
}

/// A menu of `rows` (`(id, title, checked)`, an empty id a line between groups, a `-` id a
/// group's heading) popped up at `at` (points from `view`'s top left), its row picked sent to
/// `pick`. Returns once the menu is gone.
pub fn pop_up(view: &objc2_app_kit::NSView, at: (f64, f64), rows: &[(String, String, bool)], pick: fn(&str)) {
    let mtm = MainThreadMarker::from(view);
    let Some(target) = TARGET.with_borrow(Clone::clone) else { return };
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
    menu.setAutoenablesItems(false);
    for (id, title, checked) in rows {
        if id.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let item = new_item(mtm, title, "", NSEventModifierFlags::Command);
        if id == "-" {
            item.setEnabled(false);
            menu.addItem(&item);
            continue;
        }
        item.setState(if *checked { NSControlStateValueOn } else { NSControlStateValueOff });
        aim(&item, id, &target);
        menu.addItem(&item);
    }
    // The view's y runs up unless it is flipped.
    let y = if view.isFlipped() { at.1 } else { view.bounds().size.height - at.1 };
    POPUP.set(Some(pick));
    // The menu's run loop is modal: its pick has run by the time this returns.
    menu.popUpMenuPositioningItem_atLocation_inView(None, objc2_core_foundation::CGPoint::new(at.0, y), Some(view));
    POPUP.set(None);
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPMenuTarget"]
    struct Target;

    // SAFETY: no requirements.
    unsafe impl NSObjectProtocol for Target {}

    // SAFETY: the signature matches NSMenuDelegate's.
    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            if let Some(hooks) = HOOKS.get() {
                fill(menu, &(hooks.game)(), self);
            }
        }
    }

    impl Target {
        #[unsafe(method(pick:))]
        fn pick(&self, sender: &NSMenuItem) {
            let Some(id) = sender.representedObject().and_then(|o| o.downcast::<NSString>().ok()) else { return };
            // A menu popped up by a page answers to it; the menu bar's to the stream.
            if let Some(pick) = POPUP.get() {
                pick(&id.to_string());
            } else if let Some(hooks) = HOOKS.get() {
                (hooks.pick)(&id.to_string());
            }
        }
    }
);

/// Sets the app's menu bar.
pub fn install(mtm: MainThreadMarker, hooks: Hooks) {
    HOOKS.set(Some(hooks));
    // SAFETY: NSObject's initialiser.
    let target: Retained<Target> = unsafe { msg_send![super(Target::alloc(mtm).set_ivars(())), init] };
    let app = NSApplication::sharedApplication(mtm);
    let bar = NSMenu::new(mtm);
    let cmd = NSEventModifierFlags::Command;
    let opt = NSEventModifierFlags::Option;

    // The app's menu. The bundle's name heads it.
    let services = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&system("Services", "服务")));
    let app_menu = menu(mtm, "", vec![
        Row::action(&system("About PPlayer", "关于 PPlayer"), sel!(orderFrontStandardAboutPanel:)),
        Row::off(&tr("Check for Updates…")),
        Row::Separator,
        Row::pick(&system("Settings…", "设置…"), "settings").key(",", cmd),
        Row::Separator,
        Row::Submenu(services.clone()),
        Row::Separator,
        Row::action(&system("Hide PPlayer", "隐藏 PPlayer"), sel!(hide:)).key("h", cmd),
        Row::action(&system("Hide Others", "隐藏其他"), sel!(hideOtherApplications:)).key("h", cmd | opt),
        Row::action(&system("Show All", "全部显示"), sel!(unhideAllApplications:)),
        Row::Separator,
        // Ends the stream first, saying goodbye to the console; the app then quits.
        Row::pick(&system("Quit PPlayer", "退出 PPlayer"), "end").key("q", cmd),
    ], &target);
    app.setServicesMenu(Some(&services));

    let file = menu(mtm, &system("File", "文件"), vec![
        Row::off(&tr("Add PlayStation…")).key("n", cmd),
        Row::Separator,
        Row::action(&system("Close", "关闭"), sel!(performClose:)).key("w", cmd),
        Row::Separator,
        Row::off(&tr("Import PlayStations…")),
        Row::off(&tr("Export PlayStations…")),
    ], &target);

    let edit = menu(mtm, &system("Edit", "编辑"), vec![
        Row::action(&system("Undo", "撤销"), sel!(undo:)).key("z", cmd),
        Row::action(&system("Redo", "重做"), sel!(redo:)).key("z", cmd | NSEventModifierFlags::Shift),
        Row::Separator,
        Row::action(&system("Cut", "剪切"), sel!(cut:)).key("x", cmd),
        Row::action(&system("Copy", "拷贝"), sel!(copy:)).key("c", cmd),
        Row::action(&system("Paste", "粘贴"), sel!(paste:)).key("v", cmd),
        Row::action(&system("Select All", "全选"), sel!(selectAll:)).key("a", cmd),
    ], &target);

    let game = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&tr("Game")));
    game.setAutoenablesItems(false);
    game.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    fill(&game, &(hooks.game)(), &target);

    let view = menu(mtm, &system("View", "显示"), vec![
        Row::off(&tr("Search for PlayStations")).key("r", cmd),
        Row::Separator,
        Row::action(&system("Enter Full Screen", "进入全屏幕"), sel!(toggleFullScreen:)).key("f", cmd | NSEventModifierFlags::Control),
    ], &target);

    let window = menu(mtm, &system("Window", "窗口"), vec![
        Row::action(&system("Minimize", "最小化"), sel!(performMiniaturize:)).key("m", cmd),
        Row::action(&system("Zoom", "缩放"), sel!(performZoom:)),
        Row::Separator,
        Row::action(&system("Bring All to Front", "前置全部窗口"), sel!(arrangeInFront:)),
    ], &target);
    app.setWindowsMenu(Some(&window));

    // The system puts its search in it.
    let help = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&system("Help", "帮助")));
    app.setHelpMenu(Some(&help));

    for m in [&app_menu, &file, &edit, &game, &view, &window, &help] {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&m.title());
        item.setSubmenu(Some(m));
        bar.addItem(&item);
    }
    app.setMainMenu(Some(&bar));
    TARGET.replace(Some(target));
}

/// A row of a fixed menu.
enum Row {
    Item { title: String, action: Option<Sel>, pick: Option<String>, key: String, mods: NSEventModifierFlags },
    Submenu(Retained<NSMenu>),
    Separator,
}

impl Row {
    /// Sent up the responder chain.
    fn action(title: &str, action: Sel) -> Self {
        Row::Item { title: title.into(), action: Some(action), pick: None, key: String::new(), mods: NSEventModifierFlags::Command }
    }

    /// Sent to the stream.
    fn pick(title: &str, id: &str) -> Self {
        Row::Item { title: title.into(), action: None, pick: Some(id.into()), key: String::new(), mods: NSEventModifierFlags::Command }
    }

    /// Shown, but off.
    fn off(title: &str) -> Self {
        Row::Item { title: title.into(), action: None, pick: None, key: String::new(), mods: NSEventModifierFlags::Command }
    }

    fn key(mut self, k: &str, m: NSEventModifierFlags) -> Self {
        if let Row::Item { key, mods, .. } = &mut self {
            *key = k.into();
            *mods = m;
        }
        self
    }
}

fn menu(mtm: MainThreadMarker, title: &str, rows: Vec<Row>, target: &Target) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    for row in rows {
        match row {
            Row::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
            Row::Submenu(sub) => {
                let item = NSMenuItem::new(mtm);
                item.setTitle(&sub.title());
                item.setSubmenu(Some(&sub));
                menu.addItem(&item);
            }
            Row::Item { title, action, pick, key, mods } => {
                let item = new_item(mtm, &title, &key, mods);
                if let Some(id) = pick {
                    aim(&item, &id, target);
                } else {
                    // SAFETY: the standard actions take a sender, as the responder chain expects.
                    unsafe { item.setAction(action) };
                }
                menu.addItem(&item);
            }
        }
    }
    menu
}

fn new_item(mtm: MainThreadMarker, title: &str, key: &str, mods: NSEventModifierFlags) -> Retained<NSMenuItem> {
    // SAFETY: plain initialiser; the action is set after.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), None, &NSString::from_str(key))
    };
    if !key.is_empty() {
        item.setKeyEquivalentModifierMask(mods);
    }
    item
}

/// `item` sends `id` to the stream.
fn aim(item: &NSMenuItem, id: &str, target: &Target) {
    // SAFETY: `pick:` takes the item; the target lives as long as the app (`TARGET`).
    unsafe {
        item.setTarget(Some(target));
        item.setAction(Some(sel!(pick:)));
        item.setRepresentedObject(Some(&NSString::from_str(id)));
    }
}

/// `menu`'s rows made again from `sections`, a line between sections.
fn fill(menu: &NSMenu, sections: &Value, target: &Target) {
    let mtm = MainThreadMarker::from(target);
    menu.removeAllItems();
    menu.setAutoenablesItems(false);
    for (i, section) in sections.as_array().into_iter().flatten().enumerate() {
        if i > 0 {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        if let Some(title) = section["title"].as_str() {
            let header = new_item(mtm, title, "", NSEventModifierFlags::Command);
            header.setEnabled(false);
            menu.addItem(&header);
        }
        for row in section["items"].as_array().into_iter().flatten() {
            let mods = row["mods"].as_array().map_or(NSEventModifierFlags::Command, |mods| {
                mods.iter().fold(NSEventModifierFlags::empty(), |all, m| {
                    all | match m.as_str() {
                        Some("shift") => NSEventModifierFlags::Shift,
                        Some("ctrl") => NSEventModifierFlags::Control,
                        Some("opt") => NSEventModifierFlags::Option,
                        _ => NSEventModifierFlags::Command,
                    }
                })
            });
            let item = new_item(mtm, row["title"].as_str().unwrap_or_default(), row["key"].as_str().unwrap_or_default(), mods);
            item.setState(if row["checked"].as_bool() == Some(true) { NSControlStateValueOn } else { NSControlStateValueOff });
            item.setEnabled(row["enabled"].as_bool().unwrap_or(true));
            if row["submenu"].is_array() {
                let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &item.title());
                fill(&sub, &row["submenu"], target);
                item.setSubmenu(Some(&sub));
            } else if let Some(id) = row["id"].as_str() {
                aim(&item, id, target);
            }
            menu.addItem(&item);
        }
    }
}
