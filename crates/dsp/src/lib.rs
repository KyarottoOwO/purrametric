//! Real-time processing: nothing here allocates, locks or blocks once it has been created.

mod eq;
mod ramp;

pub use eq::Equalizer;
pub use ramp::Ramp;

pub const MAX_CHANNELS: usize = 8;
