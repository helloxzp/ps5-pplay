//! Sustained loss on a running stream means a restart one quality level down; `engine::resilience`
//! has the levels and why a step is a restart. Pure state, time passed in.

use std::collections::VecDeque;

const SECOND_US: u64 = 1_000_000;
/// After a stream connects: skip the IDR burst and the console's own rate settling.
const WARMUP_US: u64 = 3 * SECOND_US;
/// Loss over the last 10 s above 2%...
const WINDOW_S: usize = 10;
const MAX_LOSS: f64 = 0.02;
/// ...and above 2% in at least 6 of those seconds, so one burst (a microwave, a neighbour's
/// scan) does not cost a restart. A restart puts the screen out for seconds, the console
/// busy in between; a stall rides out in about as long. 3 of 5 restarted on Wi-Fi stalls of
/// 2 to 3 s (round trips of 500 to 600 ms, 2026-12-16), the link fine before and after.
const BAD_SECONDS: usize = 6;
/// Packets every second of the window must have; fewer and the ratio means nothing (a 1080p
/// stream sends a few thousand a second).
const MIN_PACKETS: u64 = 300;
/// The same rule on video frames given up (reported corrupt, or held back for a missing
/// reference), above 5% of the frames. Packet loss misses a link that delivers every packet but
/// late: on a 5 GHz link (2026-12-13), 30 Mbps asked gave up 40% of the frames, 37.6 fps, with
/// no packet counted lost; 20 Mbps gave up 1%, 58.1 fps. Runs at 30 Mbps on a good day gave up
/// 1 to 2%, with single seconds higher.
const MAX_BAD_FRAMES: f64 = 0.05;
/// Frames every second of the window must have for the frame rule (a 30 fps stream has 30).
const MIN_FRAMES: u64 = 20;

/// What a congestion report brings: packets lost and received, and video frames `(given up,
/// all)`, since the report before.
pub(super) struct Tally {
    pub lost: u64,
    pub received: u64,
    pub frames: (u64, u64),
}

/// One second's counts.
#[derive(Default, Clone, Copy)]
struct Second {
    lost: u64,
    packets: u64,
    bad_frames: u64,
    frames: u64,
}

/// One per stream attempt that has a lower level to go to. Fed every congestion report; says
/// once when to step down.
pub(super) struct LossWatch {
    start_us: u64,
    /// Completed whole seconds since warmup, plus the current one at the back.
    secs: VecDeque<Second>,
    /// Index of the second at the back.
    cur: Option<u64>,
    fired: bool,
}

impl LossWatch {
    /// For a stream that connected at `start_us` (the stream's clock).
    pub(super) fn new(start_us: u64) -> Self {
        Self { start_us, secs: VecDeque::new(), cur: None, fired: false }
    }

    /// Counts since the last report, at `now_us`. True once: time to step down.
    pub(super) fn feed(&mut self, now_us: u64, t: Tally) -> bool {
        if self.fired || now_us < self.start_us + WARMUP_US {
            return false;
        }
        let sec = (now_us - self.start_us - WARMUP_US) / SECOND_US;
        // A second just ended: judge the completed ones before counting into the new one.
        let mut step = false;
        match self.cur {
            Some(c) if sec > c => {
                step = self.judge();
                // Silent seconds count as empty, not as clean: they fail MIN_PACKETS.
                for _ in c..sec {
                    self.secs.push_back(Second::default());
                }
            }
            None => self.secs.push_back(Second::default()),
            _ => {}
        }
        self.cur = Some(sec);
        while self.secs.len() > WINDOW_S + 1 {
            self.secs.pop_front();
        }
        if let Some(b) = self.secs.back_mut() {
            b.lost += t.lost;
            b.packets += t.lost + t.received;
            b.bad_frames += t.frames.0;
            b.frames += t.frames.1;
        }
        self.fired = step;
        step
    }

    /// Over the last `WINDOW_S` seconds; called as a new one starts, before it is pushed.
    fn judge(&self) -> bool {
        if self.secs.len() < WINDOW_S {
            return false;
        }
        let window = || self.secs.iter().rev().take(WINDOW_S);
        sustained(window().map(|s| (s.lost, s.packets)), MAX_LOSS, MIN_PACKETS)
            || sustained(window().map(|s| (s.bad_frames, s.frames)), MAX_BAD_FRAMES, MIN_FRAMES)
    }
}

