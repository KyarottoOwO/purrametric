use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{HSTRING, w};

use crate::filter::{self, Parsed};
use crate::text;

/// Nobody has more presets, but somebody may have pointed Peace at a folder full of other things.
const MAX_FILES: usize = 10_000;
/// Where Peace keeps the sound that is on right now.
const LAST_SOUND: &str = "last configuration.peace";
/// A flat preset that Peace itself hides from its list.
const PEACE_DEFAULT: &str = "equalizer default.peace";
/// What Peace writes for Equalizer APO.
const PEACE_OUTPUT: &str = "peace.txt";
/// Come with Equalizer APO to show what it can do.
const EXAMPLES: [&str; 5] = [
    "demo.txt",
    "example.txt",
    "iir_lowpass.txt",
    "multichannel.txt",
    "selective_delay.txt",
];

/// The presets of an Equalizer APO or Peace installation on this PC.
pub fn installed_presets() -> Vec<PathBuf> {
    let config = registry_text("ConfigPath").map(PathBuf::from);
    let config = config
        .or_else(|| registry_text("InstallPath").map(|path| Path::new(&path).join("config")))
        .filter(|folder| folder.is_absolute());
    config.map_or_else(Vec::new, |folder| presets_in(&folder))
}

fn presets_in(config_folder: &Path) -> Vec<PathBuf> {
    let mut presets = files_in(config_folder, "txt");
    presets.retain(|file| {
        let name = lowercase_name(file);
        name != PEACE_OUTPUT && !EXAMPLES.contains(&name.as_str()) && has_own_filters(file)
    });
    let peace_folder = peace_folder(config_folder);
    let mut from_peace = files_in(peace_folder.as_deref().unwrap_or(config_folder), "peace");
    from_peace.retain(|file| lowercase_name(file) != PEACE_DEFAULT);
    if from_peace.len() > 1 {
        from_peace.retain(|file| lowercase_name(file) != LAST_SOUND);
    }
    presets.append(&mut from_peace);
    presets.sort_by_cached_key(|file| lowercase_name(file));
    presets
}

fn files_in(folder: &Path, ending: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    (entries.take(MAX_FILES).flatten())
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| (path.extension()).is_some_and(|found| found.eq_ignore_ascii_case(ending)))
        .collect()
}

fn lowercase_name(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    name.to_string_lossy().to_lowercase()
}

/// Whether a configuration does anything by itself. The one Equalizer APO starts with doesn't, and
/// with Peace it only points to Peace's.
fn has_own_filters(file: &Path) -> bool {
    let Ok(text) = crate::Reader::default().read_text(file) else {
        return false;
    };
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(key, value)| {
            let key = key.trim().to_ascii_lowercase();
            match key.as_str() {
                "graphiceq" => {
                    value.contains(|c: char| ('1'..='9').contains(&c)) && !is_flat(value)
                }
                _ => {
                    key.starts_with("filter")
                        && matches!(filter::parse(value), Parsed::Band { band, .. } if band.enabled)
                }
            }
        })
}

fn is_flat(points: &str) -> bool {
    points.split(';').all(|point| {
        let gain = point.split_whitespace().nth(1);
        gain.is_none_or(|gain| text::leading_number(gain).is_none_or(|(gain, _)| gain == 0.0))
    })
}

/// The folder Peace was told to keep presets in, if it isn't Equalizer APO's own.
fn peace_folder(config_folder: &Path) -> Option<PathBuf> {
    let settings = config_folder.join("peace.ini");
    let settings = crate::Reader::default().read_text(&settings).ok()?;
    let folder = settings.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        let is_folder = key.trim().eq_ignore_ascii_case("Configurations Path");
        is_folder.then(|| PathBuf::from(value.trim().trim_matches('"')))
    })?;
    (folder.is_absolute() && folder.is_dir()).then_some(folder)
}

fn registry_text(name: &str) -> Option<String> {
    const LONGEST_PATH: usize = 1 << 15;
    let mut text = vec![0u16; LONGEST_PATH];
    let mut bytes = (text.len() * size_of::<u16>()) as u32;
    // SAFETY: both strings are null-terminated, and `bytes` is the size of the buffer it writes to.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\EqualizerAPO"),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    result.ok().ok()?;
    let length = text.iter().position(|unit| *unit == 0)?;
    (length > 0).then(|| String::from_utf16_lossy(&text[..length]))
}
