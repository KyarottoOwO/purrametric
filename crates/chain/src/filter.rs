//! EQ bands and the filters they turn into.
//!
//! Every band becomes one to four second-order sections in Andrew Simper's trapezoidal
//! state-variable form (cytomic.com, "SvfLinearTrapOptimised2"). Its responses equal the RBJ cookbook
//! biquads that Equalizer APO uses, but it stays stable while its parameters move, so a band can
//! be dragged without clicks.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use serde::{Deserialize, Serialize};

pub const MAX_BANDS: usize = 64;
pub const MAX_SECTIONS: usize = 4;

pub const MIN_FREQ: f32 = 10.0;
pub const MAX_FREQ: f32 = 24_000.0;
pub const MAX_GAIN: f32 = 30.0;
pub const MIN_Q: f32 = 0.05;
pub const MAX_Q: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum FilterKind {
    LowCut,
    LowShelf,
    Bell,
    HighShelf,
    HighCut,
    Notch,
    BandPass,
}

impl FilterKind {
    pub const ALL: [FilterKind; 7] = [
        FilterKind::LowCut,
        FilterKind::LowShelf,
        FilterKind::Bell,
        FilterKind::HighShelf,
        FilterKind::HighCut,
        FilterKind::Notch,
        FilterKind::BandPass,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FilterKind::LowCut => "Low cut",
            FilterKind::LowShelf => "Low shelf",
            FilterKind::Bell => "Bell",
            FilterKind::HighShelf => "High shelf",
            FilterKind::HighCut => "High cut",
            FilterKind::Notch => "Notch",
            FilterKind::BandPass => "Band pass",
        }
    }

    pub fn has_gain(self) -> bool {
        matches!(
            self,
            FilterKind::LowShelf | FilterKind::Bell | FilterKind::HighShelf
        )
    }

    pub fn has_slope(self) -> bool {
        matches!(self, FilterKind::LowCut | FilterKind::HighCut)
    }

    pub fn from_index(index: u32) -> Option<FilterKind> {
        FilterKind::ALL.get(index as usize).copied()
    }
}

/// How steep a cut is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum Slope {
    #[default]
    #[serde(rename = "12")]
    Db12,
    #[serde(rename = "24")]
    Db24,
    #[serde(rename = "36")]
    Db36,
    #[serde(rename = "48")]
    Db48,
}

impl Slope {
    pub const ALL: [Slope; 4] = [Slope::Db12, Slope::Db24, Slope::Db36, Slope::Db48];

    pub fn db_per_octave(self) -> u32 {
        self.sections() as u32 * 12
    }

    pub fn from_index(index: u32) -> Option<Slope> {
        Slope::ALL.get(index as usize).copied()
    }

    fn sections(self) -> usize {
        self as usize + 1
    }
}