/// Over seconds of `(bad, all)`: every second has at least `min` in all, more than `max` of the
/// whole window is bad, and so are at least [`BAD_SECONDS`] of the seconds on their own.
fn sustained(secs: impl Iterator<Item = (u64, u64)>, max: f64, min: u64) -> bool {
    let (mut bad, mut all, mut bad_secs, mut full) = (0u64, 0u64, 0usize, true);
    for (b, a) in secs {
        bad += b;
        all += a;
        bad_secs += (a > 0 && b as f64 > a as f64 * max) as usize;
        full &= a >= min;
    }
    full && bad as f64 > all as f64 * max && bad_secs >= BAD_SECONDS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `secs` seconds at 5 reports a second with `loss` (0..1), 1000 packets a second,
    /// and no frame given up of 60 a second. Returns the second it stepped down in.
    fn run(w: &mut LossWatch, from_s: u64, secs: u64, loss: f64) -> Option<u64> {
        run_with(w, from_s, secs, loss, 0)
    }

    /// As [`run`], with no packet lost and `bad` of every report's 12 frames given up.
    fn run_frames(w: &mut LossWatch, from_s: u64, secs: u64, bad: u64) -> Option<u64> {
        run_with(w, from_s, secs, 0.0, bad)
    }

    fn run_with(w: &mut LossWatch, from_s: u64, secs: u64, loss: f64, bad: u64) -> Option<u64> {
        for i in 0..secs * 5 {
            let t = (from_s * 5 + i) * 200_000;
            let lost = (200.0 * loss) as u64;
            if w.feed(t, Tally { lost, received: 200 - lost, frames: (bad, 12) }) {
                return Some(t / SECOND_US);
            }
        }
        None
    }

    #[test]
    fn frames_given_up_without_packet_loss_step_down() {
        let mut w = LossWatch::new(0);
        // 5 of 12 a report: the 40% of the 30 Mbps run on 2026-12-13.
        let at = run_frames(&mut w, 0, 30, 5).expect("steps down");
        assert!((13..=14).contains(&at), "{at}");
    }

    #[test]
    fn a_few_frames_given_up_or_one_bad_second_does_not_step() {
        let mut w = LossWatch::new(0);
        // One frame in two seconds (under 1%), as a good 30 Mbps run.
        for i in 0..300u64 {
            let frames = (u64::from(i % 10 == 0), 12);
            assert!(!w.feed(i * 200_000, Tally { lost: 0, received: 200, frames }), "report {i}");
        }
        // A burst: one second with half the frames given up.
        assert_eq!(run_frames(&mut w, 60, 1, 6), None);
        assert_eq!(run_frames(&mut w, 61, 10, 0), None);
    }

    #[test]
    fn sustained_loss_steps_down_after_the_window() {
        let mut w = LossWatch::new(0);
        let at = run(&mut w, 0, 30, 0.05).expect("steps down");
        // Warmup (3 s) plus a full 10 s window, judged when the next second starts.
        assert!((13..=14).contains(&at), "{at}");
        assert_eq!(run(&mut w, 30, 30, 0.05), None, "fires once");
    }

    /// The Wi-Fi stall of 2026-12-16: three seconds losing 10 to 15% between clean ones.
    #[test]
    fn a_stall_of_a_few_seconds_rides_out() {
        let mut w = LossWatch::new(0);
        assert_eq!(run(&mut w, 0, 20, 0.0), None);
        assert_eq!(run(&mut w, 20, 3, 0.15), None);
        assert_eq!(run(&mut w, 23, 20, 0.0), None);
        // Two of them 5 s apart still don't make six bad seconds in ten.
        assert_eq!(run(&mut w, 43, 2, 0.15), None);
        assert_eq!(run(&mut w, 45, 3, 0.0), None);
        assert_eq!(run(&mut w, 48, 3, 0.15), None);
        assert_eq!(run(&mut w, 51, 20, 0.0), None);
    }

    #[test]
    fn loss_during_warmup_is_ignored() {
        let mut w = LossWatch::new(0);
        assert_eq!(run(&mut w, 0, 3, 0.5), None);
        assert_eq!(run(&mut w, 3, 30, 0.0), None);
    }

    #[test]
    fn one_bad_second_or_loss_just_under_two_percent_does_not_step() {
        let mut w = LossWatch::new(0);
        assert_eq!(run(&mut w, 0, 10, 0.0), None);
        // One second at 20%: the 5 s average is 4%, but only one second was bad.
        assert_eq!(run(&mut w, 10, 1, 0.2), None);
        assert_eq!(run(&mut w, 11, 10, 0.0), None);
        assert_eq!(run(&mut w, 21, 60, 0.015), None);
    }

    #[test]
    fn too_few_packets_never_step() {
        let mut w = LossWatch::new(0);
        for i in 0..200u64 {
            assert!(!w.feed(i * 200_000, Tally { lost: 5, received: 5, frames: (1, 1) }));
        }
    }

    #[test]
    fn a_silent_gap_does_not_count_as_loss_or_as_clean() {
        let mut w = LossWatch::new(0);
        assert_eq!(run(&mut w, 0, 6, 0.05), None, "window not full yet");
        // 10 s with no reports, then loss again: the gap's empty seconds hold the step back
        // until five real seconds of loss are in the window.
        let at = run(&mut w, 16, 20, 0.05).expect("steps down");
        assert!(at >= 16 + 5, "{at}");
    }
}
