use std::ffi::CStr;
use std::ops::Range;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use chain::PluginFormat;
use windows::Win32::Foundation::{
    ERROR_BAD_EXE_FORMAT, ERROR_MOD_NOT_FOUND, ERROR_PROC_NOT_FOUND, FreeLibrary, HMODULE,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{HSTRING, PCSTR};

use crate::binary::{Contents, examine, program_of};

pub(crate) type Function = unsafe extern "system" fn() -> isize;

/// The DLL of a plugin, unloaded when this is dropped. Everything from it has to be gone then.
pub(crate) struct Library(HMODULE);

impl Library {
    pub fn load(path: &Path, format: PluginFormat) -> Result<Library> {
        if !path.exists() {
            bail!("This plugin isn't there any more. Install it again or remove it from the list.");
        }
        match examine(path, format) {
            Ok(Contents::Plugin) => {}
            Ok(Contents::NoPlugin) => bail!("This file isn't a {} plugin.", format.name()),
            Ok(Contents::Unusable(reason)) => bail!(reason),
            Err(error) => bail!("This plugin's file couldn't be read: {error}"),
        }
        let program = std::path::absolute(program_of(path).map_err(|reason| anyhow!(reason))?)?;
        // This way the plugin finds DLLs next to it before others with the same name.
        let flags = LOAD_WITH_ALTERED_SEARCH_PATH;
        // SAFETY: runs the plugin's start-up code, which is what the user asked for.
        let module = unsafe { LoadLibraryExW(&HSTRING::from(program.as_path()), None, flags) };
        module.map(Library).map_err(|error| {
            let is = |code: windows::Win32::Foundation::WIN32_ERROR| error.code() == code.into();
            if is(ERROR_MOD_NOT_FOUND) || is(ERROR_PROC_NOT_FOUND) {
                anyhow!(
                    "This plugin needs another file that isn't on this PC. \
                     Installing the plugin again may bring it."
                )
            } else if is(ERROR_BAD_EXE_FORMAT) {
                anyhow!("This plugin's file is damaged. Installing it again should help.")
            } else {
                anyhow!(
                    "Windows couldn't start this plugin: {}",
                    error.message().trim()
                )
            }
        })
    }

    pub fn find(&self, name: &CStr) -> Option<Function> {
        // SAFETY: the module is loaded and the name ends with a zero.
        unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) }
    }

    /// Where the DLL is in memory.
    pub fn addresses(&self) -> Range<usize> {
        let mut info = MODULEINFO::default();
        // SAFETY: the module is loaded, and `info` is as long as said.
        let is_known = unsafe {
            K32GetModuleInformation(
                GetCurrentProcess(),
                self.0,
                &mut info,
                size_of::<MODULEINFO>() as u32,
            )
        };
        if !is_known.as_bool() {
            return 0..0;
        }
        let start = info.lpBaseOfDll as usize;
        start..start + info.SizeOfImage as usize
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: loaded once, freed once, and nothing of the plugin is left.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}
