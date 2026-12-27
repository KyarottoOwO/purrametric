//! A record of what was done to the PC, for when somebody needs help.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_BYTES: u64 = 256 * 1024;

static FILE: OnceLock<File> = OnceLock::new();

/// Without this, nothing is written down.
pub fn log_to(path: &Path) {
    let is_long = path.metadata().is_ok_and(|file| file.len() > MAX_BYTES);
    let mut options = OpenOptions::new();
    options.create(true).write(true);
    let file = options.append(!is_long).truncate(is_long).open(path);
    if let Ok(file) = file {
        let _ = FILE.set(file);
    }
}

pub fn note(text: &str) {
    if let Some(mut file) = FILE.get() {
        // SAFETY: always succeeds.
        let now = unsafe { GetLocalTime() };
        let date = format!("{}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
        let time = format!("{:02}:{:02}:{:02}", now.wHour, now.wMinute, now.wSecond);
        let _ = writeln!(file, "{date} {time} {text}");
    }
}
