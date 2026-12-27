use std::f32::consts::PI;

use crate::Ramp;

/// How far back the read heads sweep. Longer smears words, shorter makes voices buzz.
const WINDOW_SECONDS: f64 = 0.04;
const FADE_SECONDS: f64 = 0.02;
/// The interpolation needs this many newer frames than the place it reads.
const NEWER_FRAMES: usize = 2;

/// Makes a sound higher or lower and keeps its speed. Two heads read the recent sound at another
/// speed than it was written. Each sweeps across a short window and fades out where it jumps back,
/// while the other, half a window away, takes over. Costs nothing while it is off.
///
/// Only [`PitchShifter::new`] allocates.
pub struct PitchShifter {
    channels: usize,
    /// The last frames, interleaved, as a ring.
    history: Box<[f32]>,
    history_frames: usize,
    newest: usize,
    window_frames: f32,
    /// Where the first head is in the window, from 0 to 1. The second is half a window on.
    sweep: f32,
    sweep_step: f32,
    /// 0 is the original sound, 1 the shifted one.
    mix: Ramp,
    is_on: bool,
    /// The history has to fill before the heads read anything but silence.
    frames_until_mixed: usize,
}

impl PitchShifter {
    pub fn new(sample_rate: u32, channels: usize, semitones: Option<f32>) -> PitchShifter {
        let rate = f64::from(sample_rate);
        let window_frames = (WINDOW_SECONDS * rate).round() as usize;
        let history_frames = window_frames + NEWER_FRAMES + 2;
        let mut shifter = PitchShifter {
            channels,
            history: vec![0.0; history_frames * channels].into_boxed_slice(),
            history_frames,
            newest: 0,
            window_frames: window_frames as f32,
            sweep: 0.0,
            sweep_step: 0.0,
            mix: Ramp::new(
                if semitones.is_some() { 1.0 } else { 0.0 },
                rate,
                FADE_SECONDS,
            ),
            is_on: semitones.is_some(),
            frames_until_mixed: 0,
        };
        shifter.set(semitones);
        shifter
    }

    pub fn set(&mut self, semitones: Option<f32>) {
        let was_idle = self.is_idle();
        self.is_on = semitones.is_some();
        let Some(semitones) = semitones else {
            self.mix.set(0.0);
            return;
        };
        let speed = 2f32.powf(semitones / 12.0);
        self.sweep_step = (1.0 - speed) / self.window_frames;
        self.mix.set(1.0);
        if was_idle {
            self.reset();
            self.frames_until_mixed = self.history_frames;
        }
    }

    /// On average, the heads read this far behind.
    pub fn latency_frames(&self) -> usize {
        if self.is_on {
            NEWER_FRAMES + self.window_frames as usize / 2
        } else {
            0
        }
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.sweep = 0.0;
    }

    pub fn is_idle(&self) -> bool {
        !self.is_on && self.mix.is_at(0.0)
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        for frame in interleaved.chunks_exact_mut(self.channels) {
            self.newest = (self.newest + 1) % self.history_frames;
            let start = self.newest * self.channels;
            self.history[start..start + self.channels].copy_from_slice(frame);

            let mix = if self.frames_until_mixed > 0 {
                self.frames_until_mixed -= 1;
                0.0
            } else {
                self.mix.next_gain()
            };
            let first = self.sweep;
            let second = (first + 0.5).fract();
            for (channel, sample) in frame.iter_mut().enumerate() {
                let shifted = self.head(first, channel) + self.head(second, channel);
                *sample += mix * (shifted - *sample);
            }
            self.sweep = (self.sweep + self.sweep_step).rem_euclid(1.0);
        }
    }

