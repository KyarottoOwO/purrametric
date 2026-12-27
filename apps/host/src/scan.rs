//! Finds the plugins on this PC.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufReader};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use chain::PluginFormat;
use chain::message::{FoundPlugin, ScanReport, read_line};
use chain::store::{user_folder, write_whole};
use plugins::{Contents, examine};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_SZ,
    RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
use windows::core::w;

use crate::{blame, pipe, process};

const MOST_AT_ONCE: usize = 4;
const PROBE_LIMIT: Duration = Duration::from_secs(30);
const TOOK_TOO_LONG: u32 = 73;
/// Enough for every way plugins are sorted into folders, and an end for ones that contain
/// themselves.
const MOST_LEVELS: usize = 8;
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// `[--again] <folders…>`: prints a `ScanReport` for everything that looks like a plugin.
pub fn run(arguments: impl Iterator<Item = OsString>) -> Result<()> {
    pipe::take_output()?;
    let mut arguments = arguments.peekable();
    let again = arguments
        .next_if(|argument| argument == "--again")
        .is_some();
    let files = find_files(arguments.map(PathBuf::from));
    let known = if again {
        Known::default()
    } else {
        Known::load()
    };
    let still_there: HashSet<PathBuf> = files.iter().cloned().collect();
    let search = Search {
        known: Mutex::new((known, Instant::now())),
    };
    let has_listener = AtomicBool::new(true);
    let next = Mutex::new(files.into_iter());
    let workers = thread::available_parallelism().map_or(1, |cores| cores.get() / 2);
    thread::scope(|scope| {
        for _ in 0..workers.clamp(1, MOST_AT_ONCE) {
            scope.spawn(|| {
                while has_listener.load(Relaxed) {
                    let file = next.lock().expect("no worker panics").next();
                    let Some(file) = file else {
                        return;
                    };
                    // Without the window there is nobody to search for.
                    if search.look_at(file).is_err() {
                        has_listener.store(false, Relaxed);
                    }
                }
            });
        }
    });
    let (known, _) = &mut *search.known.lock().expect("no worker panics");
    if has_listener.into_inner() {
        known.files.retain(|path, _| still_there.contains(path));
    }
    known.save();
    Ok(())
}

/// `<file>`: loads one file to see which plugins are in it. In a process of its own, since
/// anything can happen then.
pub fn probe(mut arguments: impl Iterator<Item = OsString>) -> Result<()> {
    pipe::take_output()?;
    let path = PathBuf::from(arguments.next().context("Which file?")?);
    // Before the plugin runs, because it could keep new threads from starting.
    thread::Builder::new().spawn(|| {
        thread::sleep(PROBE_LIMIT);
        blame::terminate(TOOK_TOO_LONG);
    })?;
    process::welcome_plugins()?;
    let format = format_of(&path).context("This isn't a plugin.")?;
    let result = match plugins::list(&path, format) {
        Ok(found) if found.is_empty() => Probed::Unusable {
            reason: "It makes sound of its own instead of changing what is there.".into(),
        },
        Ok(found) => Probed::Plugins { found },
        Err(problem) => Probed::Unusable {
            reason: problem.to_string(),
        },
    };
    pipe::send(&result)?;
    // Without giving the plugin a chance to crash on its way out.
    blame::terminate(0)
}

/// What is in a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
enum Probed {
    Plugins { found: Vec<FoundPlugin> },
    Unusable { reason: String },
    NoPlugin,
}

/// Tells whether a file is still the one that was looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    modified_ms: u64,
}

