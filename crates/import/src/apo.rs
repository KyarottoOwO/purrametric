//! Reads Equalizer APO's configuration language, which AutoEq and Room EQ Wizard write as well.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

use chain::{Eq, Side};

use crate::curve::Curve;
use crate::draft::{Channels, Draft};
use crate::filter::{self, Parsed};
use crate::text::leading_number;
use crate::{Reader, left_out};

const MAX_INCLUDE_DEPTH: usize = 10;
/// Each device a file has settings for becomes a preset of its own.
const MAX_SECTIONS: usize = 9;

/// The settings a file has for one device, or for all.
struct Section {
    /// The devices it is for, as the file words it.
    device: Option<String>,
    is_for_microphones: bool,
    draft: Draft,
}

/// Part of a preset, before it has its full name.
pub struct Outcome {
    /// Tells apart what one file has for several devices.
    pub addition: Option<String>,
    pub eq: Eq,
}

#[derive(Clone, Copy)]
struct Condition {
    is_met: bool,
    /// An earlier branch was taken, or it can't be known whether one should be.
    is_settled: bool,
}

pub struct Config<'a> {
    reader: &'a mut Reader,
    /// The first one is for all devices.
    sections: Vec<Section>,
    /// The ones the current line is for.
    active: Vec<usize>,
    device: Option<String>,
    is_for_microphones: bool,
    conditions: Vec<Condition>,
    open_files: Vec<PathBuf>,
    has_settings: bool,
}

