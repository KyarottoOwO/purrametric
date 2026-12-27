use crate::noise::{Controls, Suppressor};
use crate::{Equalizer, Ramp, Sound};

const FADE_SECONDS: f64 = 0.02;
/// What the model needs to hear before it tells voice from noise.
const LISTENING_SECONDS: f64 = 0.05;

/// Noise suppression followed by the EQ, for one stream. Follows changes of the settings without
/// clicks. The noise suppression costs neither time nor delay while it is off.
///
/// Only [`Processor::new`] allocates.
pub struct Processor {
    channels: usize,
    noise: Suppressor,
    controls: Controls,
    /// 0 is the original sound, 1 the one without noise.
    noise_mix: Ramp,
    is_noise_on: bool,
    listening_frames: usize,
    frames_until_mixed: usize,
    original: Box<[f32]>,
    eq: Equalizer,
}

impl Processor {
    /// `usual_block` is how many frames most calls of [`Processor::process`] will bring.
    pub fn new(sample_rate: u32, channels: usize, usual_block: usize, sound: &Sound) -> Processor {
        let rate = f64::from(sample_rate);
        let is_noise_on = sound.noise.is_some();
        let mut processor = Processor {
            channels,
            noise: Suppressor::new(sample_rate, channels, usual_block),
            controls: Controls {
                strength: 0.0,
                has_gate: false,
            },
            noise_mix: Ramp::new(if is_noise_on { 1.0 } else { 0.0 }, rate, FADE_SECONDS),
            is_noise_on,
            listening_frames: (LISTENING_SECONDS * rate) as usize,
            frames_until_mixed: 0,
            original: vec![0.0; usual_block * channels].into_boxed_slice(),
            eq: Equalizer::new(rate, channels),
        };
        processor.set(sound);
        processor.eq.settle();
        processor
    }

    pub fn set(&mut self, sound: &Sound) {
        let was_idle = self.is_noise_idle();
        self.is_noise_on = sound.noise.is_some();
        if let Some(strength) = sound.noise {
            self.controls = Controls {
                strength,
                has_gate: sound.gate,
            };
            self.noise_mix.set(1.0);
            if was_idle {
                self.noise.reset();
                self.frames_until_mixed = self.noise.latency_frames() + self.listening_frames;
            }
        } else {
            self.noise_mix.set(0.0);
        }
        self.eq.set(sound.preamp, sound.bands());
    }

    /// How much later the sound comes out with the settings it has now.
    pub fn latency_frames(&self) -> usize {
        if self.is_noise_on {
            self.noise.latency_frames()
        } else {
            0
        }
    }

    /// Forgets the sound so far, for when a stream starts again.
    pub fn reset(&mut self) {
        self.noise.reset();
        self.eq.reset();
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        for block in interleaved.chunks_mut(self.original.len()) {
            if !self.is_noise_idle() {
                self.suppress_noise(block);
            }
            self.eq.process(block);
        }
    }

    fn is_noise_idle(&self) -> bool {
        !self.is_noise_on && self.noise_mix.is_at(0.0)
    }

    fn suppress_noise(&mut self, block: &mut [f32]) {
        if self.noise_mix.is_at(1.0) {
            self.noise.process(block, self.controls);
            return;
        }
        let original = &mut self.original[..block.len()];
        original.copy_from_slice(block);
        self.noise.process(block, self.controls);
        let frames = block.chunks_exact_mut(self.channels);
        for (frame, original) in frames.zip(original.chunks_exact(self.channels)) {
            let mix = if self.frames_until_mixed > 0 {
                self.frames_until_mixed -= 1;
                0.0
            } else {
                self.noise_mix.next_gain()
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
                processor.set(&Sound::new(noise, false, 0.0, false, &[]));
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