impl Stamp {
    fn of(path: &Path) -> io::Result<Stamp> {
        let program = plugins::program_of(path).unwrap_or_else(|_| path.to_owned());
        let file = fs::metadata(program)?;
        let modified = file
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(Stamp {
            size: file.len(),
            modified_ms: modified.as_millis() as u64,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Remembered {
    stamp: Stamp,
    probed: Probed,
}

/// What earlier searches found, by path.
#[derive(Default, Serialize, Deserialize)]
struct Known {
    /// Another version may load what this one couldn't.
    version: String,
    files: BTreeMap<PathBuf, Remembered>,
}

impl Known {
    fn file() -> PathBuf {
        user_folder().join("found-plugins.json")
    }

    fn load() -> Known {
        let known = fs::read(Known::file()).ok();
        (known.and_then(|bytes| serde_json::from_slice::<Known>(&bytes).ok()))
            .filter(|known| known.version == env!("CARGO_PKG_VERSION"))
            .unwrap_or_default()
    }

    fn save(&mut self) {
        self.version = env!("CARGO_PKG_VERSION").into();
        let bytes = serde_json::to_vec(self).expect("paths are plain data");
        if let Err(error) = write_whole(&Known::file(), &bytes) {
            eprintln!("The found plugins couldn't be remembered: {error}");
        }
    }
}

struct Search {
    /// With the time it was last saved.
    known: Mutex<(Known, Instant)>,
}

impl Search {
    /// Reports what is in a file. Fails when nobody is listening.
    fn look_at(&self, path: PathBuf) -> io::Result<()> {
        let Some(format) = format_of(&path) else {
            return Ok(());
        };
        // Gone again, or not for us to read.
        let Ok(stamp) = Stamp::of(&path) else {
            return Ok(());
        };
        let probed = match self.recall(&path, stamp) {
            Some(probed) => probed,
            None => match look_into(&path, format) {
                Ok(probed) => {
                    self.remember(&path, stamp, probed.clone());
                    probed
                }
                // Says nothing about the plugin, so the next search tries again.
                Err(error) => Probed::Unusable {
                    reason: format!("It couldn't be read: {error}"),
                },
            },
        };
        match probed {
            Probed::Plugins { found } => {
                (found.into_iter()).try_for_each(|plugin| pipe::send(&ScanReport::Found(plugin)))
            }
            Probed::Unusable { reason } => pipe::send(&ScanReport::Skipped { path, reason }),
            Probed::NoPlugin => Ok(()),
        }
    }

    fn recall(&self, path: &Path, stamp: Stamp) -> Option<Probed> {
        let known = self.known.lock().expect("no worker panics");
        let remembered = known.0.files.get(path)?;
        (remembered.stamp == stamp).then(|| remembered.probed.clone())
    }

    fn remember(&self, path: &Path, stamp: Stamp, probed: Probed) {
        let (known, saved_at) = &mut *self.known.lock().expect("no worker panics");
        (known.files).insert(path.to_owned(), Remembered { stamp, probed });
        if saved_at.elapsed() > SAVE_EVERY {
            known.save();
            *saved_at = Instant::now();
        }
    }
}

fn look_into(path: &Path, format: PluginFormat) -> io::Result<Probed> {
    match examine(path, format)? {
        Contents::Plugin => probe_apart(path),
        Contents::NoPlugin => Ok(Probed::NoPlugin),
        Contents::Unusable(reason) => Ok(Probed::Unusable {
            reason: reason.into(),
        }),
    }
}

/// Looks at a file in a process of its own, which ends itself when it takes too long.
fn probe_apart(path: &Path) -> io::Result<Probed> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("probe")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0)
        .spawn()?;
    let output = child.stdout.take().expect("stdout was asked for");
    let probed = read_line(&mut BufReader::new(output));
    let status = child.wait()?;
    Ok(probed.unwrap_or_else(|| Probed::Unusable {
        reason: if status.code() == Some(TOOK_TOO_LONG as i32) {
            format!("It didn't answer for {} seconds.", PROBE_LIMIT.as_secs())
        } else {
            "It crashed when Purrametric looked at it.".into()
        },
    }))
}

fn format_of(path: &Path) -> Option<PluginFormat> {
    let ending = path.extension()?;
    if ending.eq_ignore_ascii_case("vst3") {
        Some(PluginFormat::Vst3)
    } else if ending.eq_ignore_ascii_case("dll") {
        Some(PluginFormat::Vst2)
    } else {
        None
    }
}

/// Everything in the usual folders and the user's own ones that could be a plugin.
fn find_files(own_folders: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let any = |_: PluginFormat| true;
    for folder in own_folders {
        collect(&folder, &any, MOST_LEVELS, &mut seen, &mut files);
    }
    for folder in vst3_folders() {
        let is_vst3 = |format| format == PluginFormat::Vst3;
        collect(&folder, &is_vst3, MOST_LEVELS, &mut seen, &mut files);
    }
    for folder in vst2_folders() {
        let is_vst2 = |format| format == PluginFormat::Vst2;
        collect(&folder, &is_vst2, MOST_LEVELS, &mut seen, &mut files);
    }
    files
}

/// Adds the plugins below a folder. What can't be read is left out; broken links are common.
fn collect(
    folder: &Path,
    is_wanted: &impl Fn(PluginFormat) -> bool,
    levels: usize,
    seen: &mut HashSet<PathBuf>,
    files: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let format = format_of(&path);
        // A `.vst3` can be a folder, but it is always one plugin.
        let is_folder = format != Some(PluginFormat::Vst3) && path.is_dir();
        if is_folder && levels > 0 {
            collect(&path, is_wanted, levels - 1, seen, files);
        } else if !is_folder
            && format.is_some_and(is_wanted)
            && let Ok(real_path) = path.canonicalize()
            && seen.insert(real_path)
        {
            files.push(path);
        }
    }
}

fn env_folder(variable: &str, below: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os(variable)?).join(below))
}

