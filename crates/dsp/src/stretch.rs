use std::f64::consts::PI;

use crate::resample::{KAISER_BETA, bessel_i0, dot};

const TAPS: usize = 32;
/// Weights in between are interpolated, which stays 90 dB below the sound with this many.
const PHASES: usize = 256;
const CHANNELS: usize = 2;

/// Makes stereo sound a tiny bit longer or shorter, by an amount that may change all the time.
/// Two devices never agree on how long a second is, and this makes up for it.
pub struct Stretch {
    /// Row by row for each place between two samples, oldest input first.
    weights: Box<[[f32; TAPS]]>,
    /// Every sample is stored twice, `TAPS` apart, so each window is contiguous.
    history: [[f32; 2 * TAPS]; CHANNELS],
    newest: usize,
    /// Where the next result lies behind the newest place it can, in input frames.
    phase: f64,
}

impl Stretch {
    pub fn new() -> Stretch {
        let weights = (0..=PHASES).map(|phase| weights_at(phase as f64 / PHASES as f64));
        Stretch {
            weights: weights.collect(),
            history: [[0.0; 2 * TAPS]; CHANNELS],
            newest: 0,
            phase: 0.0,
        }
    }

    /// Calls `each` with every frame of the result. `speed` is how many frames go in for each that
    /// comes out.
    pub fn process(&mut self, interleaved: &[f32], speed: f64, mut each: impl FnMut([f32; 2])) {
        for frame in interleaved.as_chunks::<CHANNELS>().0 {
            self.newest = (self.newest + 1) % TAPS;
            for (history, sample) in self.history.iter_mut().zip(frame) {
                history[self.newest] = *sample;
                history[self.newest + TAPS] = *sample;
            }
            while self.phase < 1.0 {
                each(self.at_phase());
                self.phase += speed;
            }
            self.phase -= 1.0;
        }
    }

    fn at_phase(&self) -> [f32; CHANNELS] {
        let place = self.phase * PHASES as f64;
        let row = place as usize;
        let share = (place - row as f64) as f32;
        let (below, above) = (&self.weights[row], &self.weights[row + 1]);
        let weights: [f32; TAPS] =
            std::array::from_fn(|i| below[i] + share * (above[i] - below[i]));
        let window = self.newest + 1..self.newest + 1 + TAPS;
        std::array::from_fn(|channel| dot(&weights, &self.history[channel][window.clone()]))
    }
}

impl Default for Stretch {
    fn default() -> Self {
        Stretch::new()
    }
}

/// A Kaiser-windowed sinc around the place `phase` after the middle of the window.
fn weights_at(phase: f64) -> [f32; TAPS] {
    let middle = (TAPS / 2 - 1) as f64 + phase;
    let window_peak = bessel_i0(KAISER_BETA);
    std::array::from_fn(|i| {
        let offset = i as f64 - middle;
        let sinc = if offset == 0.0 {
            1.0
        } else {
            (PI * offset).sin() / (PI * offset)
        };
        let edge = offset / (TAPS / 2) as f64;
        let window = bessel_i0(KAISER_BETA * (1.0 - edge * edge).max(0.0).sqrt()) / window_peak;
        (sinc * window) as f32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changing_speed_only_changes_the_pitch() {
        let frequency = 3_000.0;
        let sine = |at: f64| (0.5 * (at * frequency / 48_000.0 * 2.0 * PI).sin()) as f32;
        let input: Vec<f32> = (0..96_000).flat_map(|i| [sine(i as f64); 2]).collect();
        let mut stretch = Stretch::new();
        let (mut read_at, mut worst, mut count) = (-((TAPS / 2) as f64), 0.0f32, 0);
        for (i, block) in input.chunks(960).enumerate() {
            let speed = 1.0 + 0.004 * (i as f64 * 0.1).sin();
            stretch.process(block, speed, |[left, right]| {
                assert_eq!(left, right);
                if read_at > 0.0 {
                    worst = worst.max((left - sine(read_at)).abs());
                }
                read_at += speed;
                count += 1;
            });
        }
        assert!(worst < 1e-4, "off by {worst}");
        assert!((count - 96_000i32).abs() < 400, "{count} frames");
    }
}
