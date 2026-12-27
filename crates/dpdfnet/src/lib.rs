//! Runs DPDFNet-2 for 48 kHz (<https://github.com/ceva-ip/DPDFNet>), a network that removes
//! everything but voices from sound. Written for audio threads: only [`Denoiser::new`] allocates.
//!
//! `tools/dpdfnet/export.py` makes the weights from the official model.

mod channel;
mod layers;
mod math;
mod network;
mod weights;

use channel::{Channel, Fourier};
use network::Network;
use realfft::num_complex::Complex32;

/// Frames of 48 kHz sound that [`Denoiser::process`] takes at a time.
pub const HOP: usize = 480;
/// How much later the sound comes out, on top of the hop that has to be there first.
pub const DELAY: usize = HOP + FRAMES_AHEAD * HOP;

/// The network hears this many hops ahead of the one it finishes.
const FRAMES_AHEAD: usize = 4;
const WINDOW: usize = 2 * HOP;
const BINS: usize = HOP + 1;

type Spectrum = [Complex32; BINS];

/// Cleans several channels together. The network listens to all of them mixed, so that they cost
/// little more than one, and stay where they are in the stereo picture.
pub struct Denoiser {
    network: Box<Network>,
    fourier: Fourier,
    channels: Box<[Channel]>,
    mix: Box<Spectrum>,
}

impl Denoiser {
    pub fn new(channels: usize) -> Denoiser {
        Denoiser {
            network: Network::new(),
            fourier: Fourier::new(),
            channels: (0..channels).map(|_| Channel::new()).collect(),
            mix: Box::new([Complex32::ZERO; BINS]),
        }
    }

    /// Forgets the sound so far.
    pub fn reset(&mut self) {
        self.network.reset();
        for channel in &mut self.channels {
            channel.reset();
        }
    }

    /// Replaces a hop of each channel by a clean one from [`DELAY`] frames earlier, with
    /// `original_share` of the original left in. Returns how much of the sound is voice, from 0
    /// to 1, two hops before that part comes out.
    pub fn process(&mut self, hops: &mut [[f32; HOP]], original_share: f32) -> f32 {
        assert_eq!(hops.len(), self.channels.len());
        self.mix.fill(Complex32::ZERO);
        let share = 1.0 / self.channels.len() as f32;
        for (channel, hop) in self.channels.iter_mut().zip(&*hops) {
            let spectrum = channel.analyse(hop, &mut self.fourier);
            for (mixed, bin) in self.mix.iter_mut().zip(spectrum) {
                *mixed += bin * share;
            }
        }
        let filter = self.network.run(&self.mix);
        let (mut heard, mut kept) = (f32::MIN_POSITIVE, 0.0);
        for (channel, hop) in self.channels.iter_mut().zip(hops) {
            let energy = channel.filter(filter);
            heard += energy.heard;
            kept += energy.kept;
            channel.synthesize(hop, original_share, &mut self.fourier);
        }
        (kept / heard).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last frame that the official runtime makes of [`test_sound`].
    static REFERENCE: &[u8] = include_bytes!("reference.f32");
    const REFERENCE_FRAMES: usize = 40;

    /// The same as in `tools/dpdfnet/export.py`.
    fn test_sound(time: usize) -> f32 {
        let noise = (time * 7919 % 1009) as f32 / 1009.0 - 0.5;
        let turn = 180.0 * (time % 48_000) as f64 / 48_000.0;
        let tone = (std::f64::consts::TAU * turn).sin() as f32;
        let is_on = time % 4800 < 2400;
        0.05 * noise + if is_on { 0.2 * tone } else { 0.0 }
    }

    #[test]
    fn results_are_those_of_the_official_runtime() {
        let mut denoiser = Denoiser::new(1);
        let mut channel = Channel::new();
        let hop = |i: usize| std::array::from_fn(|sample| test_sound(i * HOP + sample));
        channel.analyse(&hop(0), &mut denoiser.fourier);
        for i in 1..=REFERENCE_FRAMES {
            let spectrum = *channel.analyse(&hop(i), &mut denoiser.fourier);
            channel.filter(denoiser.network.run(&spectrum));
        }
        let (numbers, _) = REFERENCE.as_chunks::<4>();
        let (bins, _) = numbers.as_chunks::<2>();
        let (mut error, mut size) = (0.0, 0.0);
        for ([re, im], ours) in bins.iter().zip(channel.finished()) {
            let theirs = Complex32::new(f32::from_le_bytes(*re), f32::from_le_bytes(*im));
            error += (ours * WINDOW as f32 - theirs).norm_sqr();
            size += theirs.norm_sqr();
        }
        let error_db = 10.0 * (error / size).log10();
        assert!(error_db < -45.0, "{error_db} dB");
    }

    #[test]
    fn a_full_share_of_the_original_only_delays_it() {
        let mut denoiser = Denoiser::new(2);
        let mut out = Vec::new();
        for i in 0..20 {
            let hop = std::array::from_fn(|sample| test_sound(i * HOP + sample));
            let mut hops = [hop, hop.map(|sample| -0.5 * sample)];
            denoiser.process(&mut hops, 1.0);
            out.extend(hops[0].into_iter().zip(hops[1]));
        }
        for (time, (left, right)) in out[DELAY..].iter().enumerate() {
            assert!((left - test_sound(time)).abs() < 1e-5);
            assert!((right + 0.5 * test_sound(time)).abs() < 1e-5);
        }
    }

    #[test]
    fn starting_over_forgets_everything() {
        let mut used = Denoiser::new(1);
        let mut fresh = Denoiser::new(1);
        let hop = |i: usize| [std::array::from_fn(|sample| test_sound(i * HOP + sample))];
        for i in 0..12 {
            used.process(&mut hop(i), 0.0);
        }
        used.reset();
        for i in 30..42 {
            let (mut a, mut b) = (hop(i), hop(i));
            used.process(&mut a, 0.0);
            fresh.process(&mut b, 0.0);
            assert_eq!(a, b);
        }
    }
}
