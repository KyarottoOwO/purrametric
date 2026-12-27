use chain::filter::{Band, MAX_BANDS, MAX_SECTIONS, Section, Sections};

use crate::MAX_CHANNELS;
use crate::ramp::Ramp;

/// Coefficients move once per this many frames while they change.
const STEP: usize = 32;
const RAMP_SECONDS: f64 = 0.02;

const SLOTS: usize = MAX_BANDS * MAX_SECTIONS;

/// The bands of an EQ, applied to interleaved sound in place. Changes glide in, so nothing clicks
/// while a band is dragged, a preset is switched or the EQ is turned off.
///
/// Only [`Equalizer::new`] allocates.
pub struct Equalizer {
    sample_rate: f64,
    channels: usize,
    ramp_steps: u32,
    filters: Box<[Filter]>,
    /// Indices into `filters` of those that do something, in band order.
    live: Box<[u16; SLOTS]>,
    live_count: usize,
    preamp: Ramp,
}

#[derive(Clone, Copy)]
struct Filter {
    now: Section,
    target: Section,
    steps_left: u32,
    /// Fading to neutral, to be dropped once there.
    is_leaving: bool,
    is_live: bool,
    channels: [bool; MAX_CHANNELS],
    memory: [Memory; MAX_CHANNELS],
}

#[derive(Clone, Copy, Default)]
struct Memory {
    band: f64,
    low: f64,
}

impl Equalizer {
    pub fn new(sample_rate: f64, channels: usize) -> Equalizer {
        assert!((1..=MAX_CHANNELS).contains(&channels));
        let idle = Section {
            g: 1.0,
            k: 1.0,
            m0: 1.0,
            m1: 0.0,
            m2: 0.0,
        };
        let filter = Filter {
            now: idle,
            target: idle,
            steps_left: 0,
            is_leaving: false,
            is_live: false,
            channels: [false; MAX_CHANNELS],
            memory: [Memory::default(); MAX_CHANNELS],
        };
        Equalizer {
            sample_rate,
            channels,
            ramp_steps: (RAMP_SECONDS * sample_rate / STEP as f64).ceil() as u32,
            filters: vec![filter; SLOTS].into_boxed_slice(),
            live: Box::new([0; SLOTS]),
            live_count: 0,
            preamp: Ramp::new(1.0, sample_rate, RAMP_SECONDS),
        }
    }

    /// Glides to other bands. Bands past [`MAX_BANDS`] are ignored.
    pub fn set(&mut self, preamp_db: f32, bands: &[Band]) {
        self.preamp.set(10f32.powf(preamp_db / 20.0));
        for index in 0..MAX_BANDS {
            let band = bands.get(index).filter(|band| band.enabled);
            let sections = band.map_or_else(Sections::default, |b| b.sections(self.sample_rate));
            for part in 0..MAX_SECTIONS {
                let filter = &mut self.filters[index * MAX_SECTIONS + part];
                match (sections.get(part), band) {
                    (Some(section), Some(band)) => {
                        filter.channels = std::array::from_fn(|c| band.side.includes(c));
                        filter.glide_to(section, self.ramp_steps);
                    }
                    _ => filter.leave(self.ramp_steps),
                }
            }
        }
        self.list_live();
    }

    /// Skips the rest of all glides, for before the first sound.
    pub fn settle(&mut self) {
        self.preamp.settle();
        for filter in &mut self.filters {
            filter.settle();
        }
        self.list_live();
    }

    /// Glides to doing nothing.
    pub fn bypass(&mut self) {
        self.set(0.0, &[]);
    }

    /// Forgets the sound so far, for when a stream starts again.
    pub fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.memory = [Memory::default(); MAX_CHANNELS];
        }
    }

    pub fn process(&mut self, interleaved: &mut [f32]) {
        self.preamp.apply(interleaved, self.channels);
        if self.live_count == 0 {
            return;
        }
        let mut finished = false;
        let mut lane = [0f64; STEP];
        for block in interleaved.chunks_mut(STEP * self.channels) {
            for &index in &self.live[..self.live_count] {
                finished |= self.filters[index as usize].step();
            }
            for channel in 0..self.channels {
                let frames = block.len() / self.channels;
                let lane = &mut lane[..frames];
                for (to, from) in lane.iter_mut().zip(block.chunks_exact(self.channels)) {
                    *to = f64::from(from[channel]);
                }
                for &index in &self.live[..self.live_count] {
                    self.filters[index as usize].run(channel, lane);
                }
                for (to, from) in block.chunks_exact_mut(self.channels).zip(lane.iter()) {
                    to[channel] = *from as f32;
                }
            }
        }
        if finished {
            self.list_live();
        }
    }

    fn list_live(&mut self) {
        self.live_count = 0;
        for (index, filter) in self.filters.iter().enumerate() {
            if filter.is_live {
                self.live[self.live_count] = index as u16;
                self.live_count += 1;
            }
        }
    }
}

impl Filter {
    fn glide_to(&mut self, target: Section, steps: u32) {
        if !self.is_live {
            self.now = target.neutral();
            self.memory = [Memory::default(); MAX_CHANNELS];
            self.is_live = true;
        } else if self.target == target && !self.is_leaving {
            return;
        }
        self.is_leaving = false;
        self.target = target;
        self.steps_left = steps;
    }

