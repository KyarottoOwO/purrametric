use std::io;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, w};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("Purrametric");

/// Whether the app starts when the user signs in. The installer sets this up as well.
pub fn is_on() -> bool {
    // SAFETY: both strings are valid and null-terminated, and nothing is read out.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    }
    .is_ok()
}

/// Starts the app in the tray when the user signs in, or stops doing so.
pub fn set(is_on: bool) -> io::Result<()> {
    if !is_on {
        // SAFETY: both strings are valid and null-terminated.
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        return Ok(result.ok()?);
    }
    let program = std::env::current_exe()?;
    let command = HSTRING::from(format!("\"{}\" --tray", program.display()));
    let bytes = (command.len() + 1) * size_of::<u16>();
    // SAFETY: an HSTRING ends with a null, so `bytes` includes it and stays inside.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            bytes as u32,
        )
    }
    .ok()?;
    Ok(())
}
