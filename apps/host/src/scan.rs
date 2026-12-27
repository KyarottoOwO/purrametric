//! Finds the plugins on this PC.

use std::ffi::OsString;

use anyhow::Result;

/// `[--again] <folders…>`: prints a `ScanReport` for everything that looks like a plugin.
pub fn run(_arguments: impl Iterator<Item = OsString>) -> Result<()> {
    Ok(())
}

/// `<file>`: loads one file to see which plugins are in it. In a process of its own, since
/// anything can happen then.
pub fn probe(_arguments: impl Iterator<Item = OsString>) -> Result<()> {
    Ok(())
}
