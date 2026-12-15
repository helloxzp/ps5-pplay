//! The consoles the library shows (Library.swift, `Console` and `KnownConsoles` in Models.swift):
//! the list kept between launches, what a search on this network answers, and how the two fold
//! together. The same stored form as the SwiftUI app, so either reads the other's list.
//!
//! ponytail: consoles known only from the PlayStation Network account (`psn-` ids, Play Over the
//! Internet) aren't carried over yet: the account's sign-in isn't.

use serde::{Deserialize, Serialize};

use crate::tr::{tr, trf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Didn't answer.
    Unreachable,
    /// In rest mode.
    Resting,
    Ready,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Console {
    pub id: String,
    pub name: String,
    pub ps5: bool,
    pub address: String,
    pub firmware: String,
    pub state: State,
    /// The game it is playing.
    pub running_app: Option<String>,
    pub paired: bool,
    /// The person named it (Edit); a search doesn't rename it.
    pub renamed: bool,
}

impl Console {
    /// Added by address: this id until discovery tells its own.
    pub fn is_manual(&self) -> bool {
        self.id.starts_with("manual-")
    }

    pub fn model(&self) -> &'static str {
        if self.ps5 { "PS5" } else { "PS4" }
    }

    /// `Console.statusLine`.
    pub fn status_line(&self) -> String {
        match self.state {
            State::Unreachable => tr("Offline"),
            State::Resting => tr(if self.paired { "Asleep" } else { "Asleep · Needs setup" }),
            State::Ready if !self.paired => tr("Needs setup"),
            State::Ready => match &self.running_app {
                Some(app) => trf("Playing %@", &[app]),
                None => tr("Ready to play"),
            },
        }
    }

    /// `Console.stateSymbol`.
    pub fn state_symbol(&self) -> &'static str {
        match self.state {
            State::Unreachable => "wifi.slash",
            State::Resting => "moon.fill",
            State::Ready if self.running_app.is_none() => "power",
            State::Ready => "play.fill",
        }
    }
}

/// `KnownConsoles.Entry`.
#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    firmware: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paired: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    renamed: Option<bool>,
}

/// `KnownConsoles.decode`: offline until they answer; an entry it can't read is skipped, and
/// unreadable data gives an empty list.
pub fn decode(data: Option<&[u8]>) -> Vec<Console> {
    let Some(rows) = data.and_then(|d| serde_json::from_slice::<Vec<serde_json::Value>>(d).ok()) else { return Vec::new() };
    let mut out: Vec<Console> = Vec::new();
    for e in rows.into_iter().filter_map(|r| serde_json::from_value::<Entry>(r).ok()) {
        if out.iter().any(|c| c.id == e.id) {
            continue;
        }
        out.push(Console {
            id: e.id,
            name: e.name.unwrap_or_else(|| "PlayStation".into()),
            ps5: e.model.as_deref() != Some("PS4"),
            address: e.address,
            firmware: e.firmware.unwrap_or_default(),
            state: State::Unreachable,
            running_app: None,
            paired: e.paired.unwrap_or(false),
            renamed: e.renamed.unwrap_or(false),
        });
    }
    out
}

/// `KnownConsoles.encode`.
pub fn encode(consoles: &[Console]) -> Vec<u8> {
    let entries: Vec<Entry> = consoles
        .iter()
        .map(|c| Entry {
            id: c.id.clone(),
            address: c.address.clone(),
            name: Some(c.name.clone()),
            model: Some(c.model().into()),
            firmware: Some(c.firmware.clone()),
            paired: Some(c.paired),
            renamed: c.renamed.then_some(true),
        })
        .collect();
    serde_json::to_vec(&entries).unwrap_or_default()
}

