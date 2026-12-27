use std::collections::VecDeque;
use std::iter::repeat_n;

use rnnoise::DenoiseState;

use crate::gate::VoiceGate;
use crate::resample::Resampler;

/// RNNoise works on 10 ms of 48 kHz sound at a time.
const MODEL_RATE: u32 = 48_000;
pub const HOP: usize = DenoiseState::FRAME_SIZE;

/// RNNoise expects the range of 16-bit samples.
const MODEL_SCALE: f32 = 32_768.0;
const LOWEST_FLOOR_DB: f32 = -40.0;

/// Removes everything but voices, from each channel by itself.
///
/// Only [`Suppressor::new`] allocates.
pub struct Suppressor {
    lanes: Box<[Lane]>,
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

struct Lane {
    to_model_rate: Resampler,
    from_model_rate: Resampler,
    hop: [f32; HOP],
    hop_len: usize,
    clean: [f32; HOP],
    model: Box<DenoiseState<'static>>,
    clean_share: f32,
    gate: VoiceGate,
    ready: VecDeque<f32>,
}

impl Suppressor {
    /// `usual_block` is how many frames most calls of [`Suppressor::process`] will bring. Another
    /// size works as well, at the price of more delay from then on.
    pub fn new(sample_rate: u32, channels: usize, usual_block: usize) -> Suppressor {
        let to_model_rate = Resampler::new(sample_rate, MODEL_RATE);
        let from_model_rate = Resampler::new(MODEL_RATE, sample_rate);
        let ratio = to_model_rate.ratio();
        let head_start_for_any_block = head_start(ratio, 1);
        let filter_seconds = to_model_rate.delay_seconds() + from_model_rate.delay_seconds();
        let model_seconds = HOP as f64 / f64::from(MODEL_RATE);
        let delay_of_filters = (filter_seconds + model_seconds) * f64::from(sample_rate);

        let frames_per_hop = (HOP * sample_rate as usize).div_ceil(MODEL_RATE as usize);
        let most_ready = head_start_for_any_block + usual_block + 2 * frames_per_hop;
        let mut suppressor = Suppressor {
            lanes: (0..channels)
                .map(|_| Lane::new(sample_rate, most_ready))
                .collect(),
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
                lane.push(*sample, controls);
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
            hop: [0.0; HOP],
            hop_len: 0,
            clean: [0.0; HOP],
            model: DenoiseState::new(),
            clean_share: 1.0,
            gate: VoiceGate::new(),
            ready: VecDeque::with_capacity(most_ready),
        }
    }

    fn reset(&mut self, head_start: usize) {
        self.to_model_rate.reset();
        self.from_model_rate.reset();
        self.hop_len = 0;
        self.model.reset();
        self.gate = VoiceGate::new();
        self.ready.clear();
        self.ready.extend(repeat_n(0.0, head_start));
    }

    fn push(&mut self, sample: f32, controls: Controls) {
        let sample = if sample.is_finite() { sample } else { 0.0 };
        self.to_model_rate.feed(sample * MODEL_SCALE);
        while let Some(sample) = self.to_model_rate.pull() {
            self.hop[self.hop_len] = sample;
            self.hop_len += 1;
            if self.hop_len == HOP {
                self.hop_len = 0;
                self.clean_hop(controls);
            }
        }
    }

    fn clean_hop(&mut self, controls: Controls) {
        let voice = self.model.process_frame(&mut self.clean, &self.hop);
        self.mix_with_original(controls.strength);
        if self.clean.iter().any(|sample| !sample.is_finite()) {
            self.model.reset();
            self.clean.fill(0.0);
        }
        self.gate.apply(controls.has_gate, voice, &mut self.clean);
        for sample in self.clean {
            self.from_model_rate.feed(sample / MODEL_SCALE);
            while let Some(sample) = self.from_model_rate.pull() {
                self.ready.push_back(sample);
            }
        }
    }

    /// Leaves as much of the original in as `strength` asks for, changing over 10 ms.
    fn mix_with_original(&mut self, strength: f32) {
        let target = if strength >= 1.0 {
            1.0
        } else {
            1.0 - 10f32.powf(strength.max(0.0) * LOWEST_FLOOR_DB / 20.0)
        };
        let step = (target - self.clean_share) / HOP as f32;
        let originals = self.model.aligned_dry();
        for (i, (sample, original)) in self.clean.iter_mut().zip(originals).enumerate() {
            let share = self.clean_share + step * (i + 1) as f32;
            *sample = original + share * (*sample - original);
        }
        self.clean_share = target;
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
        for (rate, usual_block, blocks) in [
            (48_000, 480, [480, 480, 480]),
            (48_000, 448, [448, 448, 448]),
            (44_100, 441, [441, 441, 441]),
            (96_000, 960, [960, 960, 960]),
            (48_000, 480, [480, 128, 37]),
        ] {
            let sine = |i: usize| {
                let turns = 1000.0 * i as f64 / f64::from(rate);
                (0.5 * (turns * std::f64::consts::TAU).sin()) as f32
            };
            let frames = rate as usize;
            let mut sound: Vec<f32> = (0..frames).map(sine).collect();
            let mut suppressor = Suppressor::new(rate, 1, usual_block);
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
            assert!(error < 0.05, "{rate} Hz in {blocks:?}: off by {error}");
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
        let mut sound: Vec<f32> = (0..96_000).map(|_| noise()).collect();
        let loudness = |samples: &[f32]| samples.iter().map(|s| s * s).sum::<f32>();
        let before = loudness(&sound[48_000..]);
        let mut suppressor = Suppressor::new(48_000, 1, 480);
        for block in sound.chunks_mut(480) {
            suppressor.process(block, REMOVE_ALL);
        }
        let change = 10.0 * (loudness(&sound[48_000..]) / before).log10();
        assert!(change < -20.0, "only {change} dB");
    }
}