/// Which channels of a stereo device a band works on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Side {
    #[default]
    Both,
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Both, Side::Left, Side::Right];

    pub fn includes(self, channel: usize) -> bool {
        match self {
            Side::Both => true,
            Side::Left => channel == 0,
            Side::Right => channel == 1,
        }
    }

    pub fn from_index(index: u32) -> Option<Side> {
        Side::ALL.get(index as usize).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Band {
    pub kind: FilterKind,
    /// Hz.
    pub freq: f32,
    /// dB. Only for kinds that have a gain.
    pub gain: f32,
    pub q: f32,
    /// Only for cuts.
    pub slope: Slope,
    pub side: Side,
    pub enabled: bool,
}

impl Default for Band {
    fn default() -> Self {
        Band::new(FilterKind::Bell, 1000.0, 0.0, 1.0)
    }
}

impl Band {
    pub const fn new(kind: FilterKind, freq: f32, gain: f32, q: f32) -> Band {
        Band {
            kind,
            freq,
            gain,
            q,
            slope: Slope::Db12,
            side: Side::Both,
            enabled: true,
        }
    }

    pub const fn with_slope(mut self, slope: Slope) -> Band {
        self.slope = slope;
        self
    }

    /// The same band with every value inside the range the filters are stable in. Values that
    /// aren't numbers become the default.
    pub fn sanitized(self) -> Band {
        let clean = |value: f32, low: f32, high: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                fallback
            }
        };
        Band {
            freq: clean(self.freq, MIN_FREQ, MAX_FREQ, 1000.0),
            gain: clean(self.gain, -MAX_GAIN, MAX_GAIN, 0.0),
            q: clean(self.q, MIN_Q, MAX_Q, 1.0),
            ..self
        }
    }

    pub fn sections(&self, sample_rate: f64) -> Sections {
        let band = self.sanitized();
        // The bilinear transform has no room above Nyquist; just below it is close enough to
        // "outside of what this device can play".
        let freq = f64::from(band.freq).min(sample_rate * 0.49);
        let tan = (PI * freq / sample_rate).tan();
        let q = f64::from(band.q);
        let amp = 10f64.powf(f64::from(band.gain) / 40.0);

        let mut sections = Sections::default();
        match band.kind {
            FilterKind::Bell => {
                let k = 1.0 / (q * amp);
                sections.push(Section::new(tan, k, 1.0, k * (amp * amp - 1.0), 0.0));
            }
            FilterKind::LowShelf => {
                let k = 1.0 / q;
                let g = tan / amp.sqrt();
                sections.push(Section::new(g, k, 1.0, k * (amp - 1.0), amp * amp - 1.0));
            }
            FilterKind::HighShelf => {
                let k = 1.0 / q;
                let g = tan * amp.sqrt();
                let top = amp * amp;
                sections.push(Section::new(g, k, top, k * (1.0 - amp) * amp, 1.0 - top));
            }
            FilterKind::Notch => {
                let k = 1.0 / q;
                sections.push(Section::new(tan, k, 1.0, -k, 0.0));
            }
            FilterKind::BandPass => {
                let k = 1.0 / q;
                sections.push(Section::new(tan, k, 0.0, k, 0.0));
            }
            FilterKind::LowCut | FilterKind::HighCut => {
                let is_low_cut = band.kind == FilterKind::LowCut;
                for q in cut_qs(band.slope, q) {
                    let k = 1.0 / q;
                    sections.push(if is_low_cut {
                        Section::new(tan, k, 1.0, -k, -1.0)
                    } else {
                        Section::new(tan, k, 0.0, 0.0, 1.0)
                    });
                }
            }
        }
        sections
    }
}

/// The Q of each section of a Butterworth cut. `q` lifts the last one, so it shapes the corner by
/// the same amount at every slope, and 0.707 is always the flat Butterworth response.
fn cut_qs(slope: Slope, q: f64) -> impl Iterator<Item = f64> {
    let count = slope.sections();
    let order = 2 * count;
    (0..count).map(move |i| {
        let angle = PI * (2 * i + 1) as f64 / (2 * order) as f64;
        let butterworth = 1.0 / (2.0 * angle.cos());
        if i + 1 == count {
            butterworth * q / FRAC_1_SQRT_2
        } else {
            butterworth
        }
    })
}

/// One second-order filter: the input, band and low outputs of a state-variable filter mixed by
/// `m0`, `m1` and `m2`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub g: f64,
    pub k: f64,
    pub m0: f64,
    pub m1: f64,
    pub m2: f64,
}

impl Section {
    fn new(g: f64, k: f64, m0: f64, m1: f64, m2: f64) -> Section {
        Section { g, k, m0, m1, m2 }
    }

    /// This filter, passing everything through unchanged.
    pub fn neutral(self) -> Section {
        Section {
            m0: 1.0,
            m1: 0.0,
            m2: 0.0,
            ..self
        }
    }

    /// The squared magnitude at `tan(pi * f / sample_rate)`.
    pub fn power_at(&self, warped: f64) -> f64 {
        let w = warped / self.g;
        let (re, im) = (1.0 - w * w, self.k * w);
        let (num_re, num_im) = (self.m0 * re + self.m2, self.m0 * im + self.m1 * w);
        (num_re * num_re + num_im * num_im) / (re * re + im * im)
    }
}

/// Up to [`MAX_SECTIONS`] filters in a row, without a heap allocation.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sections {
    filters: [Option<Section>; MAX_SECTIONS],
}

