//! The part that runs with administrator rights.

use std::ffi::OsString;

use anyhow::Result;

pub fn run(_arguments: impl Iterator<Item = OsString>) -> Result<()> {
    Ok(())
}
