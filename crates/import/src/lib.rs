//! Reads equalizer settings other programs made.

use std::path::{Path, PathBuf};

use chain::Preset;

/// What was found in a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub presets: Vec<Preset>,
    /// Parts that have no equivalent here, in words for the user.
    pub left_out: Vec<String>,
}

/// Reads an Equalizer APO, Peace, AutoEq or REW file.
pub fn read(_path: &Path) -> Result<Imported, String> {
    Err("This kind of file isn't supported yet.".into())
}

/// The presets of an Equalizer APO or Peace installation on this PC.
pub fn installed_presets() -> Vec<PathBuf> {
    Vec::new()
}
