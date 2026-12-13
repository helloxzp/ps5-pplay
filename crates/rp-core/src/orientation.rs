//! Pad orientation for the console, fused from gyro and accelerometer.
//!
//! Madgwick's IMU filter plus an input fuzz filter, without an accel re-zero. The console reads
//! this quaternion alongside raw gyro and accel; games that track the pad's pose use it.

const SIN_1_4_PI: f32 = std::f32::consts::FRAC_1_SQRT_2;
const COS_1_4_PI: f32 = std::f32::consts::FRAC_1_SQRT_2;
const WARMUP_SAMPLES: u64 = 30;
const BETA_WARMUP: f32 = 20.0;
const BETA_DEFAULT: f32 = 0.05;
const FUZZ: f32 = 0.0007;
const FUZZ_PREV_WEIGHT: f32 = 0.75;
const FUZZ_PREV_WEIGHT_2X: f32 = 0.6;
/// Longer than this between samples (focus lost, a pad change) and integrating across the gap
/// would give a garbage pose: start over, warmup included.
const MAX_GAP_US: u64 = 250_000;

/// One per stream. Feed it every motion sample in order.
pub(crate) struct Orientation {
    /// w, x, y, z in Madgwick's frame (z up).
    q: [f32; 4],
    last_us: Option<u64>,
    samples: u64,
}

impl Default for Orientation {
    fn default() -> Self {
        // 90° about x: the console's frame has y up, Madgwick's has z up.
        Self { q: [COS_1_4_PI, SIN_1_4_PI, 0.0, 0.0], last_us: None, samples: 0 }
    }
}

impl Orientation {
    /// Gyro in rad/s and accel in g, both in the pad's frame; `now_us` is monotonic. Returns the
    /// pose as `ControllerState::orient` wants it: x, y, z, w.
    pub(crate) fn update(&mut self, g: [f32; 3], a: [f32; 3], now_us: u64) -> [f32; 4] {
        let gap = self.last_us.map(|last| now_us.saturating_sub(last));
        if gap.is_some_and(|g| g > MAX_GAP_US) || self.q.iter().any(|v| !v.is_finite()) {
            *self = Self::default();
        }
        self.samples += 1;
        if let Some(last) = self.last_us.replace(now_us) {
            let dt = now_us.saturating_sub(last) as f32 / 1_000_000.0;
            let beta = if self.samples < WARMUP_SAMPLES { BETA_WARMUP } else { BETA_DEFAULT };
            self.step(g, a, beta, dt);
        }
        self.console_frame()
    }

    fn step(&mut self, [gx, gy, gz]: [f32; 3], [mut ax, mut ay, mut az]: [f32; 3], beta: f32, dt: f32) {
        let [mut q0, mut q1, mut q2, mut q3] = self.q;
        // Rate of change from the gyro.
        let mut d0 = 0.5 * (-q1 * gx - q2 * gy - q3 * gz);
        let mut d1 = 0.5 * (q0 * gx + q2 * gz - q3 * gy);
        let mut d2 = 0.5 * (q0 * gy - q1 * gz + q3 * gx);
        let mut d3 = 0.5 * (q0 * gz + q1 * gy - q2 * gx);

        // Gravity correction, only with a usable accel reading.
        if !(ax == 0.0 && ay == 0.0 && az == 0.0) {
            let n = (ax * ax + ay * ay + az * az).sqrt().recip();
            ax *= n;
            ay *= n;
            az *= n;
            let (q0q0, q1q1, q2q2, q3q3) = (q0 * q0, q1 * q1, q2 * q2, q3 * q3);
            let s0 = 4.0 * q0 * q2q2 + 2.0 * q2 * ax + 4.0 * q0 * q1q1 - 2.0 * q1 * ay;
            let s1 = 4.0 * q1 * q3q3 - 2.0 * q3 * ax + 4.0 * q0q0 * q1 - 2.0 * q0 * ay - 4.0 * q1
                + 8.0 * q1 * q1q1 + 8.0 * q1 * q2q2 + 4.0 * q1 * az;
            let s2 = 4.0 * q0q0 * q2 + 2.0 * q0 * ax + 4.0 * q2 * q3q3 - 2.0 * q3 * ay - 4.0 * q2
                + 8.0 * q2 * q1q1 + 8.0 * q2 * q2q2 + 4.0 * q2 * az;
            let s3 = 4.0 * q1q1 * q3 - 2.0 * q1 * ax + 4.0 * q2q2 * q3 - 2.0 * q2 * ay;
            let norm = s0 * s0 + s1 * s1 + s2 * s2 + s3 * s3;
            // Already exact (or exactly inverted): no step, and no NaN.
            if norm > 0.000001 {
                let n = norm.sqrt().recip();
                d0 -= beta * s0 * n;
                d1 -= beta * s1 * n;
                d2 -= beta * s2 * n;
                d3 -= beta * s3 * n;
            }
        }

        q0 += d0 * dt;
        q1 += d1 * dt;
        q2 += d2 * dt;
        q3 += d3 * dt;
        let n = (q0 * q0 + q1 * q1 + q2 * q2 + q3 * q3).sqrt().recip();
        for (prev, cur) in self.q.iter_mut().zip([q0 * n, q1 * n, q2 * n, q3 * n]) {
            fuzz(cur, prev);
        }
    }

