//! Edit… (`ConsoleEditSheet`): the console's name, address and model, its pairing keys, and its
//! own stream settings. Saved keys show as they are (the person asked, 2026-12-25); others typed
//! replace the pairing, the old moved to a backup, never deleted. A name of the person's own stays through later searches; the
//! address and model are what a search says next time.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use egui::Rect;

use super::Library;
use super::profile::{MAX_MBPS, MIN_MBPS, Profile, STEP_MBPS};
use super::sheet::{self, Fade, Field};
use crate::mac::pages::options::{QUALITIES, quality_title};
use crate::tr::{tr, trf};

pub(super) struct Edit {
    id: String,
    manual: bool,
    name: String,
    address: String,
    ps5: bool,
    regist_key: String,
    rp_key: String,
    /// The keys as saved, to tell an edit from what was there.
    saved_keys: (String, String),
    account: String,
    pub profile: Profile,
    error: Option<String>,
    fade: Fade,
}

impl Edit {
    pub(super) fn new(c: &super::Console) -> Edit {
        let keys = if c.paired { super::consoles::regist(c) } else { None };
        let saved_keys = keys.map_or_else(Default::default, |k| (B64.encode(k.regist_key), B64.encode(k.rp_key)));
        Edit {
            id: c.id.clone(),
            manual: c.is_manual(),
            name: c.name.clone(),
            address: c.address.clone(),
            ps5: c.ps5,
            regist_key: saved_keys.0.clone(),
            rp_key: saved_keys.1.clone(),
            saved_keys,
            account: crate::mac::settings::string(crate::mac::psn::ACCOUNT_ID, ""),
            profile: Profile::load(&c.id),
            error: None,
            fade: Fade::default(),
        }
    }

    /// Typed keys that differ from the saved ones; emptied fields keep the saved ones.
    fn keys_edited(&self) -> bool {
        let typed = (self.regist_key.trim().to_owned(), self.rp_key.trim().to_owned());
        typed != self.saved_keys && typed != (String::new(), String::new())
    }

    fn new_keys(&self) -> Option<([u8; 16], [u8; 16])> {
        let key = |s: &str| B64.decode(s.trim()).ok().and_then(|k| <[u8; 16]>::try_from(k).ok());
        self.keys_edited().then(|| key(&self.regist_key).zip(key(&self.rp_key))).flatten()
    }

    /// Why it can't be saved, or none.
    fn check(&self) -> Option<String> {
        if !super::add::valid(&self.address) {
            return Some(tr("Each number goes up to 255, as in 192.168.1.30."));
        }
        if self.name.trim().is_empty() {
            return Some(tr("Give it a name."));
        }
        if self.keys_edited() && self.new_keys().is_none() {
            return Some(tr("Both keys are needed, each 16 bytes in Base64."));
        }
        if !self.account.trim().is_empty() && B64.decode(self.account.trim()).map_or(true, |a| a.len() != 8) {
            return Some(tr("The account ID is 8 bytes in Base64."));
        }
        None
    }

    /// A pick from one of the stream menus (`fps:60`, `quality:`, `bitrate:0`, `hdr:1`; empty is
    /// Same as Settings).
    pub(super) fn pick(&mut self, id: &str) {
        let Some((what, raw)) = id.split_once(':') else { return };
        let p = &mut self.profile;
        match what {
            "fps" => p.fps = raw.parse().ok(),
            "quality" => p.quality = (!raw.is_empty()).then(|| raw.to_owned()),
            "bitrate" => p.bitrate_mbps = raw.parse().ok(),
            "hdr" => p.hdr = (!raw.is_empty()).then_some(raw == "1"),
            _ => {}
        }
    }
}

