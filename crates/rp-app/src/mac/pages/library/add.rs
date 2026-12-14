//! Add PlayStation (`AddConsoleSheet`): a sheet over the library that takes an IP address and
//! asks that address whether a console is there.
//! A console added that isn't set up yet goes on to setup (`PairingSheet`).

use egui::Rect;

use super::Library;
use super::sheet::{self, Fade, Field};
use crate::tr::{tr, trf};

#[derive(Default)]
pub(super) struct Add {
    address: String,
    searching: bool,
    error: Option<String>,
    fade: Fade,
}

fn parts(address: &str) -> Vec<&str> {
    address.trim().split('.').collect()
}

pub(super) fn valid(address: &str) -> bool {
    let p = parts(address);
    p.len() == 4 && p.iter().all(|s| s.parse::<u8>().is_ok())
}

/// Still on its way to an address: no part over 255, no more than four parts.
fn can_become_valid(address: &str) -> bool {
    let p = parts(address);
    p.len() <= 4 && p.iter().all(|s| s.is_empty() || s.parse::<u8>().is_ok())
}

/// Digits and dots only, as typed; some keyboards type a comma for the dot.
pub(super) fn cleaned(typed: &str) -> String {
    typed.replace(',', ".").chars().filter(|c| c.is_ascii_digit() || *c == '.').take(15).collect()
}

/// The sheet over `rect`, while one is open. What it asks for runs after the frame.
pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(add) = &mut l.adding else { return };
    let mut probe = None;
    let shown = sheet::show(ui, rect, "add", 440.0, &mut add.fade, |ui, fade| {
        let closing = fade.closing();
        sheet::title(ui, &tr("Add PlayStation"));
        ui.add_space(6.0);
        sheet::how(ui, &tr("Type its IP address. On the PlayStation, it’s under Settings ›\u{00A0}Network ›\u{00A0}Connection Status."));
        ui.add_space(20.0);
        let mut typed = add.address.clone();
        let field = Field { text: &mut typed, hint: "192.168.1.30", size: 17.0, mono: true, centred: true, enabled: !add.searching };
        let response = sheet::field(ui, "add.address", field);
        if !response.has_focus() && !add.searching && !closing {
            response.request_focus();
        }
        if response.changed() {
            add.address = cleaned(&typed);
            add.error = None;
        }
        ui.add_space(8.0);
        let note = if add.searching {
            Some(tr("Looking for it…"))
        } else if !can_become_valid(&add.address) {
            Some(tr("Each number goes up to 255, as in 192.168.1.30."))
        } else {
            None
        };
        sheet::message(ui, add.error.as_deref(), note.as_deref());
        ui.add_space(14.0);
        let (cancel, go) = sheet::buttons(ui, &tr("Add"), valid(&add.address), add.searching);
        if closing {
        } else if cancel {
            fade.close();
        } else if go {
            add.searching = true;
            add.error = None;
            probe = Some(add.address.trim().to_owned());
        }
    });
    if !shown {
        l.adding = None;
        // The console just added and not set up yet: its setup comes next.
        if let Some(id) = l.set_up_after_add.take() {
            l.setting_up = Some(super::setup::Setup::new(id));
        }
    }
    if let Some(address) = probe {
        super::act(super::Act::Probe(address));
    }
}

/// What the address answered: the console, or the line to show.
pub(super) fn answered(l: &mut Library, address: &str, found: Option<super::Console>, denied: bool) {
    let Some(add) = &mut l.adding else { return };
    let Some(found) = found else {
        add.searching = false;
        add.error = Some(if denied {
            local_network_off()
        } else {
            trf("No console answered at %@. Check the number and try again.", &[&address])
        });
        return;
    };
    add.fade.close();
    l.consoles = super::consoles::merge(std::slice::from_ref(&found), &l.consoles, &[], &[]);
    let added = l.consoles.iter().find(|c| c.id == found.id || c.address == found.address);
    l.set_up_after_add = added.filter(|c| !c.paired).map(|c| c.id.clone());
    l.selection = added.map(|c| c.id.clone()).or(l.selection.take());
    // Added from the first-launch page: the library has a console now, so searching starts.
    if l.welcome {
        l.welcome = false;
        crate::mac::settings::set_bool(crate::mac::settings::LIBRARY_WELCOMED, true);
    }
    l.save();
}

/// `EngineError.localNetworkOff`.
pub(super) fn local_network_off() -> String {
    let privacy = tr("System Settings ›\u{00A0}Privacy & Security");
    trf(
        "Local Network is turned off for PPlayer, so it can’t reach your PlayStation. Turn it on in %@ ›\u{00A0}Local Network.",
        &[&privacy],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_four_numbers_up_to_255() {
        assert!(valid("192.168.1.30"));
        assert!(!valid("192.168.1"));
        assert!(!valid("192.168.1.256"));
        assert!(can_become_valid("192.168."));
        assert!(!can_become_valid("300."));
        assert!(!can_become_valid("1.2.3.4.5"));
        assert_eq!(cleaned("192,168.a1.30 "), "192.168.1.30");
    }
}
