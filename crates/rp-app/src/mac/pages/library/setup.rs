//! Set Up… (`PairingSheet`): signs in to PlayStation Network first if needed, then takes the
//! 8-digit code from the TV and registers this Mac with the console. The keys are saved as
//! `rp` saves them; one already there for the console is moved to a backup, never overwritten.
//!
//! ponytail: setup through the account (no code from the TV) isn't carried over: the library
//! doesn't list the account's consoles yet. The code always works.

use egui::Rect;

use super::sheet::{self, Fade, Field};
use super::{Library, State};
use crate::tr::{tr, trf};

pub(super) struct Setup {
    pub id: String,
    code: String,
    pub pairing: bool,
    pub error: Option<String>,
    pub fade: Fade,
}

impl Setup {
    pub(super) fn new(id: String) -> Setup {
        Setup { id, code: String::new(), pairing: false, error: None, fade: Fade::default() }
    }
}

/// Eight digits shown as two groups of four, as the console shows them.
fn shown(code: &str) -> String {
    if code.len() > 4 { format!("{} {}", &code[..4], &code[4..]) } else { code.to_owned() }
}

fn digits(typed: &str) -> String {
    typed.chars().filter(char::is_ascii_digit).take(8).collect()
}

pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, l: &mut Library) {
    let Some(setup) = &mut l.setting_up else { return };
    let Some(console) = l.consoles.iter().find(|c| c.id == setup.id).cloned() else {
        l.setting_up = None;
        return;
    };
    let signed_in = crate::mac::psn::account_shown().is_some();
    let mut ask = None;
    let shown_up = sheet::show(ui, rect, "setup", 460.0, &mut setup.fade, |ui, fade| {
        let closing = fade.closing();
        sheet::title(ui, &trf("Set Up %@", &[&console.name]));
        ui.add_space(6.0);
        if !signed_in {
            sheet::how(
                ui,
                &trf(
                    "Step 1 of 2. Sign in to PlayStation Network so your PlayStation knows this %@ is yours. Your password goes to Sony, not to PPlayer. Then you’ll type a code from your TV, so stay near the console.",
                    &[&"Mac"],
                ),
            );
            ui.add_space(20.0);
            let (cancel, go) = sheet::buttons(ui, &tr("Sign In"), true, false);
            if closing {
            } else if cancel {
                fade.close();
            } else if go {
                ask = Some(super::Act::SignIn);
            }
            return;
        }
        // The code screen is in the console's own menus: a console at rest is woken first.
        let wake = if console.state == State::Resting { trf("Turn on %@ first. ", &[&console.name]) } else { String::new() };
        let how = if console.ps5 {
            tr("On your PlayStation 5, go to Settings ›\u{00A0}System ›\u{00A0}Remote Play ›\u{00A0}Pair Device (Link Device on older system software). Type the 8-digit code you see on your TV.")
        } else {
            tr("On your PlayStation 4, go to Settings ›\u{00A0}Remote Play Connection Settings ›\u{00A0}Add Device. Type the 8-digit code you see on your TV.")
        };
        sheet::how(ui, &(wake + &how));
        ui.add_space(20.0);
        let mut typed = shown(&setup.code);
        let field = Field { text: &mut typed, hint: "0000 0000", size: 28.0, mono: true, centred: true, enabled: !setup.pairing };
        let response = sheet::field(ui, "setup.code", field);
        if !response.has_focus() && !setup.pairing && !closing {
            response.request_focus();
        }
        if response.changed() {
            setup.code = digits(&typed);
            setup.error = None;
        }
        ui.add_space(8.0);
        sheet::message(ui, setup.error.as_deref(), None);
        ui.add_space(4.0);
        if sheet::link(ui, &tr("Use a different PlayStation Network account"), !setup.pairing && !closing) {
            crate::mac::psn::sign_out();
            setup.error = None;
        }
        ui.add_space(16.0);
        let (cancel, go) = sheet::buttons(ui, &tr("Set Up"), setup.code.len() == 8, setup.pairing);
        if closing {
        } else if cancel {
            fade.close();
        } else if go {
            setup.pairing = true;
            setup.error = None;
            ask = Some(super::Act::Pair(console.id.clone(), console.address.clone(), setup.code.clone()));
        }
    });
    if !shown_up {
        l.setting_up = None;
    }
    if let Some(a) = ask {
        super::act(a);
    }
}

/// Registers with the console at `address` with `code`, off the main thread; the keys saved
/// as `rp` saves them. The words to show when it didn't work.
pub(super) fn pair(address: &str, code: &str) -> Result<(), String> {
    let account = crate::mac::settings::string(crate::mac::psn::ACCOUNT_ID, "");
    if account.is_empty() {
        return Err(tr("Sign in to PlayStation Network first."));
    }
    let (Ok(ip), Ok(pin)) = (address.parse(), code.parse::<u32>()) else {
        return Err(tr("That code didn’t match. Check the TV and try again."));
    };
    use rp_playstation::PairError as E;
    let p = rp_playstation::pair(ip, pin, &account).map_err(|e| match e {
        E::Unreachable => trf("Your PlayStation didn’t answer. Make sure it’s on and on the same network as this %@.", &[&"Mac"]),
        E::PinScreenNotOpen => tr("The code screen on your PlayStation closed. Open it again and type the new code."),
        E::WrongPin => tr("That code didn’t match. Check the TV and try again."),
        E::Timeout => tr("Your PlayStation stopped answering partway through. Try again."),
        E::Other(_) => tr("Setup didn’t finish. Try again with a new code. If it keeps failing, restart your PlayStation."),
    })?;
    let file = rp_playstation::RegistFile {
        target: Some(format!("{:?}", p.target)),
        nickname: Some(p.nickname),
        mac: Some(rp_playstation::hex(&p.mac)),
        regist_key: p.regist_key,
        rp_key: p.rp_key,
    };
    file.save(&super::consoles::keys_dir())
        .map(drop)
        .map_err(|_| tr("Setup didn’t finish. Try again with a new code. If it keeps failing, restart your PlayStation."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_is_eight_digits_in_two_fours() {
        assert_eq!(digits("1234 5678 9"), "12345678");
        assert_eq!(shown("12345678"), "1234 5678");
        assert_eq!(shown("123"), "123");
    }
}