/// The rows of a stream menu: id, title, checked.
pub(super) fn menu(what: &str, p: &Profile) -> Vec<(String, String, bool)> {
    let same = tr("Same as Settings");
    let row = |raw: String, title: String, on: bool| (format!("{what}:{raw}"), title, on);
    match what {
        "fps" => vec![row(String::new(), same, p.fps.is_none()), row("60".into(), tr("60 fps"), p.fps == Some(60)), row("30".into(), tr("30 fps"), p.fps == Some(30))],
        "quality" => std::iter::once(row(String::new(), same, p.quality.is_none()))
            .chain(QUALITIES.iter().map(|q| row((*q).into(), quality_title(q), p.quality.as_deref() == Some(q))))
            .collect(),
        "bitrate" => [row(String::new(), same, p.bitrate_mbps.is_none()), row("0".into(), tr("Automatic"), p.bitrate_mbps == Some(0))]
            .into_iter()
            .chain((MIN_MBPS..=MAX_MBPS).step_by(STEP_MBPS as usize).map(|m| row(m.to_string(), trf("%lld Mbps", &[&m]), p.bitrate_mbps == Some(m))))
            .collect(),
        _ => vec![row(String::new(), same, p.hdr.is_none()), row("1".into(), tr("On"), p.hdr == Some(true)), row("0".into(), tr("Off"), p.hdr == Some(false))],
    }
}

/// What a menu shows as chosen.
fn shown(what: &str, p: &Profile) -> String {
    menu(what, p).into_iter().find(|(_, _, on)| *on).map(|(_, t, _)| t).unwrap_or_default()
}

pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(edit) = &mut l.editing else { return };
    let Some(console) = l.consoles.iter().find(|c| c.id == edit.id).cloned() else {
        l.editing = None;
        return;
    };
    let mut save = false;
    let mut choose = None;
    let mut fade = std::mem::take(&mut edit.fade);
    let shown_up = sheet::show(ui, rect, "edit", 500.0, &mut fade, |ui, fade| {
        let closing = fade.closing();
        sheet::title(ui, &trf("Edit %@", &[&console.name]));
        ui.add_space(2.0);
        sheet::how(ui, &format!("{} · {}", console.model(), console.address));
        ui.add_space(20.0);

        sheet::heading(ui, "PlayStation");
        // The gap between columns; the form itself runs top to bottom.
        ui.spacing_mut().item_spacing.x = 16.0;
        // Name and address side by side, so the form fits the window without scrolling.
        ui.columns(2, |cols| {
            sheet::label(&mut cols[0], &tr("Name"));
            let field = Field { text: &mut edit.name, hint: "", size: 14.0, mono: false, centred: false, enabled: !closing };
            if sheet::field(&mut cols[0], "edit.name", field).changed() {
                edit.error = None;
            }
            sheet::label(&mut cols[1], &tr("IP Address"));
            let mut typed = edit.address.clone();
            let field = Field { text: &mut typed, hint: "192.168.1.30", size: 14.0, mono: true, centred: false, enabled: !closing };
            if sheet::field(&mut cols[1], "edit.address", field).changed() {
                edit.address = super::add::cleaned(&typed);
                edit.error = None;
            }
        });
        ui.add_space(10.0);
        sheet::label(ui, &tr("Model"));
        if let Some(i) = sheet::segmented(ui, "edit.model", &["PS5", "PS4"], if edit.ps5 { 0 } else { 1 }, !closing) {
            edit.ps5 = i == 0;
        }
        ui.add_space(20.0);

        // The keys can be saved only for a console a search has found: its id names the file.
        sheet::heading(ui, &tr("Setup"));
        let keys = !closing && !edit.manual;
        for (id, title, text, hint) in [
            ("edit.regist", tr("Registration Key"), &mut edit.regist_key, "rpRegistKey · Base64"),
            ("edit.rp", tr("Remote Play Key"), &mut edit.rp_key, "rpKey · Base64"),
            ("edit.account", tr("PSN Account ID"), &mut edit.account, "psnAccountId · Base64"),
        ] {
            sheet::label(ui, &title);
            let field = Field { text, hint, size: 12.0, mono: true, centred: false, enabled: keys };
            if sheet::field(ui, id, field).changed() {
                edit.error = None;
            }
            ui.add_space(8.0);
        }
        if edit.manual {
            sheet::words(ui, &tr("New keys can be saved once PPlayer has found this PlayStation with a search."), crate::mac::ui::CALLOUT, crate::overlay::theme::secondary());
        }
        ui.add_space(12.0);

        sheet::heading(ui, &tr("Stream"));
        let mut rows = vec![("fps", tr("Frame Rate")), ("quality", tr("Picture")), ("bitrate", tr("Bitrate"))];
        if edit.ps5 {
            rows.push(("hdr", tr("HDR")));
        }
        // Two to a row.
        for pair in rows.chunks(2) {
            ui.columns(2, |cols| {
                for ((what, title), col) in pair.iter().zip(cols.iter_mut()) {
                    if let Some(at) = sheet::picker(col, title, &shown(what, &edit.profile), !closing) {
                        choose = Some((*what, at));
                    }
                }
            });
            ui.add_space(6.0);
        }
        ui.add_space(6.0);
        sheet::message(ui, edit.error.as_deref(), None);
        ui.add_space(14.0);
        let (cancel, go) = sheet::buttons(ui, &tr("Save"), true, false);
        if closing {
        } else if cancel {
            fade.close();
        } else if go {
            match edit.check() {
                Some(problem) => edit.error = Some(problem),
                None => save = true,
            }
        }
    });
    edit.fade = fade;
    if !shown_up {
        l.editing = None;
        return;
    }
    if let Some((what, at)) = choose {
        super::act(super::Act::Choose(what, at));
    }
    if save {
        apply(l, &console);
    }
}

