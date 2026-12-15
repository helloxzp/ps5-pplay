//! PlayStation Network (Pairing.swift, SignInFile.swift, PSNSignIn.swift): who is signed in, the
//! sign-in kept for play over the internet, and Sony's sign-in page in a sheet.
//!
//! The sign-in sits where the SwiftUI app keeps it (`~/.config/rp/psn-sign-in.json`, readable
//! by this user only), and the account in the same settings, so the two apps share one sign-in.
//! Nothing here reads or writes pairing keys, and nothing is logged.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSFont, NSProgressIndicator, NSProgressIndicatorStyle, NSTextAlignment, NSTextField, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKWebView, WKWebViewConfiguration,
    WKWebsiteDataStore,
};
use rp_media::apple::window::run_on_main;

use super::settings;
use crate::tr::{tr, trf};

/// `Pairing.accountIDKey`, `onlineIDKey`.
pub const ACCOUNT_ID: &str = "psnAccountID";
pub const ONLINE_ID: &str = "psnOnlineID";

/// Signed in, and the PSN name to show if it was kept.
pub fn account_shown() -> Option<Option<String>> {
    let id = settings::string(ACCOUNT_ID, "");
    (!id.is_empty()).then(|| Some(settings::string(ONLINE_ID, "")).filter(|n| !n.is_empty()))
}

/// The sign-in `rp` and the SwiftUI app share: `~/.config/rp/psn-sign-in.json`.
fn account() -> rp_playstation::psn::Account {
    rp_playstation::psn::Account::kept()
}

/// The PSN wake under way, stopped by [`stop_waking`].
static WAKING: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = std::sync::Mutex::new(None);
/// The console a game is starting on: its pairing's MAC address and name, for [`wake`].
static AIM: std::sync::Mutex<(Option<String>, Option<String>)> = std::sync::Mutex::new((None, None));

/// The console the next [`wake`] is for.
pub fn aim(mac: Option<String>, name: Option<String>) {
    *AIM.lock().unwrap_or_else(|e| e.into_inner()) = (mac, name);
}

/// Wakes the console through PSN, as ConsoleRemote and the PS Remote Play app do: a PS5 in rest
/// mode on Wi-Fi keeps only its PSN connection and answers nothing on the LAN, so the LAN
/// wake-up never reaches it. A Remote Play session is opened and the console asked to join;
/// joining wakes it, and the session is left at once. The LAN session meanwhile finds it awake.
/// Nothing when not signed in. The [`aim`]ed MAC address and name pick the console from the
/// account's: a PS5's device id ends in its MAC address.
pub fn wake() {
    let (mac, name) = AIM.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Some(old) = WAKING.lock().unwrap_or_else(|e| e.into_inner()).replace(stop.clone()) {
        old.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    std::thread::spawn(move || {
        let account = account();
        let say = |what: &str| {
            if std::env::var_os("RP_VERBOSE").is_some() {
                eprintln!("PSN wake: {what}");
            }
        };
        if !account.signed_in().unwrap_or(false) {
            return say("not signed in to PSN");
        }
        let consoles = match account.consoles() {
            Ok(c) => c,
            Err(e) => return say(&format!("no console list: {e}")),
        };
        let Some(console) = pick(&consoles, mac.as_deref(), name.as_deref()).cloned() else {
            return say(&format!("none of the account's {} consoles is this one", consoles.len()));
        };
        say("asking the console to join a session");
        // Joined means awake: dropping the session leaves it.
        match account.remote_until(&console, &stop) {
            Ok(_) => say("the console joined"),
            Err(e) => say(&format!("{e}")),
        }
    });
}

/// The PSN wake is no longer needed: the console answered, or the session ended.
pub fn stop_waking() {
    if let Some(stop) = WAKING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The account's console with this MAC address at the end of its device id, else the one of
/// this name, else the only one with Remote Play on.
fn pick<'a>(consoles: &'a [rp_playstation::psn::PsnConsole], mac: Option<&str>, name: Option<&str>) -> Option<&'a rp_playstation::psn::PsnConsole> {
    let mac = mac.map(|m| m.replace([':', '-'], "").to_ascii_lowercase()).filter(|m| m.len() == 12);
    let able: Vec<_> = consoles.iter().filter(|c| c.remote_play).collect();
    mac.and_then(|m| able.iter().find(|c| c.duid.to_ascii_lowercase().ends_with(&m)))
        .or_else(|| name.and_then(|n| able.iter().find(|c| c.name == n)))
        .or_else(|| (able.len() == 1).then(|| &able[0]))
        .copied()
}