    /// Back from Madgwick's frame: -90° about x. Output order x, y, z, w.
    fn console_frame(&self) -> [f32; 4] {
        let [w, x, y, z] = self.q;
        let (c, s) = (COS_1_4_PI, -SIN_1_4_PI);
        [c * x + s * w, c * y - s * z, c * z + s * y, c * w - s * x]
    }
}

/// The kernel input system's fuzz filter: holds still within half the fuzz, smooths within two.
fn fuzz(cur: f32, prev: &mut f32) {
    let d = (cur - *prev).abs();
    if d < FUZZ / 2.0 {
        return;
    }
    *prev = if d < FUZZ {
        FUZZ_PREV_WEIGHT * *prev + (1.0 - FUZZ_PREV_WEIGHT) * cur
    } else if d < FUZZ * 2.0 {
        FUZZ_PREV_WEIGHT_2X * *prev + (1.0 - FUZZ_PREV_WEIGHT_2X) * cur
    } else {
        cur
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_REST: [f32; 3] = [0.0, 1.0, 0.0];

    fn run(o: &mut Orientation, g: [f32; 3], a: [f32; 3], from_us: u64, samples: u64) -> [f32; 4] {
        let mut out = [0.0; 4];
        for i in 0..samples {
            out = o.update(g, a, from_us + i * 10_000);
        }
        out
    }

    fn close(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < tol)
    }

    #[test]
    fn a_pad_lying_still_reads_as_the_idle_pose() {
        let mut o = Orientation::default();
        let q = run(&mut o, [0.0; 3], AT_REST, 0, 200);
        assert!(close(q, [0.0, 0.0, 0.0, 1.0], 0.01), "{q:?}");
    }

    #[test]
    fn turning_about_the_up_axis_rotates_about_y() {
        let mut o = Orientation::default();
        run(&mut o, [0.0; 3], AT_REST, 0, 50);
        // A quarter turn: π/2 rad/s for one second at 100 Hz.
        let q = run(&mut o, [0.0, std::f32::consts::FRAC_PI_2, 0.0], AT_REST, 500_000, 101);
        let half = std::f32::consts::FRAC_PI_4;
        assert!(close(q, [0.0, half.sin(), 0.0, half.cos()], 0.03), "{q:?}");
    }

    #[test]
    fn a_long_gap_restarts_the_pose_instead_of_integrating_across_it() {
        let mut o = Orientation::default();
        run(&mut o, [0.0; 3], AT_REST, 0, 200);
        // 30 s later the pad is back, now on its side: it should track like a fresh start.
        let on_side = [1.0, 0.0, 0.0];
        let q = run(&mut o, [0.0; 3], on_side, 32_000_000, 30);
        let fresh = run(&mut Orientation::default(), [0.0; 3], on_side, 32_000_000, 30);
        assert!(close(q, fresh, 0.001), "{q:?} vs {fresh:?}");
    }

    #[test]
    fn a_nan_sample_does_not_stick() {
        let mut o = Orientation::default();
        run(&mut o, [0.0; 3], AT_REST, 0, 50);
        o.update([f32::NAN; 3], AT_REST, 500_000);
        let q = run(&mut o, [0.0; 3], AT_REST, 510_000, 40);
        assert!(close(q, [0.0, 0.0, 0.0, 1.0], 0.01), "{q:?}");
    }

    #[test]
    fn a_zero_accel_reading_does_not_poison_the_pose() {
        let mut o = Orientation::default();
        let q = run(&mut o, [0.0; 3], [0.0; 3], 0, 10);
        assert!(q.iter().all(|v| v.is_finite()), "{q:?}");
    }
}
