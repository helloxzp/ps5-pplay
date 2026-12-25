//! `SessionSummary`: one game, added up from the engine's 1 Hz stats: how long it ran, the
//! average delay, the frames dropped and the likely cause; with the engine's verdict on the link
//! (the worst one when a reconnect measured again). Kept for the console's page until the app
//! quits, as Library.swift's `lastGames` and `verdicts` are.

use playstation::{Fix, Grade, NetCheck, SessionStats};

use crate::tr::{system, tr, trf};

#[derive(Clone, Default)]
pub struct Summary {
    /// Seconds of picture: stats reports with frames on screen.
    seconds: u64,
    frames_dropped: u64,
    /// Of `frames_dropped`, the frames lost on the network; the rest were dropped on this Mac.
    frames_lost_network: u64,
    /// Seconds where the network lost enough data to show.
    lossy_seconds: u64,
    reconnects: u64,
    pub net_check: Option<NetCheck>,
    delay_sum_ms: f64,
    delay_samples: u64,
    /// The engine's counters run for the whole session; one that goes down anyway is kept.
    dropped_before: u64,
    dropped_now: u64,
    lost_before: u64,
    lost_now: u64,
}

/// Loss below this is noise that FEC covers.
const LOSSY_PCT: f32 = 2.0;
/// Shorter games say too little to sum up.
const MINIMUM_SECONDS: u64 = 10;

fn rank(g: Grade) -> u8 {
    match g {
        Grade::Great => 0,
        Grade::Ok => 1,
        Grade::Poor => 2,
    }
}

impl Summary {
    /// No game yet; `Default`, for a static.
    pub const EMPTY: Summary = Summary {
        seconds: 0,
        frames_dropped: 0,
        frames_lost_network: 0,
        lossy_seconds: 0,
        reconnects: 0,
        net_check: None,
        delay_sum_ms: 0.0,
        delay_samples: 0,
        dropped_before: 0,
        dropped_now: 0,
        lost_before: 0,
        lost_now: 0,
    };

    pub fn add(&mut self, s: &SessionStats) {
        if s.fps_presented <= 0.0 {
            return;
        }
        self.seconds += 1;
        if s.rtt_ms.is_finite() && s.rtt_ms > 0.0 {
            self.delay_sum_ms += f64::from(s.rtt_ms);
            self.delay_samples += 1;
        }
        if s.loss_pct >= LOSSY_PCT {
            self.lossy_seconds += 1;
        }
        if s.frames_dropped < self.dropped_now {
            self.dropped_before += self.dropped_now;
        }
        self.dropped_now = s.frames_dropped;
        self.frames_dropped = self.dropped_before + self.dropped_now;
        if s.frames_lost_network < self.lost_now {
            self.lost_before += self.lost_now;
        }
        self.lost_now = s.frames_lost_network;
        self.frames_lost_network = self.lost_before + self.lost_now;
    }

    /// The link dropped and came back (a Picture change restarts without saying so).
    pub fn reconnected(&mut self) {
        self.reconnects += 1;
    }

    pub fn measured(&mut self, check: NetCheck) {
        if self.net_check.as_ref().is_none_or(|old| rank(check.grade) > rank(old.grade)) {
            self.net_check = Some(check);
        }
    }

    pub fn worth_showing(&self) -> bool {
        self.seconds >= MINIMUM_SECONDS
    }

    /// "42 min · 31 ms average delay · 12 frames dropped"
    pub fn line(&self) -> String {
        let mut parts = vec![duration(self.seconds)];
        if self.delay_samples > 0 {
            let ms = (self.delay_sum_ms / self.delay_samples as f64).round() as i64;
            parts.push(trf("%lld ms average delay", &[&ms]));
        }
        parts.push(match self.frames_dropped {
            0 => tr("no frames dropped"),
            1 => tr("1 frame dropped"),
            n => trf("%@ frames dropped", &[&n]),
        });
        if self.reconnects == 1 {
            parts.push(tr("1 reconnect"));
        } else if self.reconnects > 1 {
            parts.push(trf("%lld reconnects", &[&self.reconnects]));
        }
        parts.join(" · ")
    }

    /// [`Self::line`] for a card: how long, the delay, the frames dropped, each with its symbol.
    pub fn figures(&self) -> Vec<(&'static str, String)> {
        let mut figures = vec![("clock", duration(self.seconds))];
        if self.delay_samples > 0 {
            figures.push(("speedometer", format!("{:.0} ms", self.delay_sum_ms / self.delay_samples as f64)));
        }
        figures.push(match self.frames_dropped {
            0 => ("checkmark.circle", tr("no frames dropped")),
            n => ("exclamationmark.triangle", system(&format!("{n} dropped"), &format!("掉 {n} 帧"))),
        });
        figures
    }

    /// Why frames were dropped, when enough were to notice.
    pub fn cause(&self) -> Option<String> {
        let lossy = self.lossy_seconds >= (self.seconds / 20).max(3);
        // At most one dropped frame a minute goes unnoticed.
        let dropping = self.frames_dropped > self.seconds / 60;
        if !(dropping || lossy || self.reconnects > 0) {
            return None;
        }
        if let Some(c) = &self.net_check
            && c.fix != Fix::None
            && c.fix != Fix::UseCable
        {
            return Some(crate::mac::pages::advice(c));
        }
        Some(tr(if lossy {
            "Data was lost on the way, so the network is the likely cause."
        } else if self.reconnects > 0 {
            "The connection dropped, so the network is the likely cause."
        } else if self.frames_lost_network > 0 {
            "Frames were lost on the way, so the network is the likely cause."
        } else {
            "The network kept up, so the frames were dropped on this device."
        }))
    }
}

fn duration(seconds: u64) -> String {
    if seconds < 60 {
        return trf("%lld s", &[&seconds]);
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return trf("%lld min", &[&minutes]);
    }
    if minutes.is_multiple_of(60) { trf("%lld h", &[&(minutes / 60)]) } else { trf("%lld h %lld min", &[&(minutes / 60), &(minutes % 60)]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn second(dropped: u64, loss: f32) -> SessionStats {
        SessionStats { fps_presented: 60.0, rtt_ms: 20.0, loss_pct: loss, frames_dropped: dropped, ..Default::default() }
    }

    #[test]
    fn a_game_adds_up() {
        let mut s = Summary::default();
        for i in 0..120 {
            s.add(&second(i / 10, 0.0));
        }
        // The counter restarts (a new pipeline): what it had is kept.
        s.add(&second(1, 0.0));
        assert_eq!(s.frames_dropped, 11 + 1);
        assert!(s.worth_showing());
        assert!(s.line().starts_with(&duration(121)));
        let figures: Vec<String> = s.figures().into_iter().map(|(_, words)| words).collect();
        assert!(figures[0] == duration(121) && figures[1] == "20 ms" && figures[2].contains("12"), "{figures:?}");
        assert!(s.cause().is_some());
        let quiet = Summary { seconds: 600, ..Default::default() };
        assert!(quiet.cause().is_none());
    }
}
