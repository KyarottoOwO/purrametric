//! The plugins of one device, in order.

/// The most frames [`RackAudio::process`] takes at once.
pub const MAX_BLOCK: usize = 2048;

/// The plugins as an audio thread sees them. Only one thread may process at a time.
#[derive(Clone, Default)]
pub struct RackAudio {}

impl RackAudio {
    /// Runs stereo sound through every plugin that is on, in place. Never waits for the thread
    /// that loads and changes plugins.
    pub fn process(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    /// How much later the sound comes out.
    pub fn latency_frames(&self) -> u32 {
        0
    }
}
