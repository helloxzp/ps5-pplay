//! Edit… (`ConsoleEditSheet`): the console's name, address and model. A name of the person's
//! own stays through later searches; the address and model are what a search says next time.
//!
//! ponytail: the keys typed by hand and the console's own stream settings aren't carried over;
//! Import brings keys, and Settings › Picture holds for every console.

use egui::Rect;

use super::Library;
use super::sheet::{self, Fade, Field};
use crate::tr::{tr, trf};

pub(super) struct Edit {
    id: String,
    name: String,
    address: String,
    ps5: bool,
    error: Option<String>,
    fade: Fade,
}

impl Edit {
    pub(super) fn new(c: &super::Console) -> Edit {
        Edit { id: c.id.clone(), name: c.name.clone(), address: c.address.clone(), ps5: c.ps5, error: None, fade: Fade::default() }
    }
}

/// Why the form can't be saved, or none.
fn check(name: &str, address: &str) -> Option<String> {
    if !super::add::valid(address) {
        return Some(tr("Each number goes up to 255, as in 192.168.1.30."));
    }
    name.trim().is_empty().then(|| tr("Give it a name."))
}

pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(edit) = &mut l.editing else { return };
    let Some(console) = l.consoles.iter().find(|c| c.id == edit.id).cloned() else {
        l.editing = None;
        return;
    };
    let mut save = false;
    let shown = sheet::show(ui, rect, "edit", 460.0, &mut edit.fade, |ui, fade| {
        let closing = fade.closing();
        sheet::title(ui, &trf("Edit %@", &[&console.name]));
        ui.add_space(2.0);
        sheet::how(ui, &format!("{} · {}", console.model(), console.address));
        ui.add_space(20.0);
        sheet::label(ui, &tr("Name"));
        let field = Field { text: &mut edit.name, hint: "", size: 14.0, mono: false, centred: false, enabled: !closing };
        if sheet::field(ui, "edit.name", field).changed() {
            edit.error = None;
        }
        ui.add_space(12.0);
        sheet::label(ui, &tr("IP Address"));
        let mut typed = edit.address.clone();
        let field = Field { text: &mut typed, hint: "192.168.1.30", size: 14.0, mono: true, centred: false, enabled: !closing };
        if sheet::field(ui, "edit.address", field).changed() {
            edit.address = super::add::cleaned(&typed);
            edit.error = None;
        }
        ui.add_space(12.0);
        sheet::label(ui, &tr("Model"));
        if let Some(i) = sheet::segmented(ui, "edit.model", &["PS5", "PS4"], if edit.ps5 { 0 } else { 1 }, !closing) {
            edit.ps5 = i == 0;
        }
        ui.add_space(10.0);
        sheet::message(ui, edit.error.as_deref(), None);
        ui.add_space(14.0);
        let (cancel, go) = sheet::buttons(ui, &tr("Save"), true, false);
        if closing {
        } else if cancel {
            fade.close();
        } else if go {
            match check(&edit.name, &edit.address) {
                Some(problem) => edit.error = Some(problem),
                None => save = true,
            }
        }
    });
    if !shown {
        l.editing = None;
        return;
    }
    if save && let Some(edit) = &mut l.editing {
        edit.fade.close();
        let (name, address, ps5) = (edit.name.trim().to_owned(), edit.address.trim().to_owned(), edit.ps5);
        if let Some(c) = l.consoles.iter_mut().find(|c| c.id == console.id) {
            if c.name != name {
                c.name = name;
                c.renamed = true;
            }
            c.address = address;
            c.ps5 = ps5;
        }
        l.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_needs_an_address_and_a_name() {
        assert!(check("Den", "192.168.1.5").is_none());
        assert!(check(" ", "192.168.1.5").is_some());
        assert!(check("Den", "192.168.1").is_some());
    }
}
