use std::cmp::Ordering;
use std::collections::BTreeMap;

use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

use crate::Problem;

pub const LONGEST: u64 = 256 * 1024;
const LARGEST_INSTALLER: u64 = 512 * 1024 * 1024;
/// Changes only when programs that know the current form can't use a new one.
const SCHEMA: u32 = 1;

const THIS_PC: &str = if cfg!(target_arch = "aarch64") {
    "aarch64-pc-windows-msvc"
} else {
    "x86_64-pc-windows-msvc"
};

/// `latest.json`: the manifest as text, because the signature is for exactly these bytes.
#[derive(Deserialize)]
struct Envelope {
    manifest: String,
    signature: String,
}

#[derive(Deserialize)]
struct Schema {
    schema: u32,
}

/// A signed release.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Release {
    pub version: Version,
    /// What is new, as Markdown.
    pub notes: String,
    files: BTreeMap<String, Package>,
}

/// An installer as the release describes it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Package {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

impl Release {
    pub fn from_signed(envelope: &[u8], keys: &[PublicKey]) -> Result<Release, Problem> {
        let envelope: Envelope = serde_json::from_slice(envelope).map_err(|_| Problem::NotOurs)?;
        let signature = Signature::decode(&envelope.signature).map_err(|_| Problem::NotOurs)?;
        let manifest = envelope.manifest.as_bytes();
        let is_ours = |key: &PublicKey| {
            let allow_legacy = false;
            key.verify(manifest, &signature, allow_legacy).is_ok()
        };
        if !keys.iter().any(is_ours) {
            return Err(Problem::NotOurs);
        }
        let Schema { schema } = serde_json::from_slice(manifest).map_err(|_| Problem::TooNew)?;
        if schema != SCHEMA {
            return Err(Problem::TooNew);
        }
        serde_json::from_slice(manifest).map_err(|_| Problem::TooNew)
    }

    pub fn is_newer_than(&self, current: &Version) -> bool {
        self.version.cmp_precedence(current) == Ordering::Greater
    }

    pub(crate) fn package(&self) -> Result<&Package, Problem> {
        let package = self.files.get(THIS_PC).ok_or(Problem::NotForThisPc)?;
        let is_usable =
            (1..=LARGEST_INSTALLER).contains(&package.size) && is_plain_program_name(&package.name);
        is_usable.then_some(package).ok_or(Problem::TooNew)
    }
}

/// The name becomes part of a path and of an address.
fn is_plain_program_name(name: &str) -> bool {
    name.ends_with(".exe")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