/// `Pairing.signOut`: the account and its kept sign-in forgotten. Consoles set up keep their
/// keys and keep working.
pub fn sign_out() {
    let _ = account().sign_out();
    settings::remove(ACCOUNT_ID);
    settings::remove(ONLINE_ID);
}

/// `NetworkCheckSection.sentence` for `checkNetwork`: blocks a few seconds.
pub fn check_network() -> String {
    use rp_playstation::psn::NatMapping as M;
    let Ok(check) = rp_playstation::psn::nat_check_default() else {
        return tr("No answer came back. This network may block internet play, or it is offline.");
    };
    if check.mapping == M::NoAnswer {
        return tr("No answer came back. This network may block internet play, or it is offline.");
    }
    if check.carrier_nat {
        return tr("Internet play may not connect here. This network shares one internet address with other customers, as mobile data often does.");
    }
    tr(match check.mapping {
        M::NoNat | M::EndpointIndependent => {
            "This check found no problem on this network. Internet play also depends on your PS5's network, and some mobile networks still block it."
        }
        M::EndpointDependent => {
            "Internet play may not connect here. This network uses a different port for each connection, so the PS5 may not find this device."
        }
        _ => "The check could not finish. Try again in a moment.",
    })
}

// MARK: The sign-in sheet

const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 640.0;
const HEADER: f64 = 48.0;

struct SignIn {
    parent: Retained<NSWindow>,
    sheet: Retained<NSWindow>,
    web: Retained<WKWebView>,
    spinner: Retained<NSProgressIndicator>,
    /// What went wrong or what is happening, with its button, over the page.
    heading: Retained<NSTextField>,
    words: Retained<NSTextField>,
    button: Retained<NSButton>,
    _delegate: Retained<Delegate>,
    /// The redirect was caught, or the page failed: later calls from the page are ignored.
    done: bool,
    /// The sign-in worked but couldn't be kept: the button only closes.
    not_kept: bool,
    on_signed_in: fn(),
}

