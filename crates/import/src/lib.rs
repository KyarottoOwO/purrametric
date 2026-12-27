//! Reads equalizer settings that we and other programs made, and writes them.

mod apo;
mod curve;
mod draft;
pub mod export;
mod filter;
mod installed;
mod peace;
mod text;

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use chain::filter::MAX_BANDS;
use chain::{Band, Pitch, Preset};

pub use installed::installed_presets;

/// The biggest files these programs write have a few ten thousand characters.
const MAX_BYTES: u64 = 1 << 20;
const MAX_NAME_LENGTH: usize = 80;
const MAX_PREAMP: f32 = 60.0;

/// What was found in a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub presets: Vec<Preset>,
    /// Parts that have no equivalent here, in words for the user.
    pub left_out: Vec<String>,
}

/// Reads a file of ours, or one from Equalizer APO, Peace, AutoEq or REW.
pub fn read(path: &Path) -> Result<Imported, String> {
    // Files are recognized by their full path when they include each other.
    let path = fs::canonicalize(path).map_err(|_| "Windows can't find it.")?;
    let mut reader = Reader::default();
    let text = reader.read_text(&path)?;
    if text.trim_start().starts_with('{') {
        return read_ours(&path, &text);
    }

    let mut config = apo::Config::new(&mut reader);
    let is_known = if peace::is_peace(&path, &text) {
        peace::run(&mut config, &path, &text)?
    } else {
        config.run(&path, &text)?;
        config.has_settings()
    };
    let outcomes = config.finish();
    let has_sound = outcomes
        .iter()
        .any(|outcome| !outcome.eq.bands.is_empty() || outcome.eq.preamp != 0.0);
    if !has_sound && !reader.left_out.is_empty() {
        let missing = reader.left_out.join(", ");
        return Err(format!("Nothing in it works here yet. It has: {missing}."));
    }
    if !is_known {
        return Err("There are no equalizer settings in it.".into());
    }
    let name = preset_name(&path);
    let presets = outcomes.into_iter().map(|outcome| Preset {
        name: match outcome.addition {
            Some(addition) => format!("{name}, {addition}"),
            None => name.clone(),
        },
        eq: outcome.eq,
        noise: None,
        pitch: None,
    });
    Ok(Imported {
        presets: presets.collect(),
        left_out: reader.left_out.into_iter().map(String::from).collect(),
    })
}

/// Somebody else may have made the file, so nothing in it is taken for granted.
fn read_ours(path: &Path, text: &str) -> Result<Imported, String> {
    const DAMAGED: &str = "It isn't a Purrametric preset, or it is damaged.";
    let mut preset: Preset = serde_json::from_str(text).map_err(|_| DAMAGED)?;
    let mut left_out = Vec::new();
    if preset.eq.bands.len() > MAX_BANDS {
        preset.eq.bands.truncate(MAX_BANDS);
        left_out.push(format!("the bands after the first {MAX_BANDS}"));
    }
    preset
        .eq
        .bands
        .iter_mut()
        .for_each(|band| *band = Band::sanitized(*band));
    preset.eq.preamp = preset.eq.preamp.clamp(-MAX_PREAMP, MAX_PREAMP);
    if let Some(noise) = &mut preset.noise {
        noise.strength = noise.strength.clamp(0.0, 1.0);
    }
    preset.pitch = preset.pitch.map(Pitch::sanitized);
    let name: String = (preset.name.trim().chars())
        .filter(|c| !c.is_control())
        .take(MAX_NAME_LENGTH)
        .collect();
    preset.name = if name.is_empty() {
        preset_name(path)
    } else {
        name
    };
    Ok(Imported {
        presets: vec![preset],
        left_out,
    })
}

/// "Some headphones ParametricEQ.txt" is what AutoEq calls its files.
fn preset_name(path: &Path) -> String {
    const ENDINGS: [(&str, &str); 3] = [
        (" ParametricEQ", ""),
        (" FixedBandEQ", " (10 sliders)"),
        (" GraphicEQ", " (graphic)"),
    ];
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = (ENDINGS.iter())
        .find_map(|(theirs, ours)| Some(format!("{}{ours}", stem.strip_suffix(theirs)?)))
        .unwrap_or_else(|| stem.trim().to_owned());
    name.chars().take(MAX_NAME_LENGTH).collect()
}

/// Reads files up to a size all of them share, and collects what can't be used.
#[derive(Default)]
struct Reader {
    bytes_read: u64,
    left_out: Vec<&'static str>,
}

impl Reader {
    fn read_text(&mut self, path: &Path) -> Result<String, String> {
        const UNREADABLE: &str = "Windows doesn't let us read it.";
        const TOO_BIG: &str = "It's far too big for a preset.";
        let left = MAX_BYTES - self.bytes_read;
        let file = File::open(path).map_err(|_| UNREADABLE)?;
        let is_file = file.metadata().is_ok_and(|about| about.is_file());
        if !is_file {
            return Err(UNREADABLE.into());
        }
        let mut bytes = Vec::new();
        let size = file.take(left + 1).read_to_end(&mut bytes);
        let size = size.map_err(|_| UNREADABLE)? as u64;
        if size > left {
            return Err(TOO_BIG.into());
        }
        self.bytes_read += size;
        Ok(text::decode(&bytes))
    }

    fn leave_out(&mut self, what: &'static str) {
        if !self.left_out.contains(&what) {
            self.left_out.push(what);
        }
    }
}

/// How the user is told about parts we have no equivalent for.
mod left_out {
    pub const ALL_PASS: &str = "all-pass filters";
    pub const CALCULATIONS: &str = "values that are calculated";
    pub const COEFFICIENTS: &str = "filters given as raw coefficients";
    pub const CONDITIONS: &str = "parts that depend on a condition";
    pub const CONVOLUTION: &str = "convolution";
    pub const DELAYS: &str = "delays";
    pub const DETAIL: &str = "the finest details of the curve";
    pub const ECHO: &str = "echo";
    pub const EXTREMES: &str = "the full strength of extreme values";
    pub const INCLUDES: &str = "another file it needs that couldn't be opened";
    pub const LOUDNESS: &str = "loudness correction";
    pub const MIXING: &str = "mixing or swapping channels";
    pub const MORE_DEVICES: &str = "the settings for more than 8 devices";
    pub const PLUGINS: &str = "VST plugins";
    pub const SURROUND: &str = "surround sound effects";
    pub const SURROUND_SPEAKERS: &str = "filters for surround speakers";
    pub const UNREADABLE: &str = "lines that couldn't be understood";
}
