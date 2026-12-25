//! Import and Export PlayStations (`ConsoleTransfer`): the console list as a settings file in
//! the shape other Remote Play apps also read and write, one entry per console under its name,
//! with its address, keys (Base64) and stream settings. Whoever has the file can play those
//! consoles, so it is written only when the person asks, after saying so.
//!
//! ponytail: the PlayStation Network sign-in isn't carried in the file either way; the account
//! ID is. Signing in again here takes a moment.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSModalResponseOK, NSOpenPanel, NSSavePanel};
use objc2_foundation::{NSArray, NSString};
use serde_json::{Map, Value, json};

use super::consoles::{self, Console};
use crate::mac::data::backdrop::Backdrop;
use crate::mac::settings::{self as s};
use crate::tr::{tr, trf};

/// The file's text for `list` (`ConsoleTransfer.encode`): fields Couchjet has a value for, none
/// made up; never a pairing code or login passcode.
fn encode(list: &[Console]) -> String {
    let fps = s::int(s::FRAME_RATE, 60);
    let hdr = s::bool(s::HDR, true);
    let (height, automatic) = match s::string(s::QUALITY, "auto").as_str() {
        "sharp" => (1080, 50_000),
        "light" => (540, 6_000),
        _ => (1080, 15_000),
    };
    let kbps = if s::bool(s::BITRATE_MANUAL, false) { s::int(s::BITRATE_MBPS, 15) * 1000 } else { automatic };
    let account = s::string(crate::mac::psn::ACCOUNT_ID, "");
    let online = s::string(crate::mac::psn::ONLINE_ID, "");
    let mut file = Map::new();
    for c in list {
        let mut entry = json!({
            "hostName": c.name, "hostAddr": c.address,
            "target": if c.ps5 { "1000100" } else { "1000" },
            // Couchjet plays H.265 on a PS5 (HDR when the setting is on), H.264 on a PS4.
            "streamingDecoder": if c.ps5 { if hdr { "HEVC HDR" } else { "HEVC" } } else { "H264" },
            "videoFps": fps, "bitRate": kbps,
            "videoWidth": height * 16 / 9, "videoHeight": height, "videoResolution": format!("{height}p"),
            "remoteKeyboardInput": i64::from(s::bool(s::KEYBOARD_MOUSE, false)),
        });
        if c.paired
            && let Some(keys) = consoles::regist(c)
        {
            entry["rpRegistKey"] = B64.encode(keys.regist_key).into();
            entry["rpKey"] = B64.encode(keys.rp_key).into();
        }
        // PPLAY's own: how the console looks here. The picture or film itself isn't in the file.
        let backdrop = Backdrop::load(&c.id);
        if backdrop != Backdrop::default() {
            entry["pplayBackdrop"] = serde_json::to_value(backdrop).unwrap_or_default();
        }
        if !account.is_empty() {
            entry["psnAccountId"] = account.clone().into();
        }
        if !online.is_empty() {
            entry["psnOnlineId"] = online.clone().into();
        }
        // Two consoles of the same name keep both entries.
        let name = if file.contains_key(&c.name) { format!("{} ({})", c.name, c.address) } else { c.name.clone() };
        file.insert(name, entry);
    }
    serde_json::to_string_pretty(&Value::Object(file)).unwrap_or_else(|_| "{}".into())
}

/// One console from a file: name, address, engine target, and both keys when it has them.
#[derive(Debug, PartialEq)]
struct Entry {
    name: String,
    address: String,
    target: &'static str,
    keys: Option<([u8; 16], [u8; 16])>,
    account: Option<String>,
    backdrop: Option<Backdrop>,
}

/// Entries with an address, in name order; an entry it can't read is skipped. None when the
/// text isn't such a file.
fn decode(text: &str) -> Option<Vec<Entry>> {
    let Value::Object(file) = serde_json::from_str(text).ok()? else { return None };
    let mut names: Vec<_> = file.keys().cloned().collect();
    names.sort();
    let key = |v: &Value| v.as_str().and_then(|k| B64.decode(k).ok()).and_then(|k| <[u8; 16]>::try_from(k).ok());
    Some(
        names
            .into_iter()
            .filter_map(|n| {
                let e = &file[&n];
                let address = e["hostAddr"].as_str().filter(|a| !a.is_empty())?.to_owned();
                let target = match e["target"].as_str().and_then(|t| t.parse::<i64>().ok()) {
                    Some(800) => "Ps4_8",
                    Some(900) => "Ps4_9",
                    Some(1000) => "Ps4_10",
                    Some(0) => "Ps4Unknown",
                    Some(1_000_000) => "Ps5Unknown",
                    _ => "Ps5_1",
                };
                Some(Entry {
                    name: e["hostName"].as_str().unwrap_or(&n).to_owned(),
                    address,
                    target,
                    keys: key(&e["rpRegistKey"]).zip(key(&e["rpKey"])),
                    account: e["psnAccountId"].as_str().filter(|a| !a.is_empty()).map(str::to_owned),
                    backdrop: serde_json::from_value(e["pplayBackdrop"].clone()).ok(),
                })
            })
            .collect(),
    )
}

