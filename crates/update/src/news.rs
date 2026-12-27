use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};

/// What the app remembers about its updates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// The version whose news were shown last. Nothing on a new PC.
    pub news_shown: Option<Version>,
    last_check: u64,
}

impl History {
    /// A broken file only costs a check, so it isn't worth a word.
    pub fn load(file: &Path) -> History {
        fs::read(file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(file, serde_json::to_vec(self)?)
    }

    pub fn has_checked(&mut self) {
        self.last_check = seconds_since_1970();
    }

    pub fn is_check_due(&self, every: Duration) -> bool {
        let now = seconds_since_1970();
        let was_clock_set_back = self.last_check > now;
        was_clock_set_back || now - self.last_check >= every.as_secs()
    }
}

fn seconds_since_1970() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// The sections of `changelog` after version `seen`, up to `current`. With more than one, each
/// keeps its heading.
pub fn news(changelog: &str, seen: &Version, current: &Version) -> String {
    let sections: Vec<(&str, &str)> = changelog
        .split("\n## ")
        .skip(1)
        .filter_map(|section| section.split_once('\n'))
        .filter(|(heading, _)| {
            Version::parse(heading.trim())
                .is_ok_and(|version| version > *seen && version <= *current)
        })
        .collect();
    if let [(_, text)] = sections[..] {
        return text.trim().to_owned();
    }
    let mut news = String::new();
    for (version, text) in sections {
        news.push_str(&format!("## {}\n\n{}\n\n", version.trim(), text.trim()));
    }
    news.truncate(news.trim_end().len());
    news
}
