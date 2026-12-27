//! Finds, checks and starts new versions of the app.
//!
//! A release has a file `latest.json` with what is in it and a signature. Nothing from outside is
//! used before that signature was checked against the keys in this program, so not even somebody
//! who can publish on GitHub can hand out an installer of their own.

mod http;
mod installer;
mod manifest;
mod news;
mod problem;
mod running;

use std::path::Path;
use std::time::Duration;

pub use installer::{Installer, RunningSetup, clear_downloads};
pub use manifest::Release;
pub use news::{History, news};
pub use problem::Problem;
pub use running::RunningMarker;
pub use semver::Version;

use http::Server;
use minisign_verify::PublicKey;

const KEYS: [&str; 2] = [
    include_str!("../keys/update-current.pub"),
    include_str!("../keys/update-backup.pub"),
];

const LONGEST_CHECK: Duration = Duration::from_secs(60);
const LONGEST_DOWNLOAD: Duration = Duration::from_secs(60 * 60);
const NOT_FOUND: u32 = 404;

/// Where releases come from, and who may sign them.
struct Source {
    server: Server,
    repository: &'static str,
    keys: Vec<PublicKey>,
}

impl Source {
    fn github() -> Source {
        Source {
            server: Server::GITHUB,
            repository: "/TrippleAWap/purrametric",
            keys: KEYS
                .iter()
                .map(|key| PublicKey::decode(key).expect("a test decodes them"))
                .collect(),
        }
    }

    fn check(&self, current: &Version) -> Result<Option<Release>, Problem> {
        let path = format!("{}/releases/latest/download/latest.json", self.repository);
        let mut answer = Vec::new();
        let result = self
            .server
            .get(&path, manifest::LONGEST, LONGEST_CHECK, |part| {
                answer.extend_from_slice(part);
                Ok(())
            });
        match result {
            Err(Problem::Server(NOT_FOUND)) => return Ok(None),
            result => result?,
        }
        let release = Release::from_signed(&answer, &self.keys)?;
        Ok(release.is_newer_than(current).then_some(release))
    }

    fn download(
        &self,
        release: &Release,
        folder: &Path,
        progress: impl Fn(f32),
    ) -> Result<Installer, Problem> {
        let package = release.package()?;
        let path = format!(
            "{}/releases/download/v{}/{}",
            self.repository, release.version, package.name
        );
        Installer::get(package, folder, |save| {
            let mut received = 0;
            self.server
                .get(&path, package.size, LONGEST_DOWNLOAD, |part| {
                    save(part)?;
                    received += part.len() as u64;
                    progress(received as f32 / package.size as f32);
                    Ok(())
                })
        })
    }
}

/// The newest release, if it is newer than `current`. Blocks for as long as GitHub takes.
pub fn check(current: &Version) -> Result<Option<Release>, Problem> {
    Source::github().check(current)
}

/// Downloads a release's installer into `folder` and makes sure it is ours. `progress` goes from
/// 0 to 1.
pub fn download(
    release: &Release,
    folder: &Path,
    progress: impl Fn(f32),
) -> Result<Installer, Problem> {
    Source::github().download(release, folder, progress)
}

pub fn page(version: &Version) -> String {
    format!("https://github.com/TrippleAWap/purrametric/releases/tag/v{version}")
}

#[cfg(test)]
mod tests;
