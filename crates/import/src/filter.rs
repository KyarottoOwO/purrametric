//! One `Filter:` line of Equalizer APO or Room EQ Wizard, as a band of ours.
//!
//! What the numbers mean was checked against Equalizer APO's configuration reference and the RBJ
//! cookbook, which both programs follow.

use std::f64::consts::{FRAC_1_SQRT_2, LN_2, PI};

use chain::filter::{MAX_FREQ, MAX_GAIN, MAX_Q, MIN_FREQ, MIN_Q};
use chain::{Band, FilterKind};

use crate::text::{leading_freq, leading_number};

/// A bandwidth in octaves makes a slightly different filter at every sample rate. This is the most
/// common one.
const SAMPLE_RATE: f64 = 48_000.0;

/// What Equalizer APO uses when a shelf has neither a Q nor a slope.
const DEFAULT_SHELF_SLOPE: f64 = 0.9;
const DEFAULT_NOTCH_Q: f64 = 30.0;

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Band {
        band: Band,
        /// Its values had to be brought into the range our filters have.
        is_clamped: bool,
    },
    /// An unused slot.
    Nothing,
    AllPass,
    Coefficients,
    Unknown,
}

#[derive(Clone, Copy)]
enum Width {
    Q(f64),
    Octaves(f64),
    /// 1 is the steepest shelf without a bump.
    ShelfSlope(f64),
}

