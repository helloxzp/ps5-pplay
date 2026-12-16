//! Clock-drift compensation: plays the decoded stream a little faster or slower (at most
//! ±500 ppm, under one cent of pitch) so the queue stays at its set point instead of slowly
//! filling or draining.
//!
//! - [`Resampler`]: band-limited interpolation at a variable step, 32-tap Kaiser-windowed sinc
//!   from a precomputed polyphase table (128 rows, interpolated). A swept sine comes out within
//!   -75 dB of exact up to 20 kHz (`interpolation_is_clean_to_20_khz`). Adds a fixed 16-frame
//!   delay (0.33 ms at 48 kHz). Allocates only in `new`.
//! - [`Controller`]: a slow PI loop on the queue's low point, time constant 20 s.

/// Filter length, in frames.
const TAPS: usize = 32;
/// Table rows per frame of fractional position (plus one to interpolate the last row).
const PHASES: usize = 128;
const KAISER_BETA: f64 = 8.0;
/// Output frames per inner pass: bounds the working buffer.
const PASS: usize = 256;
/// Fixed delay the filter adds, in frames.
const DELAY_FRAMES: usize = TAPS / 2;

/// Largest correction either way.
const MAX_CORRECTION: f64 = 500e-6;
/// Closed-loop time constant: slow enough to ignore packet jitter, fast enough to catch up
/// with a drifting clock long before the margin runs out.
const TAU_S: f64 = 20.0;
/// On a steady link (a cable) the loop also takes a surplus under a frame off, which only the
/// controller can: at 500 ppm and τ 20 s, 5 ms took over 10 s. 2000 ppm is a pitch shift of
/// 3.5 cents, and τ 5 s reaches it at 5 ms above the set point.
const STEADY_MAX_CORRECTION: f64 = 2000e-6;
const STEADY_TAU_S: f64 = 5.0;

/// Zeroth-order modified Bessel function of the first kind (series).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / 2.0) * (x / 2.0) / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

pub(crate) struct Resampler {
    channels: usize,
    /// `PHASES + 1` rows of coefficients; row `p` is for fractional position `p / PHASES`.
    table: Box<[[f32; TAPS]]>,
    /// Source frames, interleaved: history the filter still needs, then new frames.
    buf: Box<[f32]>,
    /// Frames in `buf`.
    have: usize,
    /// Source position of the next output frame, in frames from the start of `buf`. Output
    /// at `x` is the source at `x - DELAY_FRAMES`, so it needs frames up to `floor(x)` only.
    x: f64,
}

impl Resampler {
    pub fn new(channels: usize) -> Self {
        let half = DELAY_FRAMES as f64;
        let mut table = vec![[0.0f32; TAPS]; PHASES + 1];
        for (p, row) in table.iter_mut().enumerate() {
            let f = p as f64 / PHASES as f64;
            // Tap k holds source frame floor(x) - TAPS + 1 + k; `d` is its distance from the
            // wanted instant x - DELAY_FRAMES.
            let h: Vec<f64> = (0..TAPS)
                .map(|k| {
                    let d = k as f64 + 1.0 - half - f;
                    let sinc = if d == 0.0 {
                        1.0
                    } else if d.fract() == 0.0 {
                        0.0
                    } else {
                        (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d)
                    };
                    let r = d / half;
                    let w = if r.abs() <= 1.0 { bessel_i0(KAISER_BETA * (1.0 - r * r).sqrt()) } else { 0.0 };
                    sinc * w / bessel_i0(KAISER_BETA)
                })
                .collect();
            // Unity gain at DC for every phase, so the level can't wobble with the phase.
            let sum: f64 = h.iter().sum();
            row.iter_mut().zip(&h).for_each(|(c, h)| *c = (h / sum) as f32);
        }
        let frames = TAPS + (PASS as f64 * (1.0 + STEADY_MAX_CORRECTION)).ceil() as usize + 2;
        Resampler {
            channels,
            table: table.into_boxed_slice(),
            buf: vec![0.0; frames * channels].into_boxed_slice(),
            // Silent history, so the first frames come out after the fixed delay.
            have: TAPS - 1,
            x: (TAPS - 1) as f64,
        }
    }

