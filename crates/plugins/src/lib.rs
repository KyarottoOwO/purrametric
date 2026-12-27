//! Loads VST2 and VST3 plugins, runs sound through them and shows their windows.
//!
//! A [`Plugin`] belongs to the thread that loaded it, which also has to pump window messages.
//! Its [`PluginAudio`] can go to an audio thread. Errors are sentences to show to the user.

mod audio;
mod binary;
mod editor;
mod library;
mod plugin;
mod signals;
#[cfg(feature = "vst2")]
mod vst2;
mod vst3;

pub use audio::PluginAudio;
pub use binary::{Contents, examine, program_of};
pub use plugin::{Plugin, list};
pub use signals::News;

const HOST_NAME: &str = "Purrametric";
/// More than any sane plugin remembers. Sizes from plugins and files are checked against it.
pub const MAX_STATE_BYTES: usize = 256 << 20;
/// Plugins with many outputs exist; a number beyond this is nonsense.
const MAX_CHANNELS: usize = 256;
