//! Finds, checks and starts new versions of the app.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// What is new, as Markdown.
    pub notes: String,
    pub page: String,
}

/// The newest release, if it is newer than `current`.
pub fn check(_current: &str) -> Result<Option<Release>, String> {
    Ok(None)
}

/// Downloads a release's installer and makes sure it is ours. `progress` goes from 0 to 1.
pub fn download(_release: &Release, _progress: impl Fn(f32)) -> Result<PathBuf, String> {
    Err("There is nothing to download yet.".into())
}

/// Starts the installer, which replaces the app and starts it again. Quit right after.
pub fn install(_installer: &Path) -> Result<(), String> {
    Ok(())
}
