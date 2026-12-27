//! Looks into a plugin file without running anything in it.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chain::PluginFormat;

const MACHINE_X86: u16 = 0x014c;
const MACHINE_X64: u16 = 0x8664;
const OUR_MACHINE: u16 = if cfg!(target_arch = "x86_64") {
    MACHINE_X64
} else {
    0xaa64
};
/// Where the program for a kind of processor is in a VST3 folder.
const OUR_FOLDER: &str = if cfg!(target_arch = "x86_64") {
    "x86_64-win"
} else {
    "arm64-win"
};
const FOLDER_X86: &str = "x86-win";

const MAX_EXPORT_BYTES: u32 = 16 << 20;

pub(crate) const IS_32_BIT: &str = "This is a 32-bit plugin, and only 64-bit ones work here. See if its maker has a 64-bit version.";
const IS_FOREIGN: &str = "This plugin was made for another kind of processor. See if its maker has a version for this PC.";
const HAS_NO_PROGRAM: &str =
    "This plugin is incomplete. Installing it again should bring back what is missing.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contents {
    Plugin,
    /// Something else, such as a DLL that a plugin needs.
    NoPlugin,
    /// A plugin that can't run here, with a sentence that says why.
    Unusable(&'static str),
}

/// Says what a `.vst3` or `.dll` holds, going by its headers.
pub fn examine(path: &Path, format: PluginFormat) -> io::Result<Contents> {
    let program = match program_of(path) {
        Ok(program) => program,
        Err(reason) => return Ok(Contents::Unusable(reason)),
    };
    let Some(headers) = Headers::read(&mut File::open(program)?)? else {
        return Ok(Contents::NoPlugin);
    };
    let entries: &[&[u8]] = match format {
        PluginFormat::Vst3 => &[b"GetPluginFactory"],
        PluginFormat::Vst2 => &[b"VSTPluginMain", b"main"],
    };
    let is_plugin = (headers.exports.split(|byte| *byte == 0)).any(|name| entries.contains(&name));
    Ok(match headers.machine {
        _ if !is_plugin => Contents::NoPlugin,
        OUR_MACHINE => Contents::Plugin,
        MACHINE_X86 => Contents::Unusable(IS_32_BIT),
        _ => Contents::Unusable(IS_FOREIGN),
    })
}

/// The DLL of a plugin. New VST3 plugins are folders with one per kind of processor.
pub fn program_of(path: &Path) -> Result<PathBuf, &'static str> {
    if !path.is_dir() {
        return Ok(path.to_owned());
    }
    let name = path.file_name().ok_or(HAS_NO_PROGRAM)?;
    let contents = path.join("Contents");
    let ours = contents.join(OUR_FOLDER).join(name);
    if ours.is_file() {
        return Ok(ours);
    }
    let holds_program = |folder: &str| contents.join(folder).join(name).is_file();
    if holds_program(FOLDER_X86) {
        Err(IS_32_BIT)
    } else if ["arm64ec-win", "arm64-win", "arm64x-win", "x86_64-win"]
        .into_iter()
        .any(holds_program)
    {
        Err(IS_FOREIGN)
    } else {
        Err(HAS_NO_PROGRAM)
    }
}

struct Headers {
    machine: u16,
    /// The part of the file with the export table, where all exported names are.
    exports: Vec<u8>,
}

