use std::collections::VecDeque;
use std::iter::repeat_n;

use chain::NoiseMethod;

use crate::cleaner::{Cleaner, HOP};

use crate::gate::VoiceGate;
use crate::resample::Resampler;

const MODEL_RATE: u32 = 48_000;
const LOWEST_FLOOR_DB: f32 = -40.0;

/// Removes everything but voices.
///
/// Only [`Suppressor::new`] allocates.
pub struct Suppressor {
    cleaner: Cleaner,
    gate: VoiceGate,
    lanes: Box<[Lane]>,
    /// One for each lane, filled together.
    hops: Box<[[f32; HOP]]>,
    hop_len: usize,
    usual_block: usize,
    /// Frames of silence that went out first, so that results are always ready in time.
    head_start: usize,
    head_start_for_any_block: usize,
    delay_of_filters: usize,
}

#[derive(Clone, Copy)]
pub struct Controls {
    /// 0 only delays the sound, 1 removes as much as possible.
    pub strength: f32,
    pub has_gate: bool,
}

impl Controls {
    /// A little of the original covers up what no network gets quite right.
    fn original_share(self) -> f32 {
        if self.strength >= 1.0 {
            0.0
        } else {
            10f32.powf(self.strength.max(0.0) * LOWEST_FLOOR_DB / 20.0)
        }
    }
}

/// What each channel needs for itself.
struct Lane {
    to_model_rate: Resampler,
    from_model_rate: Resampler,
    ready: VecDeque<f32>,
}

impl Suppressor {
    /// `usual_block` is how many frames most calls of [`Suppressor::process`] will bring. Another
    /// size works as well, at the price of more delay from then on.
    pub fn new(
        method: NoiseMethod,
        sample_rate: u32,
        channels: usize,
        usual_block: usize,
    ) -> Suppressor {
        let cleaner = Cleaner::new(method, channels);
        let to_model_rate = Resampler::new(sample_rate, MODEL_RATE);
        let from_model_rate = Resampler::new(MODEL_RATE, sample_rate);
        let ratio = to_model_rate.ratio();
        let head_start_for_any_block = head_start(ratio, 1);
        let filter_seconds = to_model_rate.delay_seconds() + from_model_rate.delay_seconds();
        let model_seconds = cleaner.delay() as f64 / f64::from(MODEL_RATE);
        let delay_of_filters = (filter_seconds + model_seconds) * f64::from(sample_rate);

        let frames_per_hop = (HOP * sample_rate as usize).div_ceil(MODEL_RATE as usize);
        let most_ready = head_start_for_any_block + usual_block + 2 * frames_per_hop;
        let mut suppressor = Suppressor {
            cleaner,
            gate: VoiceGate::new(),
            lanes: (0..channels)
                .map(|_| Lane::new(sample_rate, most_ready))
                .collect(),
            hops: vec![[0.0; HOP]; channels].into(),
            hop_len: 0,
            usual_block,
            head_start: head_start(ratio, usual_block),
            head_start_for_any_block,
            delay_of_filters: delay_of_filters.round() as usize,
        };
        suppressor.reset();
        suppressor
    }

    /// How much later the sound comes out.
    pub fn latency_frames(&self) -> usize {
        self.head_start + self.delay_of_filters
    }

    /// Forgets the sound so far, for when a stream starts again.
    pub fn reset(&mut self) {
        self.cleaner.reset();
        self.gate = VoiceGate::new();
        self.hop_len = 0;
        for lane in &mut self.lanes {
            lane.reset(self.head_start);
        }
    }

    pub fn process(&mut self, interleaved: &mut [f32], controls: Controls) {
        for block in interleaved.chunks_mut(self.usual_block * self.lanes.len()) {
            self.process_block(block, controls);
        }
    }

    fn process_block(&mut self, block: &mut [f32], controls: Controls) {
        let channels = self.lanes.len();
        for frame in block.chunks_exact(channels) {
            for (lane, sample) in self.lanes.iter_mut().zip(frame) {
                let sample = if sample.is_finite() { *sample } else { 0.0 };
                lane.to_model_rate.feed(sample);
            }
            while self.take_frame() {
                if self.hop_len == HOP {
                    self.hop_len = 0;
                    self.clean_hop(controls);
                }
            }
        }
        if self.lanes[0].ready.len() < block.len() / channels {
            self.wait_longer();
        }
        for frame in block.chunks_exact_mut(channels) {
            for (lane, sample) in self.lanes.iter_mut().zip(frame) {
                *sample = lane.ready.pop_front().unwrap_or(0.0);
            }
        }
    }

    /// Moves one frame into the hop. All lanes have one at the same time.
    fn take_frame(&mut self) -> bool {
        for (lane, hop) in self.lanes.iter_mut().zip(&mut self.hops) {
            let Some(sample) = lane.to_model_rate.pull() else {
                return false;
            };
            hop[self.hop_len] = sample;
        }
        self.hop_len += 1;
        true
    }

