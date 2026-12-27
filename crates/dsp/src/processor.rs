use chain::NoiseMethod;

use crate::noise::{Controls, Suppressor};
use crate::{Equalizer, PitchShifter, Ramp, Sound};

const FADE_SECONDS: f64 = 0.02;
/// What a network needs to hear before it tells voice from noise.
const LISTENING_SECONDS: f64 = 0.05;

/// Noise suppression, then the pitch, then the EQ, for one stream. Follows changes of the settings
/// without clicks. The noise suppression and the pitch cost neither time nor delay while off.
///
/// Only [`Processor::new`] allocates.
pub struct Processor {
    /// One for each method. Only while one takes over from the other do both work.
    stages: [NoiseStage; NoiseMethod::ALL.len()],
    pitch: PitchShifter,
    eq: Equalizer,
    block_len: usize,
}

struct NoiseStage {
    method: NoiseMethod,
    channels: usize,
    suppressor: Suppressor,
    controls: Controls,
    /// 0 is the original sound, 1 the one without noise.
    mix: Ramp,
    is_on: bool,
    listening_frames: usize,
    frames_until_mixed: usize,
    original: Box<[f32]>,
}

impl Processor {
    /// `usual_block` is how many frames most calls of [`Processor::process`] will bring.
    pub fn new(sample_rate: u32, channels: usize, usual_block: usize, sound: &Sound) -> Processor {
        let stage = |method| NoiseStage::new(method, sample_rate, channels, usual_block, sound);
        let mut processor = Processor {
            stages: NoiseMethod::ALL.map(stage),
            pitch: PitchShifter::new(sample_rate, channels, sound.pitch),
            eq: Equalizer::new(f64::from(sample_rate), channels),
            block_len: usual_block * channels,
        };
        processor.set(sound);
        processor.eq.settle();
        processor
    }

    pub fn set(&mut self, sound: &Sound) {
        for stage in &mut self.stages {
            stage.set(sound);
        }
        self.pitch.set(sound.pitch);
        self.eq.set(sound.preamp, sound.bands());
    }

    /// How much later the sound comes out with the settings it has now.
    pub fn latency_frames(&self) -> usize {
        (self.stages.iter().filter(|stage| stage.is_on))
            .map(|stage| stage.suppressor.latency_frames())
            .sum::<usize>()
            + self.pitch.latency_frames()
    }

    /// Forgets the sound so far, for when a stream starts again.
    pub fn reset(&mut self) {
        for stage in &mut self.stages {
            stage.suppressor.reset();
        }
        self.pitch.reset();
        self.eq.reset();
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        for block in interleaved.chunks_mut(self.block_len) {
            for stage in &mut self.stages {
                if !stage.is_idle() {
                    stage.process(block);
                }
            }
            if !self.pitch.is_idle() {
                self.pitch.process(block);
            }
            self.eq.process(block);
        }
    }
}

impl NoiseStage {
    fn new(
        method: NoiseMethod,
        sample_rate: u32,
        channels: usize,
        usual_block: usize,
        sound: &Sound,
    ) -> NoiseStage {
        let rate = f64::from(sample_rate);
        let is_on = sound.noise.is_some() && sound.method == method;
        NoiseStage {
            method,
            channels,
            suppressor: Suppressor::new(method, sample_rate, channels, usual_block),
            controls: Controls {
                strength: 0.0,
                has_gate: false,
            },
            mix: Ramp::new(if is_on { 1.0 } else { 0.0 }, rate, FADE_SECONDS),
            is_on,
            listening_frames: (LISTENING_SECONDS * rate) as usize,
            frames_until_mixed: 0,
            original: vec![0.0; usual_block * channels].into_boxed_slice(),
        }
    }

    fn set(&mut self, sound: &Sound) {
        let was_idle = self.is_idle();
        let strength = sound.noise.filter(|_| sound.method == self.method);
        self.is_on = strength.is_some();
        let Some(strength) = strength else {
            self.mix.set(0.0);
            return;
        };
        self.controls = Controls {
            strength,
            has_gate: sound.gate,
        };
        self.mix.set(1.0);
        if was_idle {
            self.suppressor.reset();
            self.frames_until_mixed = self.suppressor.latency_frames() + self.listening_frames;
        }
    }

    fn is_idle(&self) -> bool {
        !self.is_on && self.mix.is_at(0.0)
    }

    fn process(&mut self, block: &mut [f32]) {
        if self.mix.is_at(1.0) {
            self.suppressor.process(block, self.controls);
            return;
        }
        let original = &mut self.original[..block.len()];
        original.copy_from_slice(block);
        self.suppressor.process(block, self.controls);
        let frames = block.chunks_exact_mut(self.channels);
        for (frame, original) in frames.zip(original.chunks_exact(self.channels)) {
            let mix = if self.frames_until_mixed > 0 {
                self.frames_until_mixed -= 1;
                0.0
            } else {
                self.mix.next_gain()
            };
            for (sample, original) in frame.iter_mut().zip(original) {
                *sample = original + mix * (*sample - original);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chain::{Band, FilterKind};

    use super::*;

    fn sine(frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| 0.5 * (i as f32 * 220.0 / 48_000.0 * std::f32::consts::TAU).sin())
            .collect()
    }

    #[test]
    fn neutral_settings_change_nothing() {
        let mut processor = Processor::new(48_000, 1, 480, &Sound::default());
        let input = sine(4800);
        let mut output = input.clone();
        processor.process(&mut output);
        assert_eq!(output, input);
        assert_eq!(processor.latency_frames(), 0);
    }

    #[test]
    fn the_first_sound_already_has_the_settings() {
        let boost = Band::new(FilterKind::LowShelf, 300.0, 9.0, 0.7);
        let sound = Sound::new(None, false, -9.0, false, &[boost]);
        let mut fresh = Processor::new(48_000, 1, 480, &sound);
        let mut settled = Processor::new(48_000, 1, 480, &Sound::default());
        settled.set(&sound);
        settled.process(&mut vec![0.0; 4800]);

        let (mut heard, mut expected) = (sine(480), sine(480));
        fresh.process(&mut heard);
        settled.process(&mut expected);
        let off = (heard.iter().zip(&expected)).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f32::max) < 1e-6);
    }

    #[test]
    fn switching_noise_suppression_never_clicks() {
        let mut processor = Processor::new(48_000, 1, 480, &Sound::default());
        let mut output = sine(48_000);
        for (i, block) in output.chunks_mut(480).enumerate() {
            if i % 20 == 0 {
                let noise = (i % 40 == 0).then_some(0.0);
                let method = NoiseMethod::ALL[i / 40 % 2];
                processor.set(&Sound::new(noise, false, 0.0, false, &[]).with_method(method));
            }
            processor.process(block);
        }
        let biggest_step = output
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max);
        assert!(biggest_step < 0.03, "stepped by {biggest_step}");
    }
}