impl Headers {
    /// `None` when the file isn't a Windows program. Offsets are from Microsoft's "PE Format".
    fn read(file: &mut (impl Read + Seek)) -> io::Result<Option<Headers>> {
        const SECTION_BYTES: usize = 40;
        const MAGIC_64_BIT: u16 = 0x20b;

        let mut dos = [0; 64];
        if !fill(file, 0, &mut dos)? || &dos[..2] != b"MZ" {
            return Ok(None);
        }
        let start = u64::from(u32_at(&dos, 0x3c));
        let mut coff = [0; 24];
        if !fill(file, start, &mut coff)? || &coff[..4] != b"PE\0\0" {
            return Ok(None);
        }
        let machine = u16_at(&coff, 4);
        let sections = usize::from(u16_at(&coff, 6));
        let mut rest = vec![0; usize::from(u16_at(&coff, 20)) + sections * SECTION_BYTES];
        let optional_bytes = usize::from(u16_at(&coff, 20));
        if optional_bytes < 2 || !fill(file, start + coff.len() as u64, &mut rest)? {
            return Ok(None);
        }
        let (optional, sections) = rest.split_at(optional_bytes);
        let is_64_bit = u16_at(optional, 0) == MAGIC_64_BIT;
        let directory = if is_64_bit { 112 } else { 96 };
        let mut exports = Vec::new();
        if optional.len() >= directory + 8 {
            let address = u32_at(optional, directory);
            let size = u32_at(optional, directory + 4).min(MAX_EXPORT_BYTES);
            let place = (sections.as_chunks::<SECTION_BYTES>().0.iter())
                .map(|section| {
                    (
                        u32_at(section, 12),
                        u32_at(section, 16),
                        u32_at(section, 20),
                    )
                })
                .find(|(start, size, _)| address.checked_sub(*start).is_some_and(|o| o < *size));
            if let Some((start, section_size, in_file)) = place {
                let offset = address - start;
                exports.resize(size.min(section_size - offset) as usize, 0);
                if !fill(file, u64::from(in_file) + u64::from(offset), &mut exports)? {
                    exports.clear();
                }
            }
        }
        Ok(Some(Headers { machine, exports }))
    }
}

/// False when the file ends too early.
fn fill(file: &mut (impl Read + Seek), at: u64, buffer: &mut [u8]) -> io::Result<bool> {
    file.seek(SeekFrom::Start(at))?;
    match file.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dll(machine: u16, magic: u16, names: &[u8]) -> Vec<u8> {
        let directory = if magic == 0x20b { 112 } else { 96 };
        let mut file = vec![0; 0x400];
        file[..2].copy_from_slice(b"MZ");
        file[0x3c] = 0x40;
        file[0x40..0x44].copy_from_slice(b"PE\0\0");
        file[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
        file[0x46] = 1;
        file[0x54] = 240;
        let optional = 0x58;
        file[optional..optional + 2].copy_from_slice(&magic.to_le_bytes());
        let mut put = |at: usize, value: u32| {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(optional + directory, 0x1010);
        put(optional + directory + 4, names.len() as u32);
        let section = optional + 240;
        put(section + 12, 0x1000);
        put(section + 16, 0x100);
        put(section + 20, 0x300);
        file[0x310..0x310 + names.len()].copy_from_slice(names);
        file
    }

    fn examine_bytes(name: &str, bytes: &[u8]) -> Contents {
        let path = std::env::temp_dir().join(format!("purrametric-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let contents = examine(&path, PluginFormat::Vst2).unwrap();
        std::fs::remove_file(&path).unwrap();
        contents
    }

    #[test]
    fn tells_plugins_from_other_files() {
        let good = dll(OUR_MACHINE, 0x20b, b"x.dll\0VSTPluginMain\0");
        assert_eq!(examine_bytes("good", &good), Contents::Plugin);
        let old = dll(MACHINE_X86, 0x10b, b"x.dll\0main\0");
        assert_eq!(examine_bytes("old", &old), Contents::Unusable(IS_32_BIT));
        let other = dll(OUR_MACHINE, 0x20b, b"x.dll\0domain\0");
        assert_eq!(examine_bytes("other", &other), Contents::NoPlugin);
    }

    #[test]
    fn cut_off_files_are_no_plugins() {
        let whole = dll(OUR_MACHINE, 0x20b, b"x.dll\0VSTPluginMain\0");
        for length in (0..0x310).step_by(7) {
            assert_eq!(examine_bytes("cut", &whole[..length]), Contents::NoPlugin);
        }
    }
}