fn vst3_folders() -> impl Iterator<Item = PathBuf> {
    [
        env_folder("LOCALAPPDATA", r"Programs\Common\VST3"),
        env_folder("CommonProgramW6432", "VST3"),
        env_folder("CommonProgramFiles", "VST3"),
        env_folder("CommonProgramFiles(x86)", "VST3"),
    ]
    .into_iter()
    .flatten()
}

/// VST2 never had one place, so these are the ones installers use and the one they write down.
fn vst2_folders() -> impl Iterator<Item = PathBuf> {
    const BELOW_PROGRAMS: [&str; 4] = [
        "VstPlugins",
        r"Steinberg\VstPlugins",
        r"Common Files\VST2",
        r"Common Files\Steinberg\VST2",
    ];
    let usual = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .flat_map(|programs| BELOW_PROGRAMS.map(|below| env_folder(programs, below)))
        .flatten();
    let written_down = [
        (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6464KEY),
        (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY),
        (HKEY_CURRENT_USER, RRF_SUBKEY_WOW6464KEY),
    ];
    let written_down =
        (written_down.into_iter()).filter_map(|(root, view)| registry_folder(root, view));
    usual.chain(written_down)
}

/// The folder installers are told to put VST2 plugins in.
fn registry_folder(root: HKEY, view: REG_ROUTINE_FLAGS) -> Option<PathBuf> {
    let mut text = [0_u16; 1024];
    let mut bytes = size_of_val(&text) as u32;
    let flags = RRF_RT_REG_SZ | view;
    let (key, value) = (w!(r"SOFTWARE\VST"), w!("VSTPluginsPath"));
    let to = Some(text.as_mut_ptr().cast());
    // SAFETY: a place for the text and its size. Windows adds a missing zero at the end.
    let result = unsafe { RegGetValueW(root, key, value, flags, None, to, Some(&mut bytes)) };
    result.ok().ok()?;
    let length = text.iter().position(|unit| *unit == 0)?;
    (length > 0).then(|| PathBuf::from(OsString::from_wide(&text[..length])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_plugins_in_folders_but_not_inside_of_bundles() {
        let root = std::env::temp_dir().join(format!("purrametric-scan-{}", std::process::id()));
        let make = |file: &str| {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"").unwrap();
        };
        make(r"Maker\Bundle.vst3\Contents\x86_64-win\Bundle.vst3");
        make(r"Maker\Single.VST3");
        make(r"Old\Classic.dll");
        make(r"Old\readme.txt");
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        for _ in 0..2 {
            collect(&root, &|_| true, MOST_LEVELS, &mut seen, &mut files);
        }
        fs::remove_dir_all(&root).unwrap();
        files.sort();
        let expected = [
            r"Maker\Bundle.vst3",
            r"Maker\Single.VST3",
            r"Old\Classic.dll",
        ];
        assert_eq!(files, expected.map(|file| root.join(file)));
    }
}