/// `Pairing.keysDirectory`: where pairing keys live on the Mac, `rp`'s own.
/// `LocalNetworkAccess.isDenied`: Local Network is off for this app in Privacy & Security, so
/// every search comes back empty. There is no API that says so (Apple TN3179); the SwiftUI app
/// watches a Bonjour browser for "policy denied". Here: macOS refuses a broadcast at once with
/// "no route to host" when access is off, and sends it when it is on (measured 2026-12-13: the
/// subnet's own broadcast address and the internet stay open either way, so they say nothing).
pub fn local_network_denied() -> bool {
    let Ok(socket) = std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)) else { return false };
    if socket.set_broadcast(true).is_err() {
        return false;
    }
    // Port 9 is discard: nothing on the network acts on it.
    let sent = socket.send_to(&[0], (std::net::Ipv4Addr::BROADCAST, 9));
    sent.is_err_and(|e| e.raw_os_error() == Some(libc_ehostunreach()))
}

/// `EHOSTUNREACH` on Apple platforms.
const fn libc_ehostunreach() -> i32 {
    65
}

pub fn keys_dir() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".config/rp")
}

/// The pairing kept for `console` (`RegistKeys.load`).
pub fn regist(console: &Console) -> Option<rp_playstation::RegistFile> {
    let host_id = (!console.is_manual()).then_some(console.id.as_str());
    rp_playstation::RegistFile::find(&keys_dir(), host_id, &console.name)
}

/// `LANEngine.remember`: a discovery reply as a console; set up once its keys are saved.
fn from_host(h: &rp_playstation::proto::discovery::Host) -> Console {
    let mut c = Console {
        id: h.host_id.clone().unwrap_or_else(|| h.addr.to_string()),
        name: h.host_name.clone().unwrap_or_else(|| "PlayStation".into()),
        ps5: h.console() == rp_playstation::proto::discovery::Console::Ps5,
        address: h.addr.to_string(),
        firmware: h.system_version.clone().unwrap_or_default(),
        state: if h.state == rp_playstation::proto::discovery::HostState::Standby { State::Resting } else { State::Ready },
        running_app: h.running_app_name.clone(),
        paired: false,
        renamed: false,
    };
    c.paired = rp_playstation::RegistFile::find(&keys_dir(), h.host_id.as_deref(), &c.name).is_some();
    c
}

/// `performScan`, blocking about 2 s: a broadcast, and each remembered address asked at the same
/// time (a console added by number may not answer a broadcast). What answered and whether the
/// broadcast went out: if it failed, nothing is known of the consoles that stayed silent.
pub fn search(addresses: &[String]) -> (Vec<Console>, bool) {
    use rp_playstation::proto::discovery;
    let wait = std::time::Duration::from_secs(2);
    let probes: Vec<_> = addresses
        .iter()
        .filter_map(|a| a.parse().ok())
        .map(|ip| std::thread::spawn(move || discovery::discover(Some(ip), wait).ok().and_then(|h| h.first().map(from_host))))
        .collect();
    let broadcast = discovery::discover(None, wait).map(|hosts| hosts.iter().map(from_host).collect::<Vec<_>>());
    let ok = broadcast.is_ok();
    let mut found = broadcast.unwrap_or_default();
    for probed in probes.into_iter().filter_map(|p| p.join().ok().flatten()) {
        if !found.iter().any(|f| same(f, &probed)) {
            found.push(probed);
        }
    }
    (found, ok)
}

/// `LANEngine.probe`, blocking up to 2 s: the console at `address`, if one answers there.
pub fn probe(address: &str) -> Option<Console> {
    let ip = address.parse().ok()?;
    rp_playstation::proto::discovery::discover(Some(ip), std::time::Duration::from_secs(2)).ok()?.first().map(from_host)
}

/// `KnownConsoles.same`: the same id, or a manual entry at the same address.
fn same(a: &Console, b: &Console) -> bool {
    a.id == b.id || (a.address == b.address && (a.is_manual() || b.is_manual()))
}

