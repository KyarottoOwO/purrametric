use std::f64::consts::PI;

/// Filter length in samples of the slower of the two rates.
const TAPS_AT_LOWER_RATE: usize = 64;
/// About 80 dB of stop-band rejection.
pub(crate) const KAISER_BETA: f64 = 7.86;
const LANES: usize = 8;

/// Changes the sample rate by a fixed ratio. A result is there as soon as the last sample it
/// depends on has been fed, so nothing but the filter's own delay is added.
pub struct Resampler {
    up: usize,
    down: usize,
    taps_per_phase: usize,
    /// `up` rows of `taps_per_phase` coefficients, oldest input first.
    taps: Box<[f32]>,
    /// Every sample is stored twice, `taps_per_phase` apart, so each window is contiguous.
    history: Box<[f32]>,
    newest: usize,
    phase: usize,
    delay_seconds: f64,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        let divisor = gcd(from as usize, to as usize);
        let (up, down) = (to as usize / divisor, from as usize / divisor);
        if up == down {
            return Resampler::with_taps(up, down, vec![1.0], 0.0);
        }
        let (from, lower_rate) = (f64::from(from), f64::from(from.min(to)));
        let taps_per_phase = (TAPS_AT_LOWER_RATE as f64 * from / lower_rate).ceil() as usize;
        let taps_per_phase = taps_per_phase.next_multiple_of(LANES);
        let filter_rate = from * up as f64;
        let prototype = low_pass(up * taps_per_phase, lower_rate / filter_rate, up as f64);
        let taps = (0..up)
            .flat_map(|phase| (0..taps_per_phase).rev().map(move |k| phase + k * up))
            .map(|index| prototype[index] as f32)
            .collect();
        let delay_seconds = (prototype.len() - 1) as f64 / 2.0 / filter_rate;
        Resampler::with_taps(up, down, taps, delay_seconds)
    }

    fn with_taps(up: usize, down: usize, taps: Vec<f32>, delay_seconds: f64) -> Resampler {
        let taps_per_phase = taps.len() / up;
        Resampler {
            up,
            down,
            taps_per_phase,
            taps: taps.into_boxed_slice(),
            history: vec![0.0; 2 * taps_per_phase].into_boxed_slice(),
            newest: 0,
            phase: up,
            delay_seconds,
        }
    }

    pub fn delay_seconds(&self) -> f64 {
        self.delay_seconds
    }

    /// Results per input sample, as a reduced fraction.
    pub fn ratio(&self) -> (usize, usize) {
        (self.up, self.down)
    }

    /// Every result of the previous sample has to be pulled before the next one is fed.
    pub fn feed(&mut self, sample: f32) {
        debug_assert!(self.phase >= self.up);
        self.phase -= self.up;
        self.newest = (self.newest + 1) % self.taps_per_phase;
        self.history[self.newest] = sample;
        self.history[self.newest + self.taps_per_phase] = sample;
    }

    pub fn pull(&mut self) -> Option<f32> {
        if self.phase >= self.up {
            return None;
        }
        let taps = &self.taps[self.phase * self.taps_per_phase..][..self.taps_per_phase];
        let window = &self.history[self.newest + 1..][..self.taps_per_phase];
        self.phase += self.down;
        Some(dot(taps, window))
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.newest = 0;
        self.phase = self.up;
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a_lanes, a_rest) = a.as_chunks::<LANES>();
    let (b_lanes, b_rest) = b.as_chunks::<LANES>();
    let mut sums = [0.0; LANES];
    for (x, y) in a_lanes.iter().zip(b_lanes) {
        for lane in 0..LANES {
            sums[lane] += x[lane] * y[lane];
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum();
    sums.iter().sum::<f32>() + rest
}

/// Kaiser-windowed sinc. `cutoff` is the full width of the pass band in cycles per sample.
fn low_pass(len: usize, cutoff: f64, gain: f64) -> Vec<f64> {
    let center = (len - 1) as f64 / 2.0;
    let window_peak = bessel_i0(KAISER_BETA);
    (0..len)
        .map(|i| {
            let offset = i as f64 - center;
            let x = PI * cutoff * offset;
            let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
            let edge = offset / (center + 1.0);
            let window = bessel_i0(KAISER_BETA * (1.0 - edge * edge).sqrt()) / window_peak;
            gain * cutoff * sinc * window
        })
        .collect()
}

/// The modified Bessel function of the first kind and order zero, by its power series.
pub(crate) fn bessel_i0(x: f64) -> f64 {
    let quarter_square = x * x / 4.0;
    let (mut term, mut sum, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-17 {
        term *= quarter_square / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}
