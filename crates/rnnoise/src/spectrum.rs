use std::sync::Arc;

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::{Complex, FREQ_SIZE, WINDOW_SIZE};

#[derive(Clone)]
pub(crate) struct Fft {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    scratch: Vec<Complex>,
}

impl Fft {
    pub(crate) fn new() -> Fft {
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(WINDOW_SIZE);
        let inverse = planner.plan_fft_inverse(WINDOW_SIZE);
        let scratch_len = forward.get_scratch_len().max(inverse.get_scratch_len());
        Fft {
            forward,
            inverse,
            scratch: vec![Complex::default(); scratch_len],
        }
    }

    /// Unnormalized; `input` is overwritten.
    pub(crate) fn forward(
        &mut self,
        input: &mut [f32; WINDOW_SIZE],
        output: &mut [Complex; FREQ_SIZE],
    ) {
        self.forward
            .process_with_scratch(input, output, &mut self.scratch)
            .expect("buffer sizes are fixed by the array types");
    }

    /// Unnormalized; `input` is overwritten.
    pub(crate) fn inverse(
        &mut self,
        input: &mut [Complex; FREQ_SIZE],
        output: &mut [f32; WINDOW_SIZE],
    ) {
        input[0].im = 0.0;
        input[FREQ_SIZE - 1].im = 0.0;
        self.inverse
            .process_with_scratch(input, output, &mut self.scratch)
            .expect("buffer sizes are fixed by the array types");
    }
}
