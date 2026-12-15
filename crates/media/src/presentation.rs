//! Link scheduling uses decoded arrivals. Display diagnostics use the compositor's clock.
//! Both use seconds, but they must never be subtracted from each other.

/// Source cadence of Remote Play (30 or 60 fps). Measure several intervals together:
/// a single late frame followed by a burst should not switch the stream to 30 fps.
#[derive(Debug, Default)]
pub(crate) struct SourceCadence {
    start: Option<f64>,
    last: f64,
    intervals: u8,
    slow: bool,
}

impl SourceCadence {
    pub(crate) fn observe(&mut self, at: f64) {
        if !at.is_finite() || self.start.is_some() && at <= self.last {
            return;
        }
        if at - self.last > 0.1 {
            *self = Self::default();
        }
        self.last = at;
        let Some(start) = self.start else {
            self.start = Some(at);
            return;
        };
        self.intervals += 1;
        if self.intervals == 8 {
            let gap = (at - start) / 8.0;
            // Hysteresis between the two rates. Switch back quickly after a slow section.
            if gap < 0.022 {
                self.slow = false;
            } else if (0.028..=0.040).contains(&gap) {
                self.slow = true;
            }
            self.intervals = 0;
            self.start = Some(at);
        }
    }

    pub(crate) fn period(&self) -> f64 {
        if self.slow { 1.0 / 30.0 } else { 1.0 / 60.0 }
    }
}

/// Measured rates in whole fps over completed one-second windows of video presentation.
/// Zero windows means the compositor has not supplied enough timestamps yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayRate {
    pub current: u32,
    pub min: u32,
    pub max: u32,
    pub windows: u64,
}

#[cfg(any(target_vendor = "apple", test))]
#[derive(Default)]
pub(crate) struct DisplayMeter {
    start: Option<f64>,
    last: f64,
    intervals: u32,
    pub(crate) rate: DisplayRate,
}

#[cfg(any(target_vendor = "apple", test))]
impl DisplayMeter {
    pub(crate) fn shown(&mut self, at: f64) {
        if !at.is_finite() || at <= self.last {
            return;
        }
        // Do not combine samples on opposite sides of a suspended display link.
        let gap = at - self.last;
        self.last = at;
        if gap > 0.5 || self.start.is_none() {
            self.start = Some(at);
            self.intervals = 0;
            return;
        }
        let elapsed = at - self.start.unwrap();
        self.intervals += 1;
        if elapsed >= 1.0 {
            let fps = (f64::from(self.intervals) / elapsed).round() as u32;
            let r = &mut self.rate;
            r.current = fps;
            r.min = if r.windows == 0 { fps } else { r.min.min(fps) };
            r.max = r.max.max(fps);
            r.windows += 1;
            self.start = Some(at);
            self.intervals = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_windows_ignore_duplicates_and_restart_after_sleep() {
        let mut meter = DisplayMeter::default();
        for (start, hz) in [(1.0, 60), (5.0, 30), (8.0, 120)] {
            for n in 0..=hz {
                let t = start + f64::from(n) / f64::from(hz);
                meter.shown(t);
                meter.shown(t);
                meter.shown(t - 0.002);
                meter.shown(f64::NAN);
            }
        }
        assert_eq!(
            meter.rate,
            DisplayRate {
                current: 120,
                min: 30,
                max: 120,
                windows: 3
            }
        );
    }

    #[test]
    fn source_recovers_after_rate_change_and_stall() {
        let mut src = SourceCadence::default();
        let mut t = 1.0;
        src.observe(t);
        for hz in [30., 60., 30.] {
            for _ in 0..8 {
                t += 1.0 / hz;
                src.observe(t);
            }
            assert_eq!(src.period(), 1.0 / hz);
        }
        src.observe(t + 0.5);
        assert_eq!(src.period(), 1.0 / 60.0);
    }
}