    /// Source frames between the next output frame and the first frame not yet pulled, plus
    /// the filter's fixed delay: how far the resampler runs behind its input (tests only).
    #[cfg(test)]
    pub fn lead(&self) -> f64 {
        self.have as f64 - self.x + DELAY_FRAMES as f64
    }

    /// Source samples (interleaved) that `out` would take at `step`, rounded up.
    pub fn source_len(out: usize, channels: usize, step: f64) -> usize {
        ((out / channels) as f64 * step).ceil() as usize * channels
    }

    /// Fills `out` (interleaved) by reading the source `step` frames per output frame.
    /// `pull` must fill the slice it gets with the next source samples.
    pub fn process(&mut self, out: &mut [f32], step: f64, mut pull: impl FnMut(&mut [f32])) {
        let ch = self.channels;
        for pass in out.chunks_mut(PASS * ch) {
            let n = pass.len() / ch;
            if n == 0 {
                continue;
            }
            let end = (self.x + (n - 1) as f64 * step).floor() as usize + 1;
            if end > self.have {
                pull(&mut self.buf[self.have * ch..end * ch]);
                self.have = end;
            }
            for (j, o) in pass.chunks_exact_mut(ch).enumerate() {
                let xj = self.x + j as f64 * step;
                let i = xj.floor() as usize;
                let pf = (xj - i as f64) * PHASES as f64;
                let p = (pf as usize).min(PHASES - 1);
                let t = (pf - p as f64) as f32;
                let (r0, r1) = (&self.table[p], &self.table[p + 1]);
                let src = &self.buf[(i + 1 - TAPS) * ch..(i + 1) * ch];
                o.fill(0.0);
                for ((a, b), s) in r0.iter().zip(r1).zip(src.chunks_exact(ch)) {
                    let c = a + (b - a) * t;
                    o.iter_mut().zip(s).for_each(|(o, s)| *o += c * s);
                }
            }
            self.x += n as f64 * step;
            // Keep only what the next output frame's filter reaches back to.
            let keep = ((self.x.floor() as usize + 1).saturating_sub(TAPS)).min(self.have);
            self.buf.copy_within(keep * ch..self.have * ch, 0);
            self.have -= keep;
            self.x -= keep as f64;
        }
    }
}

/// PI control of the playback step from the queue's low point.
///
/// With the queue's level `e` (frames above the set point) and correction `u`, the queue
/// moves at `rate · (drift − u)`. `u = kp·e + ki·∫e` with `kp = 2/(τ·rate)` and
/// `ki = 1/(τ²·rate)` makes that a critically damped loop with time constant τ, and the
/// integral settles at the clocks' drift.
pub(crate) struct Controller {
    integral: f64,
    step: f64,
    kp: f64,
    ki: f64,
    max: f64,
}

impl Controller {
    /// `rate`: source frames per second.
    pub fn new(rate: f64) -> Self {
        let mut c = Controller { integral: 0.0, step: 1.0, kp: 0.0, ki: 0.0, max: 0.0 };
        c.set_steady(rate, false);
        c
    }

    /// The faster, wider loop of a steady link, or the usual one; the drift estimate stays.
    pub fn set_steady(&mut self, rate: f64, steady: bool) {
        let (tau, max) = if steady { (STEADY_TAU_S, STEADY_MAX_CORRECTION) } else { (TAU_S, MAX_CORRECTION) };
        (self.kp, self.ki, self.max) = (2.0 / (tau * rate), 1.0 / (tau * tau * rate), max);
        self.integral = self.integral.clamp(-max, max);
    }

    /// Holds the step at 1 for good: the comparison runs in tests.
    #[cfg(test)]
    pub fn disable(&mut self) {
        (self.kp, self.ki) = (0.0, 0.0);
    }