/// Saves the form. New keys first: when they can't be saved, nothing else is either.
fn apply(l: &mut Library, console: &super::Console) {
    let Some(edit) = &mut l.editing else { return };
    let new_keys = edit.new_keys();
    if let Some((regist_key, rp_key)) = new_keys {
        let file = playstation::RegistFile {
            target: Some(if edit.ps5 { "Ps5_1" } else { "Ps4_10" }.to_owned()),
            nickname: Some(console.name.clone()),
            mac: Some(console.id.to_ascii_lowercase()),
            regist_key,
            rp_key,
        };
        // The old keys are moved to a backup, never deleted.
        if file.save(&super::consoles::keys_dir()).is_err() {
            edit.error = Some(tr("Couldn’t save the keys. Nothing was changed."));
            return;
        }
    }
    edit.profile.save(&console.id);
    if !edit.account.trim().is_empty() {
        crate::mac::settings::set_string(crate::mac::psn::ACCOUNT_ID, edit.account.trim());
    }
    edit.fade.close();
    let (name, address, ps5) = (edit.name.trim().to_owned(), edit.address.trim().to_owned(), edit.ps5);
    if let Some(c) = l.consoles.iter_mut().find(|c| c.id == console.id) {
        if c.name != name {
            c.name = name;
            c.renamed = true;
        }
        c.address = address;
        c.ps5 = ps5;
        c.paired = c.paired || new_keys.is_some();
    }
    l.save();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Edit {
        Edit {
            id: "abc".into(),
            manual: false,
            name: "Den".into(),
            address: "192.168.1.5".into(),
            ps5: true,
            regist_key: String::new(),
            rp_key: String::new(),
            saved_keys: Default::default(),
            account: String::new(),
            profile: Profile::default(),
            error: None,
            fade: Fade::default(),
        }
    }

    #[test]
    fn it_checks_what_was_typed() {
        let mut e = form();
        assert!(e.check().is_none());
        e.name = " ".into();
        assert!(e.check().is_some());
        e = form();
        e.regist_key = "AAAAAAAAAAAAAAAAAAAAAA==".into();
        assert!(e.check().is_some(), "one key alone");
        e.rp_key = "AQEBAQEBAQEBAQEBAQEBAQ==".into();
        assert!(e.check().is_none());
        assert_eq!(e.new_keys(), Some(([0; 16], [1; 16])));
        // The saved keys, shown and left alone or cleared, are no edit: the pairing stays.
        e.saved_keys = (e.regist_key.clone(), e.rp_key.clone());
        assert!(e.check().is_none() && e.new_keys().is_none());
        (e.regist_key, e.rp_key) = Default::default();
        assert!(e.check().is_none() && e.new_keys().is_none());
        e.account = "short".into();
        assert!(e.check().is_some());
    }

    #[test]
    fn the_menus_pick_into_the_profile() {
        let mut e = form();
        e.pick("fps:30");
        e.pick("bitrate:0");
        e.pick("hdr:0");
        e.pick("quality:sharp");
        assert_eq!(e.profile, Profile { fps: Some(30), quality: Some("sharp".into()), bitrate_mbps: Some(0), hdr: Some(false), backdrop: None });
        e.pick("fps:");
        assert_eq!(e.profile.fps, None);
        assert_eq!(shown("bitrate", &e.profile), tr("Automatic"));
    }
}