    fn clean_hop(&mut self, controls: Controls) {
        let voice = (self.cleaner).process(&mut self.hops, controls.original_share());
        if (self.hops.as_flattened().iter()).any(|sample| !sample.is_finite()) {
            self.cleaner.reset();
            self.hops.as_flattened_mut().fill(0.0);
        }
        self.gate.apply(controls.has_gate, voice, &mut self.hops);
        for (lane, hop) in self.lanes.iter_mut().zip(&self.hops) {
            for sample in hop {
                lane.from_model_rate.feed(*sample);
                while let Some(sample) = lane.from_model_rate.pull() {
                    lane.ready.push_back(sample);
                }
            }
        }
    }

    /// A call brought another number of frames than usual. From now on any number will do.
    fn wait_longer(&mut self) {
        for lane in &mut self.lanes {
            for _ in self.head_start..self.head_start_for_any_block {
                lane.ready.push_front(0.0);
            }
        }
        self.head_start = self.head_start_for_any_block;
    }
}

impl Lane {
    fn new(sample_rate: u32, most_ready: usize) -> Lane {
        Lane {
            to_model_rate: Resampler::new(sample_rate, MODEL_RATE),
            from_model_rate: Resampler::new(MODEL_RATE, sample_rate),
            ready: VecDeque::with_capacity(most_ready),
        }
    }

    fn reset(&mut self, head_start: usize) {
        self.to_model_rate.reset();
        self.from_model_rate.reset();
        self.ready.clear();
        self.ready.extend(repeat_n(0.0, head_start));
    }
}

/// The most frames that input can be ahead of finished output when it arrives in blocks of
/// `block` frames, over one whole cycle of the block, hop and resampling pattern.
fn head_start((up, down): (usize, usize), block: usize) -> usize {
    let finished_after = |frames: usize| {
        let whole_hops = (frames * up).div_ceil(down) / HOP;
        (whole_hops * HOP * down).div_ceil(up)
    };
    let mut most = 0;
    let mut frames = block;
    loop {
        most = most.max(frames.saturating_sub(finished_after(frames)));
        let pattern_repeats = (frames * up).is_multiple_of(down * HOP);
        if pattern_repeats {
            return most;
        }
        frames += block;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOVE_ALL: Controls = Controls {
        strength: 1.0,
        has_gate: false,
    };
    const ONLY_DELAY: Controls = Controls {
        strength: 0.0,
        has_gate: false,
    };

    #[test]
    fn sound_comes_out_whole_after_the_promised_delay() {
        let cases = [
            (48_000, 480, [480, 480, 480]),
            (48_000, 448, [448, 448, 448]),
            (44_100, 441, [441, 441, 441]),
            (96_000, 960, [960, 960, 960]),
            (48_000, 480, [480, 128, 37]),
        ];
        for (method, (rate, usual_block, blocks)) in
            (NoiseMethod::ALL.into_iter()).flat_map(|method| cases.map(|case| (method, case)))
        {
            let sine = |i: usize| {
                let turns = 1000.0 * i as f64 / f64::from(rate);
                (0.5 * (turns * std::f64::consts::TAU).sin()) as f32
            };
            let frames = rate as usize;
            let mut sound: Vec<f32> = (0..frames).map(sine).collect();
            let mut suppressor = Suppressor::new(method, rate, 1, usual_block);
            let mut rest = &mut sound[..];
            for size in blocks.into_iter().cycle() {
                let (block, later) = rest.split_at_mut(size.min(rest.len()));
                suppressor.process(block, ONLY_DELAY);
                rest = later;
                if rest.is_empty() {
                    break;
                }
            }
            let delay = suppressor.latency_frames();
            let error = (frames / 2..frames)
                .map(|i| (sound[i] - sine(i - delay)).abs())
                .fold(0.0, f32::max);
            assert!(
                error < 0.05,
                "{method:?} at {rate} Hz in {blocks:?}: off by {error}"
            );
        }
    }

    #[test]
    fn fan_noise_goes_away() {
        let mut random = 1u32;
        let mut fan = 0.0;
        let mut noise = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = random as f32 / u32::MAX as f32 - 0.5;
            fan += 0.13 * (white - fan);
            0.1 * fan
        };
        let sound: Vec<f32> = (0..96_000).map(|_| noise()).collect();
        let loudness = |samples: &[f32]| samples.iter().map(|s| s * s).sum::<f32>();
        let before = loudness(&sound[48_000..]);
        for method in NoiseMethod::ALL {
            let mut sound = sound.clone();
            let mut suppressor = Suppressor::new(method, 48_000, 1, 480);
            for block in sound.chunks_mut(480) {
                suppressor.process(block, REMOVE_ALL);
            }
            let change = 10.0 * (loudness(&sound[48_000..]) / before).log10();
            assert!(change < -20.0, "only {change} dB with {method:?}");
        }
    }
}