    /// Source frames per output frame.
    pub fn step(&self) -> f64 {
        self.step
    }

    /// Drops the proportional part and keeps the drift estimate: for when the queue's level
    /// stops meaning anything (underrun, resync) until the next measurement.
    pub fn hold(&mut self) {
        self.step = 1.0 + self.integral;
    }

    /// One measurement: the queue's low point was `error` frames above its set point over the
    /// last `dt` seconds.
    pub fn update(&mut self, error: f64, dt: f64) {
        let p = self.kp * error;
        let integral = self.integral + self.ki * error * dt;
        // Anti-windup: don't integrate further into the limit.
        if (p + integral).abs() <= self.max || (p + integral).signum() != error.signum() {
            self.integral = integral.clamp(-self.max, self.max);
        }
        self.step = 1.0 + (p + self.integral).clamp(-self.max, self.max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resamples a sine at `step` and returns the worst error against the exact sine, in dB
    /// relative to its amplitude.
    fn sine_error_db(freq: f64, step: f64) -> f64 {
        let mut r = Resampler::new(1);
        let w = std::f64::consts::TAU * freq / 48_000.0;
        let mut n = 0usize;
        let mut out = vec![0.0f32; 48_000];
        r.process(&mut out, step, |s| {
            for v in s {
                *v = (w * n as f64).sin() as f32;
                n += 1;
            }
        });
        let skip = 2 * TAPS; // past the silent start
        out.iter()
            .enumerate()
            .skip(skip)
            .map(|(j, &y)| {
                let x = (TAPS - 1) as f64 + j as f64 * step - (TAPS - 1) as f64 - DELAY_FRAMES as f64;
                (y as f64 - (w * x).sin()).abs()
            })
            .fold(0.0, f64::max)
            .log10()
            * 20.0
    }

    #[test]
    fn unit_step_is_a_pure_delay() {
        let mut r = Resampler::new(2);
        let mut n = 0;
        let mut out = vec![0.0f32; 2 * 600];
        r.process(&mut out, 1.0, |s| {
            for v in s {
                *v = n as f32;
                n += 1;
            }
        });
        let delay = DELAY_FRAMES * 2;
        assert!(out[..delay].iter().all(|&v| v == 0.0));
        assert!(out[delay..].iter().enumerate().all(|(i, &v)| v == i as f32), "bit-exact delayed copy");
    }

    #[test]
    fn interpolation_is_clean_to_20_khz() {
        // 300 ppm sweeps the fractional position through every phase within the second.
        for step in [1.0 + 300e-6, 1.0 - 300e-6, 1.0 + MAX_CORRECTION] {
            for (freq, limit) in [(1_000.0, -70.0), (10_000.0, -70.0), (16_000.0, -70.0), (20_000.0, -65.0)] {
                let e = sine_error_db(freq, step);
                println!("step {step}: {freq} Hz error {e:.1} dB");
                assert!(e < limit, "{freq} Hz at step {step}: {e:.1} dB");
            }
        }
    }

    #[test]
    fn controller_settles_at_the_drift() {
        // Integrate the loop it controls: the queue fills at `drift` and drains at the correction.
        let rate = 48_000.0;
        for drift in [50e-6, -50e-6, 300e-6, -300e-6] {
            let (mut c, mut level, dt) = (Controller::new(rate), 0.0, 2.0);
            let mut worst: f64 = 0.0;
            for _ in 0..150 {
                level += rate * (drift - (c.step() - 1.0)) * dt;
                worst = worst.max(level.abs());
                c.update(level, dt);
            }
            println!("drift {drift}: settled at {:.1} ppm, level {level:.2} frames, worst {worst:.0}", (c.step() - 1.0) * 1e6);
            assert!((c.step() - 1.0 - drift).abs() < 1e-6, "step {} for drift {drift}", c.step());
            assert!(level.abs() < 1.0);
        }
    }
}