/// Asks first (the file holds keys), then where to save it.
pub(super) fn export(mtm: MainThreadMarker, list: &[Console]) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&tr("Export your PlayStations?")));
    alert.setInformativeText(&NSString::from_str(&tr(
        "The file holds the keys PPlayer uses to connect and your PlayStation Network sign-in, so anyone with it can play your consoles and use your account. Keep it somewhere private.",
    )));
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.addButtonWithTitle(&NSString::from_str(&tr("Export…")));
    alert.addButtonWithTitle(&NSString::from_str(&tr("Cancel")));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return;
    }
    let panel = NSSavePanel::savePanel(mtm);
    panel.setNameFieldStringValue(&NSString::from_str("PlayStationSettings.json"));
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URL().and_then(|u| u.path()) else { return };
    let path = path.to_string();
    // Readable by this user only: it holds keys.
    use std::os::unix::fs::OpenOptionsExt;
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, encode(list).as_bytes()));
    if written.is_err() {
        // Not in the catalog: the SwiftUI app's exporter says it itself.
        tell(mtm, &crate::tr::system("Couldn’t save the file.", "无法保存文件。"));
    }
}

/// The file to import, chosen in an open panel: its text.
pub(super) fn choose(mtm: MainThreadMarker) -> Option<String> {
    Some(std::fs::read_to_string(open(mtm, &["json"])?).unwrap_or_default())
}

/// A file of one of `types`, chosen in an open panel: its path.
pub(super) fn open(mtm: MainThreadMarker, types: &[&str]) -> Option<String> {
    let types: Vec<_> = types.iter().map(|t| NSString::from_str(t)).collect();
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&types)));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    Some(panel.URL()?.path()?.to_string())
}

/// `Library.importConsoles`, off the main thread: each entry matched to a console the list
/// knows by address, or found there now; its keys saved unless it is set up here already (those
/// stay as they are). `list` is the library's; the found ones come back to merge. The line to
/// show, and the consoles found.
pub(super) fn import(text: &str, list: &[Console]) -> (String, Vec<Console>) {
    let Some(entries) = decode(text).filter(|e| !e.is_empty()) else {
        return (tr("That file has no PlayStations PPlayer can read."), Vec::new());
    };
    if s::string(crate::mac::psn::ACCOUNT_ID, "").is_empty()
        && let Some(id) = entries.iter().find_map(|e| e.account.clone())
    {
        s::set_string(crate::mac::psn::ACCOUNT_ID, &id);
    }
    let (mut set_up, mut kept) = (0, 0);
    let mut found = Vec::new();
    let mut failed = Vec::new();
    for e in &entries {
        let known = list.iter().find(|c| c.address == e.address && !c.is_manual()).cloned();
        let console = match known {
            Some(c) => c,
            None => match consoles::probe(&e.address).filter(|c| !c.is_manual()) {
                Some(c) => {
                    found.push(c.clone());
                    c
                }
                None => {
                    failed.push(e.name.clone());
                    continue;
                }
            },
        };
        // Its backdrop, unless it has one here or its picture isn't on this Mac.
        if let Some(b) = e.backdrop.clone().filter(|b| b.look != "picture" || b.path().is_some())
            && Backdrop::load(&console.id) == Backdrop::default()
        {
            b.save(&console.id);
        }
        let Some((regist_key, rp_key)) = e.keys else { continue };
        let dir = consoles::keys_dir();
        let file = playstation::RegistFile {
            target: Some(e.target.to_owned()),
            nickname: Some(console.name.clone()),
            mac: Some(console.id.to_ascii_lowercase()),
            regist_key,
            rp_key,
        };
        // Never replaces a pairing: one saved for this console stays as it is.
        let existing = playstation::RegistFile::existing(&dir, file.mac.as_deref(), file.nickname.as_deref()).map_or(true, |f| !f.is_empty());
        if existing {
            kept += 1;
        } else if file.save(&dir).is_ok() {
            set_up += 1;
        } else {
            failed.push(e.name.clone());
        }
    }
    let mut lines = Vec::new();
    if set_up > 0 {
        lines.push(trf("Set up from the file: %lld.", &[&set_up]));
    }
    if set_up == 0 && !found.is_empty() {
        lines.push(trf("Added to the list: %lld.", &[&found.len()]));
    }
    if kept > 0 {
        lines.push(trf("Already set up here, left as they were: %lld.", &[&kept]));
    }
    if !failed.is_empty() {
        lines.push(trf("Couldn’t import %@. Make sure they’re on and on this network, then import again.", &[&failed.join(", ")]));
    }
    let line = if lines.is_empty() { tr("Nothing new in that file.") } else { lines.join(" ") };
    (line, found)
}

/// A short message over the library, as `library.notice` shows one.
pub(super) fn tell(mtm: MainThreadMarker, words: &str) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(words));
    alert.addButtonWithTitle(&NSString::from_str(&tr("OK")));
    alert.runModal();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reads_back_its_consoles() {
        let text = r#"{"Den":{"hostName":"Den","hostAddr":"192.168.1.5","target":"1000",
            "rpRegistKey":"AAAAAAAAAAAAAAAAAAAAAA==","rpKey":"AQEBAQEBAQEBAQEBAQEBAQ==","psnAccountId":"abc"},
            "Bad":{"hostName":"Bad"},"Loft":{"hostAddr":"192.168.1.6","rpKey":"short","pplayBackdrop":{"look":"aurora"}}}"#;
        let e = decode(text).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].name.as_str(), e[0].target), ("Den", "Ps4_10"));
        assert_eq!(e[0].keys, Some(([0; 16], [1; 16])));
        assert_eq!(e[0].account.as_deref(), Some("abc"));
        assert_eq!((e[1].name.as_str(), e[1].target, e[1].keys), ("Loft", "Ps5_1", None));
        assert_eq!((e[0].backdrop.clone(), e[1].backdrop.as_ref().map(|b| b.look.as_str())), (None, Some("aurora")));
        assert!(decode("[1]").is_none());
    }
}
