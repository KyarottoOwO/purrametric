use std::sync::Arc;

/// Plugins set up buffers and touch their memory for the first time in their first blocks. This
/// much silence gets that over with before anybody listens.
const WARM_UP_FRAMES: usize = 24_000;
const WARM_UP_BLOCK: usize = 480;

/// The call an audio thread makes, for one format.
pub(crate) trait AudioCall {
    /// False when the plugin refused to work on this block.
    fn process(&mut self, inputs: &mut Channels, outputs: &mut Channels, frames: usize) -> bool;
}

/// Sample buffers in the shape plugins want: one pointer per channel.
pub(crate) struct Channels {
    /// Only reached through `pointers`.
    _samples: Vec<f32>,
    pointers: Vec<*mut f32>,
    max_frames: usize,
}

impl Channels {
    pub fn new(count: usize, max_frames: usize) -> Channels {
        let mut samples = vec![0.0; count * max_frames];
        let pointers = (samples.chunks_exact_mut(max_frames))
            .map(|channel| channel.as_mut_ptr())
            .collect();
        Channels {
            _samples: samples,
            pointers,
            max_frames,
        }
    }

    pub fn pointers(&mut self) -> &mut [*mut f32] {
        &mut self.pointers
    }

    fn channel(&mut self, index: usize, frames: usize) -> &mut [f32] {
        assert!(frames <= self.max_frames);
        // SAFETY: each pointer starts `max_frames` samples of its own, which live as long as self.
        unsafe { std::slice::from_raw_parts_mut(self.pointers[index], frames) }
    }
}

/// A plugin that is ready for sound.
pub(crate) struct Started {
    pub call: Box<dyn AudioCall>,
    pub inputs: Channels,
    pub outputs: Channels,
    /// How many of the channels carry the sound: one or two.
    pub used_inputs: usize,
    pub used_outputs: usize,
    pub latency_frames: u32,
}

/// The half of a plugin that an audio thread needs. It has to be gone before the plugin can be
/// prepared anew; a plugin that is dropped before it stays in memory for good.
pub struct PluginAudio {
    started: Started,
    /// Tells the plugin that this half still exists.
    _in_use: Arc<()>,
}

// SAFETY: both formats let another thread than the window's make the processing call, and nothing
// else in here is shared.
unsafe impl Send for PluginAudio {}

impl PluginAudio {
    pub(crate) fn new(started: Started, in_use: Arc<()>) -> PluginAudio {
        PluginAudio {
            started,
            _in_use: in_use,
        }
    }

    pub fn latency_frames(&self) -> u32 {
        self.started.latency_frames
    }

    /// Runs stereo sound through the plugin, in place and without allocating. The sound stays as
    /// it is if the plugin fails or answers with something that isn't a number.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len();
        let Started {
            call,
            inputs,
            outputs,
            used_inputs,
            used_outputs,
            ..
        } = &mut self.started;
        if *used_inputs == 1 {
            let mono = inputs.channel(0, frames);
            for ((mono, left), right) in mono.iter_mut().zip(&*left).zip(&*right) {
                *mono = 0.5 * (left + right);
            }
        } else {
            inputs.channel(0, frames).copy_from_slice(left);
            inputs.channel(1, frames).copy_from_slice(right);
        }
        for unused in *used_inputs..inputs.pointers.len() {
            inputs.channel(unused, frames).fill(0.0);
        }

        let is_done = {
            let _fast = NoDenormals::start();
            call.process(inputs, outputs, frames)
        };
        let second = *used_outputs - 1;
        let is_sound = |samples: &[f32]| samples.iter().all(|sample| sample.is_finite());
        if is_done
            && is_sound(outputs.channel(0, frames))
            && is_sound(outputs.channel(second, frames))
        {
            left.copy_from_slice(outputs.channel(0, frames));
            right.copy_from_slice(outputs.channel(second, frames));
        }
    }

    /// Hands over changed parameters when there is no sound to do it with.
    pub fn flush(&mut self) {
        let Started {
            call,
            inputs,
            outputs,
            ..
        } = &mut self.started;
        call.process(inputs, outputs, 0);
    }

    pub fn warm_up(&mut self) {
        for _ in 0..WARM_UP_FRAMES / WARM_UP_BLOCK {
            self.process(&mut [0.0; WARM_UP_BLOCK], &mut [0.0; WARM_UP_BLOCK]);
        }
    }
}

/// Numbers close to zero take the processor many times longer, and filters fade out into them.
/// While this exists they count as zero. Plugins expect their host to do that.
struct NoDenormals {
    #[cfg(target_arch = "x86_64")]
    before: u32,
}

#[cfg(target_arch = "x86_64")]
impl NoDenormals {
    fn start() -> NoDenormals {
        const FLUSH_TO_ZERO: u32 = 1 << 15;
        const DENORMALS_ARE_ZERO: u32 = 1 << 6;
        let mut before = 0_u32;
        // SAFETY: stores the floating point settings of this thread in `before`.
        unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut before, options(nostack)) };
        let settings = before | FLUSH_TO_ZERO | DENORMALS_ARE_ZERO;
        // SAFETY: both bits are valid, and `drop` puts the old settings back.
        unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const settings, options(nostack)) };
        NoDenormals { before }
    }
}

#[cfg(target_arch = "x86_64")]
impl Drop for NoDenormals {
    fn drop(&mut self) {
        // SAFETY: these settings were read from this thread by `start`.
        unsafe {
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const self.before, options(nostack))
        };
    }
}

#[cfg(not(target_arch = "x86_64"))]
impl NoDenormals {
    fn start() -> NoDenormals {
        NoDenormals {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `gain` times the first input to the first output only, as JUCE does after it agreed
    /// to a single channel.
    struct Gain(f32);

    impl AudioCall for Gain {
        fn process(
            &mut self,
            inputs: &mut Channels,
            outputs: &mut Channels,
            frames: usize,
        ) -> bool {
            for (to, from) in (outputs.channel(0, frames).iter_mut()).zip(inputs.channel(0, frames))
            {
                *to = *from * self.0;
            }
            true
        }
    }

    fn mono_plugin(gain: f32) -> PluginAudio {
        let started = Started {
            call: Box::new(Gain(gain)),
            inputs: Channels::new(2, 64),
            outputs: Channels::new(2, 64),
            used_inputs: 1,
            used_outputs: 1,
            latency_frames: 0,
        };
        PluginAudio::new(started, Arc::new(()))
    }

    #[test]
    fn a_mono_plugin_is_heard_on_both_sides_at_the_same_level() {
        let (mut left, mut right) = ([0.4; 64], [0.4; 64]);
        mono_plugin(0.5).process(&mut left, &mut right);
        assert_eq!((left[63], right[63]), (0.2, 0.2));
    }

    #[test]
    fn nonsense_from_a_plugin_never_gets_out() {
        let (mut left, mut right) = ([0.4; 64], [0.3; 64]);
        mono_plugin(f32::NAN).process(&mut left, &mut right);
        assert_eq!((left[0], right[0]), (0.4, 0.3));
    }
}
