use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::network::{Filter, LOW_BINS, TAPS};
use crate::{BINS, FRAMES_AHEAD, HOP, Spectrum, WINDOW};

/// The network works with spectra divided by this. The way back needs no factor then.
const SPECTRUM_SCALE: f32 = 1.0 / WINDOW as f32;
/// Masks are for this many frames before the newest.
const MASK_AGE: usize = 2;
const FRAMES_KEPT: usize = MASK_AGE + TAPS;
/// 200 Hz to 8 kHz, where voices are and rumble is not.
const VOICE_BINS: std::ops::Range<usize> = 4..160;

pub struct Fourier {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Box<[f32; WINDOW]>,
    sound: Box<[f32; WINDOW]>,
    scratch: Box<[Complex32]>,
}

impl Fourier {
    pub fn new() -> Fourier {
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(WINDOW);
        let inverse = planner.plan_fft_inverse(WINDOW);
        let scratch = forward.get_scratch_len().max(inverse.get_scratch_len());
        let half_pi = std::f64::consts::FRAC_PI_2;
        let vorbis = |i| {
            let sine = (half_pi * (i as f64 + 0.5) / HOP as f64).sin();
            (half_pi * sine * sine).sin() as f32
        };
        Fourier {
            forward,
            inverse,
            window: Box::new(std::array::from_fn(vorbis)),
            sound: Box::new([0.0; WINDOW]),
            scratch: vec![Complex32::ZERO; scratch].into(),
        }
    }
}

pub struct Energy {
    pub heard: f32,
    pub kept: f32,
}

pub struct Channel {
    last_hop: [f32; HOP],
    originals: [Spectrum; FRAMES_KEPT],
    masked: [Spectrum; FRAMES_KEPT],
    newest: usize,
    clean: Spectrum,
    tail: [f32; HOP],
}

impl Channel {
    pub fn new() -> Channel {
        Channel {
            last_hop: [0.0; HOP],
            originals: [[Complex32::ZERO; BINS]; FRAMES_KEPT],
            masked: [[Complex32::ZERO; BINS]; FRAMES_KEPT],
            newest: 0,
            clean: [Complex32::ZERO; BINS],
            tail: [0.0; HOP],
        }
    }

    pub fn reset(&mut self) {
        self.last_hop.fill(0.0);
        self.originals.as_flattened_mut().fill(Complex32::ZERO);
        self.masked.as_flattened_mut().fill(Complex32::ZERO);
        self.tail.fill(0.0);
    }

    pub fn analyse(&mut self, hop: &[f32; HOP], fourier: &mut Fourier) -> &Spectrum {
        self.newest = (self.newest + 1) % FRAMES_KEPT;
        let sound = self.last_hop.iter().chain(hop);
        for ((to, from), window) in fourier.sound.iter_mut().zip(sound).zip(&*fourier.window) {
            *to = from * window * SPECTRUM_SCALE;
        }
        self.last_hop = *hop;
        let spectrum = &mut self.originals[self.newest];
        (fourier.forward)
            .process_with_scratch(&mut *fourier.sound, spectrum, &mut fourier.scratch)
            .expect("the sizes are those of the plan");
        spectrum
    }

    /// Finishes the frame [`FRAMES_AHEAD`] before the newest.
    pub fn filter(&mut self, filter: &Filter) -> Energy {
        let masked_now = self.frame(MASK_AGE);
        let original = &self.originals[masked_now];
        let mut energy = Energy {
            heard: 0.0,
            kept: 0.0,
        };
        for (i, gain) in filter.mask.iter().enumerate() {
            let kept = original[i] * gain;
            if VOICE_BINS.contains(&i) {
                energy.heard += original[i].norm_sqr();
                energy.kept += kept.norm_sqr();
            }
            self.masked[masked_now][i] = kept;
        }

        self.clean = self.masked[self.frame(FRAMES_AHEAD)];
        self.clean[..LOW_BINS].fill(Complex32::ZERO);
        for tap in 0..TAPS {
            let age = MASK_AGE + TAPS - 1 - tap;
            let from = &self.masked[self.frame(age)];
            for ((clean, from), repair) in self.clean.iter_mut().zip(from).zip(&filter.repairs) {
                *clean += from * repair[tap];
            }
        }
        energy
    }

    #[cfg(test)]
    pub fn finished(&self) -> &Spectrum {
        &self.clean
    }

    /// Where the frame is that came `age` frames before the newest.
    fn frame(&self, age: usize) -> usize {
        (self.newest + FRAMES_KEPT * 2 - age) % FRAMES_KEPT
    }

    pub fn synthesize(&mut self, hop: &mut [f32; HOP], original_share: f32, fourier: &mut Fourier) {
        let original = &self.originals[self.frame(FRAMES_AHEAD)];
        for (clean, original) in self.clean.iter_mut().zip(original) {
            *clean += (original - *clean) * original_share;
        }
        // Real sound has no phase there, and the plan insists on it.
        self.clean[0].im = 0.0;
        self.clean[BINS - 1].im = 0.0;
        (fourier.inverse)
            .process_with_scratch(&mut self.clean, &mut *fourier.sound, &mut fourier.scratch)
            .expect("the sizes are those of the plan");
        for (sample, window) in fourier.sound.iter_mut().zip(&*fourier.window) {
            *sample *= window;
        }
        let (first, second) = fourier.sound.split_at(HOP);
        for ((out, first), tail) in hop.iter_mut().zip(first).zip(&self.tail) {
            *out = first + tail;
        }
        self.tail.copy_from_slice(second);
    }
}
