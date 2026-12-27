//! Real-time processing: nothing here allocates, locks or blocks once it has been created.

mod eq;
mod gate;
mod noise;
mod processor;
mod ramp;
mod resample;
mod sound;

pub use eq::Equalizer;
pub use processor::Processor;
pub use ramp::Ramp;
pub use sound::Sound;

pub const MAX_CHANNELS: usize = 8;