    /// What one head hears, faded so that the two always add up to the full sound.
    fn head(&self, sweep: f32, channel: usize) -> f32 {
        let fade = (PI * sweep).sin();
        let delay = NEWER_FRAMES as f32 + sweep * self.window_frames;
        let whole = delay.floor();
        let share = delay - whole;
        let behind = whole as usize;
        let at = |frames_back: usize| {
            let frame = (self.newest + self.history_frames - frames_back) % self.history_frames;
            self.history[frame * self.channels + channel]
        };
        let (newer, near, far, older) =
            (at(behind - 1), at(behind), at(behind + 1), at(behind + 2));
        fade * fade * hermite(newer, near, far, older, share)
    }
}

/// The value `share` of the way from `near` to `far`, along a curve through all four points.
fn hermite(newer: f32, near: f32, far: f32, older: f32, share: f32) -> f32 {
    let slope_near = 0.5 * (far - newer);
    let slope_far = 0.5 * (older - near);
    let step = far - near;
    let curve = slope_near + slope_far - 2.0 * step;
    let bend = 3.0 * step - 2.0 * slope_near - slope_far;
    ((curve * share + bend) * share + slope_near) * share + near
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const RATE: u32 = 48_000;

    fn sine(frequency: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (0.5 * (i as f64 * frequency / f64::from(RATE) * TAU).sin()) as f32)
            .collect()
    }

    /// How strong `frequency` is in the sound. Measured in pieces shorter than the window,
    /// because the phase jumps wherever one head takes over from the other.
    fn strength(sound: &[f32], frequency: f64) -> f64 {
        const PIECE: usize = 1200;
        let step = frequency / f64::from(RATE) * TAU;
        let in_piece = |piece: &[f32; PIECE]| {
            let (cos, sin) = (piece.iter().enumerate()).fold((0.0, 0.0), |(cos, sin), (i, s)| {
                let angle = i as f64 * step;
                (
                    cos + f64::from(*s) * angle.cos(),
                    sin + f64::from(*s) * angle.sin(),
                )
            });
            (cos * cos + sin * sin).sqrt() / PIECE as f64
        };
        let (pieces, _) = sound.as_chunks::<PIECE>();
        pieces.iter().map(in_piece).sum::<f64>() / pieces.len() as f64
    }

    #[test]
    fn an_octave_up_doubles_the_frequency() {
        let mut shifter = PitchShifter::new(RATE, 1, Some(12.0));
        let mut sound = sine(220.0, 48_000);
        shifter.process(&mut sound);
        let steady = &sound[4800..];
        let (octave, original) = (strength(steady, 440.0), strength(steady, 220.0));
        assert!(
            octave > 10.0 * original,
            "440 Hz {octave}, 220 Hz {original}"
        );
    }

    #[test]
    fn a_fifth_down_lowers_the_frequency() {
        let mut shifter = PitchShifter::new(RATE, 2, Some(-7.0));
        let mut sound: Vec<f32> = sine(660.0, 48_000).iter().flat_map(|s| [*s; 2]).collect();
        shifter.process(&mut sound);
        let left: Vec<f32> = sound[9600..].iter().step_by(2).copied().collect();
        let lower = 660.0 * 2f64.powf(-7.0 / 12.0);
        let (shifted, original) = (strength(&left, lower), strength(&left, 660.0));
        assert!(
            shifted > 10.0 * original,
            "{lower} Hz {shifted}, 660 Hz {original}"
        );
    }

    #[test]
    fn off_changes_nothing() {
        let mut shifter = PitchShifter::new(RATE, 1, None);
        let input = sine(220.0, 4800);
        let mut output = input.clone();
        shifter.process(&mut output);
        assert_eq!(output, input);
        assert_eq!(shifter.latency_frames(), 0);
    }

    #[test]
    fn switching_never_clicks() {
        let mut shifter = PitchShifter::new(RATE, 1, None);
        let mut output = sine(220.0, 96_000);
        for (i, block) in output.chunks_mut(480).enumerate() {
            if i % 20 == 0 {
                let semitones = [None, Some(5.0), Some(-3.0), None, Some(12.0)][i / 20 % 5];
                shifter.set(semitones);
            }
            shifter.process(block);
        }
        let biggest_step = output
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max);
        assert!(biggest_step < 0.05, "stepped by {biggest_step}");
    }
}