thread_local! {
    static SIGN_IN: RefCell<Option<SignIn>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPSignInDelegate"]
    struct Delegate;

    // SAFETY: no requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the signatures match WKNavigationDelegate's.
    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _web: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            // SAFETY: WebKit's own objects, on the main thread.
            let url = unsafe { action.request().URL() };
            let caught = caught(url.as_deref());
            handler.call((if caught { WKNavigationActionPolicy::Cancel } else { WKNavigationActionPolicy::Allow },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>) {
            SIGN_IN.with_borrow(|s| {
                if let Some(s) = s
                    && !s.done
                {
                    s.spinner.setHidden(true);
                }
            });
        }

        #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
        fn redirected(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
            // SAFETY: as above.
            if caught(unsafe { web.URL() }.as_deref()) {
                unsafe { web.stopLoading() };
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed_early(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            // The redirect host may not load at all: the failing URL is the one with the code.
            let failing = error.userInfo().objectForKey(&NSString::from_str("NSErrorFailingURLKey"));
            let url = failing.and_then(|u| u.downcast::<NSURL>().ok());
            if !caught(url.as_deref()) {
                failed(error);
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed_late(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            failed(error);
        }
    }

    impl Delegate {
        #[unsafe(method(cancel:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            close();
        }

        #[unsafe(method(button:))]
        fn button(&self, _sender: Option<&AnyObject>) {
            let not_kept = SIGN_IN.with_borrow(|s| s.as_ref().is_some_and(|s| s.not_kept));
            if not_kept { close() } else { load() }
        }
    }
);

/// True (and handled once) when `url` is Sony's redirect carrying the code.
fn caught(url: Option<&NSURL>) -> bool {
    let Some(text) = url.and_then(|u| u.absoluteString()).map(|s| s.to_string()) else { return false };
    if !text.starts_with(rp_playstation::psn::REDIRECT_URL) {
        return false;
    }
    let first = SIGN_IN.with_borrow_mut(|s| s.as_mut().is_some_and(|s| !std::mem::replace(&mut s.done, true)));
    if first {
        finish(text);
    }
    true
}

/// A real load failure, not the cancel this makes itself (NSURLErrorCancelled, or WebKit's
/// "frame load interrupted" after a policy cancel).
fn failed(error: &NSError) {
    let (domain, code) = (error.domain().to_string(), error.code());
    if code == -999 || (domain == "WebKitErrorDomain" && code == 102) {
        return;
    }
    let first = SIGN_IN.with_borrow_mut(|s| s.as_mut().is_some_and(|s| !std::mem::replace(&mut s.done, true)));
    if first {
        show(None, &tr("Sony’s sign-in page didn’t load. Check your internet connection and try again."), Some(&tr("Try Again")));
    }
}

/// `Pairing.finishSignIn`: the code exchanged for the account, off the main thread.
fn finish(redirect: String) {
    show(None, &tr("Finishing sign-in…"), None);
    SIGN_IN.with_borrow(|s| {
        if let Some(s) = s {
            s.spinner.setHidden(false);
        }
    });
    std::thread::spawn(move || {
        let signed = rp_playstation::psn::extract_code(&redirect).and_then(|code| account().sign_in_as(&code));
        run_on_main(move || match signed {
            Ok((who, kept)) => {
                settings::set_string(ACCOUNT_ID, &who.account_id);
                match &who.online_id {
                    Some(name) => settings::set_string(ONLINE_ID, name),
                    None => settings::remove(ONLINE_ID),
                }
                let done = SIGN_IN.with_borrow_mut(|s| s.as_mut().map(|s| { s.not_kept = !kept; s.on_signed_in }));
                if kept {
                    close();
                    if let Some(done) = done {
                        done();
                    }
                } else {
                    let words = trf(
                        "You’re signed in, and setting up a PlayStation works. Playing over the internet needs the sign-in kept on this %@, and that didn’t work. Signing in again may fix it.",
                        &[&"Mac"],
                    );
                    show(Some(&tr("Couldn’t keep the sign-in")), &words, Some(&tr("OK")));
                }
            }
            Err(_) => show(None, &tr("Signing in to PlayStation Network didn’t work. Try again."), Some(&tr("Try Again"))),
        });
    });
}

/// The page hidden, and in its place `heading`, `words` and a button (none: no button).
fn show(heading: Option<&str>, words: &str, button: Option<&str>) {
    SIGN_IN.with_borrow(|s| {
        let Some(s) = s else { return };
        s.web.setHidden(true);
        s.spinner.setHidden(button.is_some());
        s.heading.setHidden(heading.is_none());
        s.heading.setStringValue(&NSString::from_str(heading.unwrap_or("")));
        s.words.setHidden(false);
        s.words.setStringValue(&NSString::from_str(words));
        s.button.setHidden(button.is_none());
        s.button.setTitle(&NSString::from_str(button.unwrap_or("")));
    });
}

/// Sony's page, from the start: the first time and on Try Again.
fn load() {
    SIGN_IN.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        s.done = false;
        s.not_kept = false;
        s.web.setHidden(false);
        s.spinner.setHidden(false);
        s.heading.setHidden(true);
        s.words.setHidden(true);
        s.button.setHidden(true);
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(&rp_playstation::psn::login_url())) {
            // SAFETY: a fresh request for the web view, on the main thread.
            unsafe { s.web.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        }
    });
}

/// Ends the sheet; it slides back up, as a sheet does.
fn close() {
    if let Some(s) = SIGN_IN.take() {
        // SAFETY: on the main thread.
        unsafe { s.web.stopLoading() };
        s.parent.endSheet(&s.sheet);
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

/// `PSNSignInSheet` over `parent`: Sony's sign-in page in a private web view, with Cancel. When
/// Sony redirects to the Remote Play redirect URL, the code in it is turned into the account
/// here; the password goes to Sony only, and nothing from the page outlives the sheet.
pub fn sign_in(mtm: MainThreadMarker, parent: &NSWindow, on_signed_in: fn()) {
    if SIGN_IN.with_borrow(Option::is_some) {
        return;
    }
    // SAFETY: plain initialiser with valid arguments, on the main thread.
    let sheet = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect(0.0, 0.0, WIDTH, HEIGHT),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: held by SIGN_IN until the sheet ends.
    unsafe { sheet.setReleasedWhenClosed(false) };
    let content = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, HEIGHT));
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    let target: &AnyObject = &delegate;

    let title = NSTextField::labelWithString(&NSString::from_str(&tr("Sign in to PlayStation Network")), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    title.setFrame(rect(20.0, HEIGHT - HEADER + 14.0, 300.0, 20.0));
    content.addSubview(&title);
    // SAFETY: the target outlives the button: both are held until the sheet ends.
    let cancel = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(&tr("Cancel")), Some(target), Some(sel!(cancel:)), mtm) };
    cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    cancel.sizeToFit();
    let width = cancel.frame().size.width;
    cancel.setFrame(rect(WIDTH - 20.0 - width, HEIGHT - HEADER + 10.0, width, 28.0));
    content.addSubview(&cancel);

    // Nothing from the sign-in (cookies, storage) outlives the sheet.
    // SAFETY: WebKit's initialisers, on the main thread.
    let web = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), rect(0.0, 0.0, WIDTH, HEIGHT - HEADER), &config)
    };
    // SAFETY: the delegate is held as long as the web view (both in SIGN_IN).
    unsafe { web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    content.addSubview(&web);

    let spinner = NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), rect(WIDTH / 2.0 - 16.0, (HEIGHT - HEADER) / 2.0 + 40.0, 32.0, 32.0));
    spinner.setStyle(NSProgressIndicatorStyle::Spinning);
    // SAFETY: on the main thread.
    unsafe { spinner.startAnimation(None) };
    content.addSubview(&spinner);

    let heading = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    heading.setFont(Some(&NSFont::systemFontOfSize_weight(15.0, unsafe { objc2_app_kit::NSFontWeightSemibold })));
    heading.setAlignment(NSTextAlignment::Center);
    heading.setFrame(rect(32.0, (HEIGHT - HEADER) / 2.0 + 10.0, WIDTH - 64.0, 22.0));
    content.addSubview(&heading);
    let words = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
    words.setAlignment(NSTextAlignment::Center);
    words.setFrame(rect(32.0, (HEIGHT - HEADER) / 2.0 - 70.0, WIDTH - 64.0, 74.0));
    content.addSubview(&words);
    // SAFETY: as Cancel's.
    let button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(target), Some(sel!(button:)), mtm) };
    button.setKeyEquivalent(&NSString::from_str("\r"));
    button.setFrame(rect(WIDTH / 2.0 - 70.0, (HEIGHT - HEADER) / 2.0 - 120.0, 140.0, 32.0));
    content.addSubview(&button);

    sheet.setContentView(Some(&content));
    SIGN_IN.set(Some(SignIn {
        parent: parent.retain(),
        sheet: sheet.clone(),
        web,
        spinner,
        heading,
        words,
        button,
        _delegate: delegate,
        done: false,
        not_kept: false,
        on_signed_in,
    }));
    load();
    // It slides down from the window's title bar, as a sheet does.
    parent.beginSheet_completionHandler(&sheet, None);
}

#[cfg(test)]
mod tests {
    use super::pick;
    use rp_playstation::psn::PsnConsole;

    fn c(name: &str, duid: &str, remote_play: bool) -> PsnConsole {
        PsnConsole { name: name.into(), duid: duid.into(), remote_play }
    }

    #[test]
    fn the_wake_picks_the_paired_console_by_mac_then_name_then_the_only_one() {
        let list = [c("Den", "00000007000000005c96668e4e2d", true), c("PS5-Room", "0000000700000000aabbccddeeff", true)];
        assert_eq!(pick(&list, Some("5C:96:66:8E:4E:2D"), Some("PS5-Room")).unwrap().name, "Den");
        assert_eq!(pick(&list, None, Some("PS5-Room")).unwrap().name, "PS5-Room");
        assert!(pick(&list, None, Some("Other")).is_none(), "two to choose from, nothing says which");
        let one = [c("Den", "0000000700000000aabbccddeeff", true), c("Off", "00", false)];
        assert_eq!(pick(&one, Some("5c96668e4e2d"), None).unwrap().name, "Den");
    }
}