impl Sections {
    fn push(&mut self, section: Section) {
        let free = self.filters.iter_mut().find(|slot| slot.is_none());
        *free.expect("no slope needs more than MAX_SECTIONS") = Some(section);
    }

    pub fn iter(&self) -> impl Iterator<Item = &Section> {
        self.filters.iter().flatten()
    }

    pub fn get(&self, index: usize) -> Option<Section> {
        self.filters.get(index).copied().flatten()
    }
}

/// Works out what a set of bands does to each frequency.
pub struct Response {
    sample_rate: f64,
    sections: Vec<Section>,
}

impl Response {
    pub fn new<'a>(bands: impl IntoIterator<Item = &'a Band>, sample_rate: f64) -> Response {
        let sections = (bands.into_iter().filter(|band| band.enabled))
            .flat_map(|band| {
                let sections = band.sections(sample_rate);
                (0..MAX_SECTIONS).filter_map(move |i| sections.get(i))
            })
            .collect();
        Response {
            sample_rate,
            sections,
        }
    }

    pub fn db_at(&self, freq: f64) -> f64 {
        let warped = (PI * freq.min(self.sample_rate * 0.499) / self.sample_rate).tan();
        let power: f64 = self.sections.iter().map(|s| s.power_at(warped)).product();
        10.0 * power.max(1e-20).log10()
    }

    /// The highest boost anywhere between 20 Hz and 20 kHz, and never less than 0 dB.
    pub fn peak_db(&self) -> f64 {
        const STEPS: u32 = 480;
        (0..=STEPS)
            .map(|i| self.db_at(20.0 * 1000f64.powf(f64::from(i) / f64::from(STEPS))))
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn db(band: Band, freq: f64) -> f64 {
        Response::new(&[band], RATE).db_at(freq)
    }

    /// The RBJ cookbook's biquad, worked out independently.
    fn cookbook_db(kind: FilterKind, f0: f64, gain: f64, q: f64, freq: f64) -> f64 {
        let a = 10f64.powf(gain / 40.0);
        let w0 = 2.0 * PI * f0 / RATE;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let root = 2.0 * a.sqrt() * alpha;
        let (b, d) = match kind {
            FilterKind::Bell => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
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
            FilterKind::LowCut => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            FilterKind::HighCut => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            FilterKind::Notch => (
                [1.0, -2.0 * cos, 1.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            FilterKind::BandPass => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
        };
        let w = 2.0 * PI * freq / RATE;
        let power = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re * re + im * im
        };
        10.0 * (power(b) / power(d)).max(1e-20).log10()
    }

    #[test]
    fn every_kind_matches_the_cookbook_biquad() {
        for kind in FilterKind::ALL {
            for (f0, gain, q) in [(80.0, 6.0, 0.7), (1000.0, -9.5, 2.0), (12_000.0, 12.0, 0.4)] {
                let band = Band::new(kind, f0 as f32, gain as f32, q as f32);
                for freq in [25.0, 90.0, 700.0, 3000.0, 11_000.0, 19_000.0] {
                    let expected = cookbook_db(kind, f0, gain, f64::from(q as f32), freq);
                    let actual = db(band, freq);
                    assert!(
                        (actual - expected).abs() < 1e-3 || expected < -100.0,
                        "{kind:?} f0={f0} gain={gain} q={q} at {freq} Hz: {actual} != {expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn steeper_cuts_fall_by_their_slope_and_stay_flat_above() {
        for slope in Slope::ALL {
            let cut = Band::new(
                FilterKind::LowCut,
                1000.0,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
            )
            .with_slope(slope);
            let per_octave = db(cut, 400.0) - db(cut, 200.0);
            assert!((per_octave - f64::from(slope.db_per_octave())).abs() < 0.3);
            assert!((db(cut, 1000.0) + 3.01).abs() < 0.02);
            assert!(db(cut, 10_000.0).abs() < 0.01);
        }
    }

    #[test]
    fn broken_values_are_made_safe() {
        let band = Band::new(FilterKind::Bell, f32::NAN, f32::INFINITY, -3.0);
        assert!(db(band, 1000.0).is_finite());
    }
}