/// `KnownConsoles.merge`: what answered folded into `list` in place. `asked` is the list as the
/// search began: of those, the ones that didn't answer go offline, and an answer from one
/// removed since is dropped. `live` consoles have a session open, so the stream knows better.
pub fn merge(found: &[Console], list: &[Console], asked: &[Console], live: &[String]) -> Vec<Console> {
    let removed: Vec<&Console> = asked.iter().filter(|a| !list.iter().any(|c| same(c, a))).collect();
    let mut out = list.to_vec();
    for fresh in found {
        if removed.iter().any(|r| same(r, fresh)) {
            continue;
        }
        let by_id = out.iter().position(|c| c.id == fresh.id);
        let by_address = out.iter().position(|c| c.id != fresh.id && same(c, fresh));
        let Some(i) = by_id.or(by_address) else {
            out.push(fresh.clone());
            continue;
        };
        out[i] = combined(&out[i], fresh, live.contains(&out[i].id));
        if by_id.is_some()
            && let Some(j) = by_address
            && out[j].is_manual()
        {
            out.remove(j);
        }
    }
    for c in &mut out {
        if asked.iter().any(|a| a.id == c.id) && !live.contains(&c.id) && !found.iter().any(|f| same(f, c)) {
            c.state = State::Unreachable;
            c.running_app = None;
        }
    }
    out
}

/// The fresh answer, keeping what only this Mac knows (setup, a name of the person's). A
/// session waking the console isn't put back to sleep by an answer from before it woke.
fn combined(old: &Console, fresh: &Console, live: bool) -> Console {
    let mut c = Console {
        id: if fresh.is_manual() && !old.is_manual() { old.id.clone() } else { fresh.id.clone() },
        name: if old.renamed { old.name.clone() } else { fresh.name.clone() },
        paired: fresh.paired || old.paired,
        renamed: old.renamed,
        ..fresh.clone()
    };
    if live && old.state == State::Ready && c.state == State::Resting {
        c.state = State::Ready;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(id: &str, address: &str, state: State) -> Console {
        Console {
            id: id.into(),
            name: "PS5-123".into(),
            ps5: true,
            address: address.into(),
            firmware: String::new(),
            state,
            running_app: None,
            paired: false,
            renamed: false,
        }
    }

    #[test]
    fn the_stored_list_reads_back_and_skips_what_it_cannot_read() {
        let stored = br#"[{"id":"abc","address":"192.168.1.5","name":"Den","model":"PS5","paired":true},{"oops":1},{"id":"abc","address":"x"}]"#;
        let list = decode(Some(stored));
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].name.as_str(), list[0].paired, list[0].state), ("Den", true, State::Unreachable));
        assert_eq!(decode(Some(&encode(&list))), list);
        assert!(decode(Some(b"not json")).is_empty());
    }

    #[test]
    fn an_answer_updates_its_console_takes_over_a_manual_entry_and_the_silent_go_offline() {
        let mut den = console("abc", "192.168.1.5", State::Unreachable);
        den.paired = true;
        den.renamed = true;
        den.name = "Den".into();
        let manual = console("manual-192.168.1.9", "192.168.1.9", State::Unreachable);
        let gone = console("old", "192.168.1.7", State::Ready);
        let list = vec![den.clone(), manual.clone(), gone.clone()];
        let found = vec![console("abc", "192.168.1.6", State::Ready), console("xyz", "192.168.1.9", State::Resting)];
        let out = merge(&found, &list, &list, &[]);
        // Den: the new address and state, its own name and setup kept.
        assert_eq!((out[0].address.as_str(), out[0].state, out[0].name.as_str(), out[0].paired), ("192.168.1.6", State::Ready, "Den", true));
        // The manual entry took the console's own id.
        assert_eq!(out[1].id, "xyz");
        // Silent: offline.
        assert_eq!(out[2].state, State::Unreachable);
        assert_eq!(out.len(), 3);
    }
}