/// `text` is what comes after "Filter 1:".
pub fn parse(text: &str) -> Parsed {
    let text = text.trim_start().to_ascii_lowercase();
    let (is_on, rest) = if let Some(rest) = text.strip_prefix("on") {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix("off") {
        (false, rest)
    } else {
        return Parsed::Unknown;
    };
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let (name, values) = rest.split_at(end);
    let kind = match name {
        "pk" | "peq" | "modal" | "pa" => FilterKind::Bell,
        "lp" | "lpq" => FilterKind::HighCut,
        "hp" | "hpq" => FilterKind::LowCut,
        "bp" => FilterKind::BandPass,
        "ls" | "lsc" | "lsq" => FilterKind::LowShelf,
        "hs" | "hsc" | "hsq" => FilterKind::HighShelf,
        "no" => FilterKind::Notch,
        "none" | "" => return Parsed::Nothing,
        "ap" if is_on => return Parsed::AllPass,
        "iir" if is_on => return Parsed::Coefficients,
        _ if is_on => return Parsed::Unknown,
        _ => return Parsed::Nothing,
    };
    let is_centered = name.ends_with('c');
    match band(kind, is_centered, values) {
        Some((band, is_clamped)) => Parsed::Band {
            band: Band {
                enabled: is_on,
                ..band
            },
            is_clamped,
        },
        None => Parsed::Unknown,
    }
}

fn band(kind: FilterKind, is_centered: bool, values: &str) -> Option<(Band, bool)> {
    let is_shelf = matches!(kind, FilterKind::LowShelf | FilterKind::HighShelf);
    let mut freq = after(values, "fc", leading_freq).filter(|freq| *freq > 0.0)?;
    let gain = after(values, "gain", leading_number);
    let gain = if kind.has_gain() { gain? } else { 0.0 };
    let width = width(kind, is_shelf, values)?;

    if is_shelf && !is_centered {
        let steepness = match width {
            Some(Width::ShelfSlope(slope)) => Some(1.0 / slope),
            Some(Width::Q(q)) => Some(steepness_of_q(q, gain)),
            _ => None,
        };
        if let Some(steepness) = steepness {
            let shift = 10f64.powf(gain.abs() / 80.0 * steepness);
            freq = match kind {
                FilterKind::LowShelf => freq * shift,
                _ => freq / shift,
            };
        }
    }
    let q = match width {
        Some(Width::Q(q)) => q,
        Some(Width::Octaves(octaves)) => q_of_octaves(octaves, freq),
        Some(Width::ShelfSlope(slope)) => q_of_steepness(1.0 / slope, gain)?,
        None if is_shelf => q_of_steepness(1.0 / DEFAULT_SHELF_SLOPE, gain)?,
        None if kind == FilterKind::Notch => DEFAULT_NOTCH_Q,
        None => FRAC_1_SQRT_2,
    };
    let is_clamped = gain.abs() > f64::from(MAX_GAIN)
        || !(f64::from(MIN_Q)..=f64::from(MAX_Q)).contains(&q)
        || !(f64::from(MIN_FREQ)..=f64::from(MAX_FREQ)).contains(&freq);
    let band = Band::new(kind, freq as f32, gain as f32, q as f32);
    Some((band.sanitized(), is_clamped))
}

/// `None` when a bell has no width, or when any width is negative, which no program accepts.
fn width(kind: FilterKind, is_shelf: bool, values: &str) -> Option<Option<Width>> {
    let slope = leading_number(values)
        .filter(|(_, rest)| is_shelf && rest.trim_start().starts_with("db"))
        .map(|(db_per_octave, _)| db_per_octave / 12.0);
    let octaves = || {
        let octaves = after(values, "bw", |rest| {
            leading_number(rest.trim_start().strip_prefix("oct")?)
        });
        let sixtieths = || after(values, "bw/60", leading_number).map(|n| n / 60.0);
        octaves.or_else(sixtieths).filter(|_| !is_shelf)
    };
    let width = (slope.map(Width::ShelfSlope))
        .or_else(|| octaves().map(Width::Octaves))
        .or_else(|| after(values, "q", leading_number).map(Width::Q));
    match width {
        Some(Width::Q(n) | Width::Octaves(n) | Width::ShelfSlope(n)) if n < 0.0 => None,
        Some(Width::Q(n) | Width::Octaves(n) | Width::ShelfSlope(n)) if n > 0.0 => Some(width),
        _ if kind == FilterKind::Bell => None,
        _ => Some(None),
    }
}

/// What `read` makes of the text after the word `name`.
fn after<T>(text: &str, name: &str, read: impl Fn(&str) -> Option<(T, &str)>) -> Option<T> {
    text.match_indices(name)
        .filter(|(at, _)| {
            text[..*at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace)
        })
        .find_map(|(at, _)| read(&text[at + name.len()..]))
        .map(|(value, _)| value)
}

fn q_of_octaves(octaves: f64, freq: f64) -> f64 {
    let w = 2.0 * PI * freq.min(SAMPLE_RATE * 0.49) / SAMPLE_RATE;
    0.5 / (LN_2 / 2.0 * octaves * w / w.sin()).sinh()
}

/// `steepness` is one divided by the cookbook's shelf slope S. `None` for slopes so steep that no
/// filter has them.
fn q_of_steepness(steepness: f64, gain: f64) -> Option<f64> {
    let amp = 10f64.powf(gain / 40.0);
    let inverse_squared = (amp + 1.0 / amp) * (steepness - 1.0) + 2.0;
    (inverse_squared > 0.0).then(|| inverse_squared.sqrt().recip())
}

fn steepness_of_q(q: f64, gain: f64) -> f64 {
    let amp = 10f64.powf(gain / 40.0);
    (1.0 / (q * q) - 2.0) / (amp + 1.0 / amp) + 1.0
}

#[cfg(test)]
mod tests {
    use chain::filter::Response;

    use super::*;

    fn parsed(text: &str) -> Band {
        match parse(text) {
            Parsed::Band { band, .. } => band,
            other => panic!("{text}: {other:?}"),
        }
    }

    /// The RBJ cookbook's shelves and bell in the form that takes S or a bandwidth.
    fn cookbook_db(kind: FilterKind, f0: f64, gain: f64, width: Width, freq: f64) -> f64 {
        let a = 10f64.powf(gain / 40.0);
        let w0 = 2.0 * PI * f0 / SAMPLE_RATE;
        let (sin, cos) = w0.sin_cos();
        let alpha = match width {
            Width::Q(q) => sin / (2.0 * q),
            Width::Octaves(octaves) => sin * (LN_2 / 2.0 * octaves * w0 / sin).sinh(),
            Width::ShelfSlope(s) => sin / 2.0 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).sqrt(),
        };
        let root = 2.0 * a.sqrt() * alpha;
        let (b, d) = match kind {
            FilterKind::LowShelf => (
                [
                    a * ((a + 1.0) - (a - 1.0) * cos + root),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - root),
                ],
                [
                    (a + 1.0) + (a - 1.0) * cos + root,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - root,
                ],
            ),
            FilterKind::HighShelf => (
                [
                    a * ((a + 1.0) + (a - 1.0) * cos + root),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - root),
                ],
                [
                    (a + 1.0) - (a - 1.0) * cos + root,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - root,
                ],
            ),
            _ => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
        };
        let w = 2.0 * PI * freq / SAMPLE_RATE;
        let power = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re * re + im * im
        };
        10.0 * (power(b) / power(d)).log10()
    }

    #[test]
    fn widths_and_slopes_sound_as_they_did() {
        // How far a corner frequency is from the center, for 6 dB at S = 0.5 and at Q 0.6.
        let corner_shift = |steepness: f64| 10f64.powf(6.0 / 80.0 * steepness);
        let q_steepness = steepness_of_q(0.6, 6.0);
        let cases = [
            (
                "ON PK Fc 900 Hz Gain 6 dB BW Oct 0.5",
                cookbook(FilterKind::Bell, 900.0, 6.0, Width::Octaves(0.5)),
            ),
            (
                "ON PA Fc 9000Hz ( 9000 +1 ) Gain -9.5dB BW/60 90.0",
                cookbook(FilterKind::Bell, 9000.0, -9.5, Width::Octaves(1.5)),
            ),
            (
                "ON LSC 10.8 dB Fc 300 Hz Gain 6 dB",
                cookbook(FilterKind::LowShelf, 300.0, 6.0, Width::ShelfSlope(0.9)),
            ),
            (
                "ON LS Fc 300 Hz Gain 6 dB",
                cookbook(FilterKind::LowShelf, 300.0, 6.0, Width::ShelfSlope(0.9)),
            ),
            (
                "ON HSC Fc 5000 Hz Gain -6 dB Q 0.6",
                cookbook(FilterKind::HighShelf, 5000.0, -6.0, Width::Q(0.6)),
            ),
            (
                "ON LS 6dB Fc 300 Hz Gain 6 dB",
                cookbook(
                    FilterKind::LowShelf,
                    300.0 * corner_shift(2.0),
                    6.0,
                    Width::ShelfSlope(0.5),
                ),
            ),
            (
                "ON HS Fc 5000 Hz Gain 6 dB Q 0.6",
                cookbook(
                    FilterKind::HighShelf,
                    5000.0 / corner_shift(q_steepness),
                    6.0,
                    Width::Q(0.6),
                ),
            ),
        ];
        for (line, expected) in cases {
            let response = Response::new(&[parsed(line)], SAMPLE_RATE);
            for (freq, expected) in expected {
                let actual = response.db_at(freq);
                assert!(
                    (actual - expected).abs() < 1e-3,
                    "{line} at {freq} Hz: {actual} != {expected}"
                );
            }
        }
    }

    fn cookbook(kind: FilterKind, f0: f64, gain: f64, width: Width) -> Vec<(f64, f64)> {
        [30.0, 200.0, 440.0, 1000.0, 4000.0, 7000.0, 15_000.0]
            .map(|freq| (freq, cookbook_db(kind, f0, gain, width, freq)))
            .to_vec()
    }

    #[test]
    fn odd_lines_are_told_apart() {
        assert_eq!(parse(" ON  None"), Parsed::Nothing);
        assert_eq!(parse("ON AP Fc 900 Hz Q 0.7"), Parsed::AllPass);
        assert_eq!(parse("ON PK Fc 900 Hz Gain 3 dB"), Parsed::Unknown);
        assert_eq!(parse("ON PK Fc 900 Hz Gain 3 dB Q -1"), Parsed::Unknown);
        assert_eq!(parse("ON LSC 90 dB Fc 90 Hz Gain 20 dB"), Parsed::Unknown);
        assert_eq!(parse("fc"), Parsed::Unknown);
        let off = parsed("OFF PK Fc 1.250 Hz Gain -3,5 dB Q 2");
        assert_eq!((off.enabled, off.freq, off.gain), (false, 1250.0, -3.5));
        let notch = parsed("on no fc 50hz");
        assert_eq!((notch.kind, notch.q), (FilterKind::Notch, 30.0));
    }
}