impl<'a> Config<'a> {
    pub fn new(reader: &'a mut Reader) -> Config<'a> {
        Config {
            reader,
            sections: vec![Section {
                device: None,
                is_for_microphones: false,
                draft: Draft::new(),
            }],
            active: vec![0],
            device: None,
            is_for_microphones: false,
            conditions: Vec::new(),
            open_files: Vec::new(),
            has_settings: false,
        }
    }

    pub fn leave_out(&mut self, what: &'static str) {
        self.reader.leave_out(what);
    }

    /// Runs the lines of `file`, which other files are included relative to.
    pub fn run(&mut self, file: &Path, text: &str) -> Result<(), String> {
        let channels: Vec<Channels> = self.sections.iter().map(|s| s.draft.channels).collect();
        let (device, is_for_microphones) = (self.device.clone(), self.is_for_microphones);
        let outer_conditions = std::mem::take(&mut self.conditions);
        self.open_files.push(file.to_owned());

        for line in text.lines() {
            self.run_line(line)?;
        }

        self.open_files.pop();
        self.conditions = outer_conditions;
        (self.device, self.is_for_microphones) = (device, is_for_microphones);
        self.activate_sections();
        for (index, section) in self.sections.iter_mut().enumerate() {
            section.draft.channels = *channels.get(index).unwrap_or(&channels[0]);
        }
        Ok(())
    }

    pub fn run_line(&mut self, line: &str) -> Result<(), String> {
        let Some((key, value)) = line.split_once(':') else {
            return Ok(());
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "device" => {
                self.select_device(value);
                return Ok(());
            }
            "if" | "elseif" | "else" | "endif" => {
                self.change_condition(&key, value);
                return Ok(());
            }
            _ => {}
        }
        if self.conditions.last().is_some_and(|c| !c.is_met) {
            return Ok(());
        }
        match key.as_str() {
            "eval" => self.leave_out(left_out::CALCULATIONS),
            "include" => self.include(value)?,
            "stage" => self.select_stage(value),
            "channel" => {
                let channels = channels_named(value);
                self.change(|draft| draft.channels = channels);
            }
            "copy" => self.copy(value),
            "delay" => self.leave_out(left_out::DELAYS),
            "convolution" => self.leave_out(left_out::CONVOLUTION),
            "vstplugin" => self.leave_out(left_out::PLUGINS),
            "loudnesscorrection" => self.leave_out(left_out::LOUDNESS),
            "preamp" | "graphiceq" | "filtercurve" => {
                if value.contains('`') {
                    self.leave_out(left_out::CALCULATIONS);
                } else if key == "preamp" {
                    self.preamp(value);
                } else {
                    self.points(value);
                }
            }
            _ if is_filter(&key) => {
                if value.contains('`') {
                    self.leave_out(left_out::CALCULATIONS);
                } else {
                    self.filter(value);
                }
            }
            _ => {}
        }
        if self.sections.iter().any(|section| section.draft.is_full()) {
            return Err("It has more filters than any sound needs.".into());
        }
        Ok(())
    }

    /// Whether anything was found that could be used, even if it does nothing.
    pub fn has_settings(&self) -> bool {
        self.has_settings
    }

    pub fn finish(self) -> Vec<Outcome> {
        let Config {
            reader, sections, ..
        } = self;
        let count = sections.len();
        let mut outcomes = Vec::with_capacity(count);
        for (index, section) in sections.into_iter().enumerate() {
            if count > 1 && section.draft.is_empty() {
                continue;
            }
            let finished = section.draft.finish();
            if finished.lost_detail {
                reader.leave_out(left_out::DETAIL);
            }
            if finished.lost_level {
                reader.leave_out(left_out::EXTREMES);
            }
            let devices = section
                .device
                .map(|device| short_device_name(&device, index));
            let addition = match (devices, section.is_for_microphones) {
                (Some(device), true) => Some(format!("{device} microphone")),
                (None, true) => Some("microphones".into()),
                (device, false) => device,
            };
            outcomes.push(Outcome {
                addition,
                eq: finished.eq,
            });
        }
        if let [only] = outcomes.as_mut_slice() {
            only.addition = None;
        }
        outcomes
    }

    fn change(&mut self, change: impl Fn(&mut Draft)) {
        for &index in &self.active {
            change(&mut self.sections[index].draft);
        }
    }

    /// Changes the drafts for the sides the current channels are on.
    fn change_sides(&mut self, change: impl Fn(&mut Draft, Side)) {
        self.has_settings = true;
        let mut is_elsewhere = false;
        for &index in &self.active {
            let draft = &mut self.sections[index].draft;
            match draft.channels.side() {
                Some(side) => change(draft, side),
                None => is_elsewhere |= draft.channels.surround,
            }
        }
        if is_elsewhere {
            self.leave_out(left_out::SURROUND_SPEAKERS);
        }
    }

    fn select_device(&mut self, pattern: &str) {
        let is_all = pattern.is_empty()
            || (pattern.split(';')).any(|words| words.trim().eq_ignore_ascii_case("all"));
        self.device = (!is_all).then(|| pattern.to_owned());
        self.activate_sections();
    }

    fn select_stage(&mut self, stages: &str) {
        self.is_for_microphones = stages.eq_ignore_ascii_case("capture");
        self.activate_sections();
    }

    fn activate_sections(&mut self) {
        let (device, is_for_microphones) = (self.device.clone(), self.is_for_microphones);
        let is_known = (self.sections.iter()).any(|section| {
            section.device == device && section.is_for_microphones == is_for_microphones
        });
        if !is_known {
            let origin = self
                .sections
                .iter()
                .position(|section| section.device == device && !section.is_for_microphones)
                .unwrap_or(0);
            if self.sections.len() < MAX_SECTIONS {
                let draft = self.sections[origin].draft.clone();
                self.sections.push(Section {
                    device: device.clone(),
                    is_for_microphones,
                    draft,
                });
            } else {
                self.leave_out(left_out::MORE_DEVICES);
            }
        }
        self.active = (self.sections.iter().enumerate())
            .filter(|(_, section)| {
                (device.is_none() || section.device == device)
                    && (!is_for_microphones || section.is_for_microphones)
            })
            .map(|(index, _)| index)
            .collect();
    }

    fn change_condition(&mut self, key: &str, expression: &str) {
        let is_skipping = |c: Option<&Condition>| c.is_some_and(|c| !c.is_met);
        if key == "endif" {
            self.conditions.pop();
            return;
        }
        if key == "if" {
            let is_unreachable = is_skipping(self.conditions.last());
            self.conditions.push(Condition {
                is_met: false,
                is_settled: is_unreachable,
            });
        }
        let Some(condition) = self.conditions.last_mut() else {
            return;
        };
        if condition.is_settled {
            condition.is_met = false;
            return;
        }
        let answer = if key == "else" {
            Some(true)
        } else {
            constant_answer(expression)
        };
        *condition = Condition {
            is_met: answer == Some(true),
            is_settled: answer != Some(false),
        };
        if answer.is_none() {
            self.leave_out(left_out::CONDITIONS);
        }
    }

    fn include(&mut self, name: &str) -> Result<(), String> {
        let parent = self.open_files.last().and_then(|file| file.parent());
        let path = parent.and_then(|parent| included_path(parent, name));
        let path = path.and_then(|path| fs::canonicalize(path).ok());
        let is_open = |path: &PathBuf| self.open_files.contains(path);
        let is_usable =
            |path: &PathBuf| !is_open(path) && self.open_files.len() <= MAX_INCLUDE_DEPTH;
        let Some(path) = path.filter(is_usable) else {
            self.leave_out(left_out::INCLUDES);
            return Ok(());
        };
        match self.reader.read_text(&path) {
            Ok(text) => self.run(&path, &text),
            Err(_) => {
                self.leave_out(left_out::INCLUDES);
                Ok(())
            }
        }
    }

    fn preamp(&mut self, value: &str) {
        match leading_number(value) {
            Some((0.0, _)) => self.has_settings = true,
            Some((db, _)) => self.change_sides(|draft, side| draft.change_level(side, db)),
            None => self.leave_out(left_out::UNREADABLE),
        }
    }

    fn points(&mut self, value: &str) {
        match Curve::through(points_in(value)) {
            Some(curve) => self.change_sides(|draft, side| draft.add_curve(side, &curve)),
            None => self.leave_out(left_out::UNREADABLE),
        }
    }

    fn filter(&mut self, value: &str) {
        match filter::parse(value) {
            Parsed::Band { band, is_clamped } => {
                self.change_sides(|draft, side| draft.add_band(side, band));
                if is_clamped && band.enabled {
                    self.leave_out(left_out::EXTREMES);
                }
            }
            Parsed::Nothing => self.has_settings = true,
            Parsed::AllPass => self.leave_out(left_out::ALL_PASS),
            Parsed::Coefficients => self.leave_out(left_out::COEFFICIENTS),
            Parsed::Unknown => self.leave_out(left_out::UNREADABLE),
        }
    }

    /// Understands only channels that are made louder or quieter, not mixed.
    fn copy(&mut self, value: &str) {
        for assignment in value.split_whitespace() {
            match level_change(assignment) {
                Some((Some(side), db)) => {
                    self.has_settings = true;
                    self.change(|draft| draft.change_level(side, db));
                }
                Some((None, _)) => {}
                None => self.leave_out(left_out::MIXING),
            }
        }
    }
}

/// "Filter" and "Filter 12", but not "Filters are for" in a note somebody wrote.
fn is_filter(key: &str) -> bool {
    key.strip_prefix("filter").is_some_and(|number| {
        (number.trim().chars()).all(|c| c.is_ascii_digit() || c.is_ascii_whitespace())
    })
}

/// What `expression` is without knowing anything about the device.
fn constant_answer(expression: &str) -> Option<bool> {
    match expression.to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn channels_named(names: &str) -> Channels {
    let mut channels = Channels {
        left: false,
        right: false,
        surround: false,
    };
    for name in names.split_whitespace() {
        match name.to_ascii_uppercase().as_str() {
            "ALL" => return Channels::ALL,
            "L" | "1" => channels.left = true,
            "R" | "2" => channels.right = true,
            "C" | "LFE" | "SUB" | "RL" | "RR" | "RC" | "SL" | "SR" => channels.surround = true,
            number => channels.surround |= number.parse::<u8>().is_ok(),
        }
    }
    channels
}

/// For "L=0.5*L" the left side and -6 dB. `None` when it does anything else than that.
fn level_change(assignment: &str) -> Option<(Option<Side>, f64)> {
    const SILENCE_DB: f64 = -1000.0;
    let (target, source) = assignment.split_once('=')?;
    let db = match source.split_once('*') {
        Some((factor, channel)) if channel.eq_ignore_ascii_case(target) => {
            let (factor, unit) = leading_number(factor)?;
            if unit.eq_ignore_ascii_case("db") {
                factor
            } else if unit.is_empty() && factor >= 0.0 {
                (20.0 * factor.log10()).max(SILENCE_DB)
            } else {
                return None;
            }
        }
        None if source.eq_ignore_ascii_case(target) => 0.0,
        None if source.starts_with('0') && source.parse() == Ok(0.0) => SILENCE_DB,
        _ => return None,
    };
    Some((channels_named(target).side(), db))
}

/// Reads "20 -1.5; 25 -2" and what Audacity exports: `f0="20" f1="25" v0="-1.5" v1="-2"`.
fn points_in(text: &str) -> Vec<(f64, f64)> {
    let number = |text: &str| leading_number(text).map(|(value, _)| value);
    let pair = |freq: &str, gain: &str| Some((number(freq)?, number(gain)?));
    if text.contains("f0=") {
        return audacity_points(text);
    }
    if !text.contains(';') {
        let words: Vec<&str> = text.split_whitespace().collect();
        let (pairs, _) = words.as_chunks();
        return pairs
            .iter()
            .filter_map(|[freq, gain]| pair(freq, gain))
            .collect();
    }
    (text.split(';'))
        .filter_map(|point| {
            let mut words = point.split_whitespace();
            let first = words.next()?;
            match words.next() {
                Some(second) => pair(first, second),
                None => first
                    .split_once(',')
                    .and_then(|(freq, gain)| pair(freq, gain)),
            }
        })
        .collect()
}

fn audacity_points(text: &str) -> Vec<(f64, f64)> {
    let mut freqs = HashMap::new();
    let mut gains = Vec::new();
    for word in text.split_whitespace() {
        let Some((name, value)) = word.split_once('=') else {
            continue;
        };
        let Some((value, _)) = leading_number(value.trim_matches('"')) else {
            continue;
        };
        if let Some(index) = name.strip_prefix('f') {
            freqs.insert(index, value);
        } else if let Some(index) = name.strip_prefix('v') {
            gains.push((index, value));
        }
    }
    (gains.into_iter())
        .filter_map(|(index, gain)| Some((*freqs.get(index)?, gain)))
        .collect()
}

/// Where an included file is. `None` for devices, and for other computers unless the file that
/// includes it is there too: Windows would sign in to any computer a file names.
fn included_path(folder: &Path, name: &str) -> Option<PathBuf> {
    let folder = std::path::absolute(folder).ok()?;
    let path = std::path::absolute(folder.join(name)).ok()?;
    let is_local = matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    let is_near = path.components().next() == folder.components().next();
    (is_local || is_near).then_some(path)
}

/// The words of a device pattern without its technical id.
fn short_device_name(pattern: &str, index: usize) -> String {
    const LONGEST: usize = 60;
    let words: Vec<&str> = (pattern.split_whitespace())
        .filter(|word| !word.contains('{'))
        .collect();
    let name: String = words.join(" ").chars().take(LONGEST).collect();
    if name.is_empty() {
        format!("device {index}")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn included_files_stay_on_this_computer() {
        let folder = Path::new(r"C:\config");
        let path = |name| included_path(folder, name);
        assert_eq!(path("a.txt"), Some(r"C:\config\a.txt".into()));
        assert_eq!(path(r"sub\..\a.txt"), Some(r"C:\config\a.txt".into()));
        assert_eq!(path(r"D:\a.txt"), Some(r"D:\a.txt".into()));
        for elsewhere in [
            r"\\server\share\a.txt",
            r"\\.\pipe\a",
            "NUL",
            r"\\?\UNC\server\share\a",
        ] {
            assert_eq!(path(elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn copies_that_only_change_the_level_are_told_apart() {
        let (side, db) = level_change("L=0.5*L").unwrap();
        assert_eq!(side, Some(Side::Left));
        assert!((db + 6.02).abs() < 0.01);
        assert_eq!(level_change("R=-3dB*R"), Some((Some(Side::Right), -3.0)));
        assert_eq!(level_change("C=0.5*C").unwrap().0, None);
        for mixing in ["L=R", "L=L+0.5*R", "L=-1*L", "L=2", "nonsense"] {
            assert_eq!(level_change(mixing), None, "{mixing}");
        }
    }
}