    fn leave(&mut self, steps: u32) {
        if self.is_live && !self.is_leaving {
            self.is_leaving = true;
            self.target = self.now.neutral();
            self.steps_left = steps;
        }
    }

    fn settle(&mut self) {
        self.now = self.target;
        self.steps_left = 0;
        self.is_live &= !self.is_leaving;
        self.is_leaving = false;
    }

    /// Moves the coefficients one step. True when the filter has just faded out.
    fn step(&mut self) -> bool {
        if self.steps_left == 0 {
            return false;
        }
        let part = 1.0 / f64::from(self.steps_left);
        let toward = |now: f64, target: f64| now + (target - now) * part;
        self.now = Section {
            g: toward(self.now.g, self.target.g),
            k: toward(self.now.k, self.target.k),
            m0: toward(self.now.m0, self.target.m0),
            m1: toward(self.now.m1, self.target.m1),
            m2: toward(self.now.m2, self.target.m2),
        };
        self.steps_left -= 1;
        if self.steps_left == 0 && self.is_leaving {
            self.is_live = false;
            self.is_leaving = false;
            return true;
        }
        false
    }

    fn run(&mut self, channel: usize, lane: &mut [f64]) {
        if !self.channels[channel] {
            return;
        }
        let Section { g, k, m0, m1, m2 } = self.now;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let Memory {
            band: mut ic1,
            low: mut ic2,
        } = self.memory[channel];
        for sample in lane {
            let v0 = *sample;
            let v3 = v0 - ic2;
            let v1 = a1 * ic1 + a2 * v3;
            let v2 = ic2 + a2 * ic1 + a3 * v3;
            ic1 = 2.0 * v1 - ic1;
            ic2 = 2.0 * v2 - ic2;
            *sample = m0 * v0 + m1 * v1 + m2 * v2;
        }
        self.memory[channel] = Memory {
            band: remembered(ic1),
            low: remembered(ic2),
        };
    }
}

/// Drops what would otherwise never leave a filter: NaN and infinity from the device, and fading
/// values so close to zero that the CPU takes many times longer to calculate with them.
fn remembered(value: f64) -> f64 {
    if (1e-30..1e30).contains(&value.abs()) {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use chain::FilterKind;
    use chain::filter::Response;

    use super::*;

    const RATE: f64 = 48_000.0;

    fn sine(freq: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let phase = 2.0 * std::f64::consts::PI * freq * i as f64 / RATE;
                std::iter::repeat_n(0.25 * phase.sin() as f32, channels)
            })
            .collect()
    }

    fn rms(samples: impl Iterator<Item = f32>) -> f64 {
        let (sum, count) = samples.fold((0.0, 0), |(sum, count), s| {
            (sum + f64::from(s) * f64::from(s), count + 1)
        });
        (sum / f64::from(count)).sqrt()
    }

    #[test]
    fn sound_changes_by_what_the_curve_shows() {
        let bands = [
            Band::new(FilterKind::LowShelf, 150.0, 5.0, 0.7),
            Band::new(FilterKind::Bell, 1000.0, -8.0, 1.5),
            Band::new(FilterKind::HighCut, 9000.0, 0.0, 0.7),
        ];
        let response = Response::new(&bands, RATE);
        for freq in [60.0, 1000.0, 4000.0, 12_000.0] {
            let mut eq = Equalizer::new(RATE, 2);
            eq.set(-3.0, &bands);
            let input = sine(freq, 48_000, 2);
            let mut output = input.clone();
            for block in output.chunks_mut(441 * 2) {
                eq.process(block);
            }
            let settled = 24_000 * 2;
            let change = 20.0
                * (rms(output[settled..].iter().copied()) / rms(input[settled..].iter().copied()))
                    .log10();
            let expected = response.db_at(freq) - 3.0;
            assert!(
                (change - expected).abs() < 0.05,
                "{freq} Hz: {change} dB instead of {expected} dB"
            );
        }
    }

    #[test]
    fn wild_changes_never_jump_or_blow_up() {
        let mut eq = Equalizer::new(RATE, 1);
        let mut output = sine(200.0, 48_000, 1);
        for (i, block) in output.chunks_mut(480).enumerate() {
            let freq = if i % 2 == 0 { 40.0 } else { 15_000.0 };
            let gain = if i % 3 == 0 { 12.0 } else { -12.0 };
            let kind = FilterKind::ALL[i % 3 + 1];
            eq.set(0.0, &[Band::new(kind, freq, gain, 0.8)]);
            eq.process(block);
        }
        let biggest_jump = output
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(output.iter().all(|s| s.abs() < 4.0));
        assert!(biggest_jump < 0.12, "jumped by {biggest_jump}");
    }

    #[test]
    fn removed_bands_fade_out_and_leave_the_sound_untouched() {
        let mut eq = Equalizer::new(RATE, 2);
        eq.set(-6.0, &[Band::new(FilterKind::Bell, 500.0, 9.0, 1.0); 5]);
        eq.process(&mut sine(500.0, 4800, 2));
        eq.bypass();
        eq.process(&mut sine(500.0, 4800, 2));
        assert_eq!(eq.live_count, 0);
        let input = sine(500.0, 480, 2);
        let mut output = input.clone();
        eq.process(&mut output);
        assert_eq!(output, input);
    }
}
