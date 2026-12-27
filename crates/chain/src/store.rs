//! Where settings and presets live on disk.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::{Preset, Settings};

const APP_FOLDER: &str = "Purrametric";

/// The user's own files: settings, presets and what plugins remember.
pub fn user_folder() -> PathBuf {
    env_folder("APPDATA").join(APP_FOLDER)
}

/// Read by the audio engine, which runs as another account and before anyone signs in.
pub fn shared_folder() -> PathBuf {
    env_folder("ProgramData").join(APP_FOLDER)
}

fn env_folder(name: &str) -> PathBuf {
    std::env::var_os(name).map_or_else(std::env::temp_dir, PathBuf::from)
}

pub fn plugin_state_file(plugin_id: &str) -> PathBuf {
    user_folder()
        .join("plugins")
        .join(format!("{}.state", file_name(plugin_id)))
}

/// The saved settings, or the defaults with a reason when they can't be read. A broken file is
/// kept beside the new one, so nothing the user made is lost.
pub fn load_settings() -> (Settings, Option<String>) {
    let path = settings_file();
    match read_json(&path) {
        Ok(settings) => (settings, None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
        Err(e) => {
            let _ = fs::rename(&path, path.with_extension("broken.json"));
            let problem = format!("The settings file couldn't be read and was set aside: {e}");
            (Settings::default(), Some(problem))
        }
    }
}

pub fn save_settings(settings: &Settings) -> io::Result<()> {
    write_json(&settings_file(), settings)
}

pub fn settings_file() -> PathBuf {
    user_folder().join("settings.json")
}

/// The user's presets by name. Files that aren't presets are skipped.
pub fn load_presets() -> Vec<Preset> {
    let Ok(files) = fs::read_dir(presets_folder()) else {
        return Vec::new();
    };
    let mut presets: Vec<Preset> = files
        .flatten()
        .filter(|file| file.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|file| read_json(&file.path()).ok())
        .collect();
    presets.sort_by_key(|preset| preset.name.to_lowercase());
    presets
}

pub fn save_preset(preset: &Preset) -> io::Result<()> {
    write_json(&preset_file(&preset.name), preset)
}

pub fn delete_preset(name: &str) -> io::Result<()> {
    fs::remove_file(preset_file(name))
}

fn presets_folder() -> PathBuf {
    user_folder().join("presets")
}

fn preset_file(name: &str) -> PathBuf {
    presets_folder().join(format!("{}.json", file_name(name)))
}

/// `text` as a file name Windows accepts. Different names stay different, because what had to be
/// replaced is told apart by a hash at the end.
fn file_name(text: &str) -> String {
    const RESERVED: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];
    let mut name: String = (text.trim().chars().take(80))
        .map(|c| {
            let is_safe = c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | ',' | '(' | ')');
            if is_safe { c } else { '_' }
        })
        .collect();
    let is_reserved = RESERVED
        .iter()
        .any(|word| name.to_lowercase().starts_with(word) && name.len() <= word.len() + 1);
    if name != text || is_reserved || name.is_empty() {
        name.push_str(&format!("~{:08x}", fnv1a(text.as_bytes())));
    }
    name
}

fn fnv1a(bytes: &[u8]) -> u32 {
    (bytes.iter()).fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write_whole(path, &serde_json::to_vec_pretty(value)?)
}

/// Replaces a file in one step, so a crash or a reader in between never sees half of it.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension(format!("new-{}", std::process::id()));
    fs::write(&new, bytes)?;
    fs::rename(&new, path).inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_names_become_different_safe_file_names() {
        assert_eq!(file_name("Clear voice"), "Clear voice");
        assert_ne!(file_name("a/b"), file_name("a\\b"));
        assert_ne!(file_name("CON").to_lowercase(), "con");
        assert!(!file_name("..\\..\\x").contains(['\\', '/', '.']));
        assert!(!file_name("").is_empty());
    }

    #[test]
    fn settings_survive_a_round_trip_and_missing_fields() {
        let settings = Settings::default();
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), settings);
    }
}
