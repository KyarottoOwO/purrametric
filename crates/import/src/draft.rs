//! What a device's sound goes through while a file is read, and the EQ it ends up as.

use std::f64::consts::FRAC_1_SQRT_2;

use chain::filter::{MAX_BANDS, MAX_GAIN};
use chain::{Band, Eq, FilterKind, Side, Slope};

use crate::curve::Curve;

/// More filters than anybody uses on purpose. Reading stops there.
pub const MAX_FILTERS: usize = 1000;
/// With more bands than this next to a curve, all of it is fitted as one curve.
const ROOMY: usize = MAX_BANDS / 2;
const QUIETEST_DB: f64 = -100.0;
/// A fitted curve this far off is worth telling about.
const AUDIBLE_DB: f64 = 1.5;

const SIDES: [Side; 2] = [Side::Left, Side::Right];

/// Which channels the following lines are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Channels {
    pub left: bool,
    pub right: bool,
    pub surround: bool,
}

impl Channels {
    pub const ALL: Channels = Channels {
        left: true,
        right: true,
        surround: true,
    };

    pub fn side(self) -> Option<Side> {
        match (self.left, self.right) {
            (true, true) => Some(Side::Both),
            (true, false) => Some(Side::Left),
            (false, true) => Some(Side::Right),
            (false, false) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub channels: Channels,
    /// dB for left and right.
    levels: [f64; 2],
    bands: Vec<Band>,
    curves: [Option<Curve>; 2],
    curve_count: usize,
}

pub struct Finished {
    pub eq: Eq,
    pub lost_detail: bool,
    pub lost_level: bool,
}

impl Draft {
    pub fn new() -> Draft {
        Draft {
            channels: Channels::ALL,
            levels: [0.0; 2],
            bands: Vec::new(),
            curves: [None, None],
            curve_count: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bands.is_empty() && self.curves == [None, None] && self.levels == [0.0; 2]
    }

    pub fn is_full(&self) -> bool {
        self.bands.len() + self.curve_count >= MAX_FILTERS
    }

    pub fn change_level(&mut self, side: Side, db: f64) {
        for (channel, level) in self.levels.iter_mut().enumerate() {
            if side.includes(channel) {
                *level = (*level + db).clamp(-1e4, 1e4);
            }
        }
    }

    pub fn add_band(&mut self, side: Side, band: Band) {
        self.bands.push(Band { side, ..band });
    }

    pub fn add_curve(&mut self, side: Side, curve: &Curve) {
        self.curve_count += 1;
        for (channel, sum) in self.curves.iter_mut().enumerate() {
            if side.includes(channel) {
                sum.get_or_insert_with(Curve::flat).add(curve);
            }
        }
    }

    pub fn finish(mut self) -> Finished {
        self.bands = join_cascades(join_sides(self.bands));
        let is_crowded = self.bands.len() >= MAX_BANDS
            || (self.bands.len() > ROOMY && self.curves != [None, None]);
        if is_crowded {
            self.bands.retain(|band| band.enabled);
        }
        if is_crowded && self.bands.len() > ROOMY {
            self.turn_bands_into_curves();
        }
        let worst_error = self.turn_curves_into_bands();

        let [left, right] = self.levels.map(|level| level.max(QUIETEST_DB));
        let level = left.max(right);
        let difference = (left - right).abs();
        if difference > 0.01 {
            let quieter = if left < right {
                Side::Left
            } else {
                Side::Right
            };
            self.bands.push(whole_range(quieter, -difference));
        }
        Finished {
            eq: Eq {
                enabled: true,
                preamp: level as f32,
                auto_preamp: false,
                bands: self.bands,
            },
            lost_detail: worst_error > AUDIBLE_DB,
            lost_level: difference > f64::from(MAX_GAIN),
        }
    }

    fn turn_bands_into_curves(&mut self) {
        for (channel, sum) in self.curves.iter_mut().enumerate() {
            let heard = self.bands.iter().filter(|band| band.side.includes(channel));
            sum.get_or_insert_with(Curve::flat).add_bands(heard);
        }
        self.bands.clear();
    }

    fn turn_curves_into_bands(&mut self) -> f64 {
        // One is kept free for the difference between left and right.
        let room = MAX_BANDS - 1 - self.bands.len();
        let curves = match std::mem::take(&mut self.curves) {
            [Some(left), Some(right)] if left.is_close_to(&right) => vec![(Side::Both, left)],
            both => (SIDES.into_iter().zip(both))
                .filter_map(|(side, curve)| Some((side, curve?)))
                .collect(),
        };
        let mut worst_error: f64 = 0.0;
        for (side, curve) in &curves {
            let fit = curve.fit(room / curves.len());
            self.change_level(*side, fit.level);
            self.bands.extend(fit.bands.iter().map(|band| Band {
                side: *side,
                ..*band
            }));
            worst_error = worst_error.max(fit.worst_error);
        }
        worst_error
    }
}

/// A band that changes everything one can hear by the same amount.
fn whole_range(side: Side, db: f64) -> Band {
    // Of all Qs this one is closest to level from 20 Hz up: within 0.2 dB for 10 dB.
    const LEVEL_Q: f32 = 0.8;
    let band = Band::new(FilterKind::HighShelf, 10.0, db as f32, LEVEL_Q);
    Band { side, ..band }.sanitized()
}

/// Makes one band out of two that do the same on the left and on the right.
fn join_sides(bands: Vec<Band>) -> Vec<Band> {
    let mut joined: Vec<Band> = Vec::with_capacity(bands.len());
    for band in bands {
        let other_side = match band.side {
            Side::Both => None,
            Side::Left => Some(Side::Right),
            Side::Right => Some(Side::Left),
        };
        let twin = other_side.map(|side| Band { side, ..band });
        match joined.iter_mut().find(|known| Some(**known) == twin) {
            Some(known) => known.side = Side::Both,
            None => joined.push(band),
        }
    }
    joined
}

/// Makes one steep cut out of the row of gentle ones other programs need for it.
fn join_cascades(bands: Vec<Band>) -> Vec<Band> {
    let mut left = bands;
    let mut joined = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let first = left[0];
        let row: Vec<usize> = (0..left.len())
            .filter(|&at| {
                first.kind.has_slope()
                    && Band {
                        q: left[at].q,
                        ..first
                    } == left[at]
            })
            .collect();
        let steep = [Slope::Db48, Slope::Db36, Slope::Db24]
            .into_iter()
            .find_map(|slope| steep_cut(&left, &row, slope));
        match steep {
            Some((band, mut used)) => {
                joined.push(band);
                used.sort_unstable();
                for at in used.into_iter().rev() {
                    left.remove(at);
                }
            }
            None => joined.push(left.remove(0)),
        }
    }
    joined
}

/// A steep cut and which of `bands` it replaces. Its last section may have any Q, the others have
/// to be the Butterworth ones that `Band::sections` makes.
fn steep_cut(bands: &[Band], row: &[usize], slope: Slope) -> Option<(Band, Vec<usize>)> {
    let sections = slope.db_per_octave() as usize / 12;
    if row.len() < sections {
        return None;
    }
    let mut spare = row.to_vec();
    let mut used = Vec::with_capacity(sections);
    let butterworth_q = |i: usize| {
        let angle = std::f64::consts::PI * (2 * i + 1) as f64 / (4 * sections) as f64;
        0.5 / angle.cos()
    };
    for i in 0..sections - 1 {
        let wanted = butterworth_q(i);
        let at = (spare.iter())
            .position(|&band| (f64::from(bands[band].q) / wanted - 1.0).abs() < 0.002)?;
        used.push(spare.remove(at));
    }
    let last_q = butterworth_q(sections - 1);
    let distance = |band: usize| (f64::from(bands[band].q) / last_q).ln().abs();
    let last = (spare.iter().copied()).min_by(|a, b| distance(*a).total_cmp(&distance(*b)))?;
    used.push(last);
    let q = f64::from(bands[last].q) / last_q * FRAC_1_SQRT_2;
    let band = Band {
        q: q as f32,
        slope,
        ..bands[last]
    };
    (band.sanitized() == band).then_some((band, used))
}

#[cfg(test)]
mod tests {
    use chain::filter::Response;

    use super::*;

    fn cut(q: f64) -> Band {
        Band::new(FilterKind::LowCut, 90.0, 0.0, q as f32)
    }

    fn assert_same_sound(before: &[Band], after: &[Band]) {
        let (before, after) = (Response::new(before, 48e3), Response::new(after, 48e3));
        for freq in [30.0, 70.0, 95.0, 300.0, 5000.0] {
            assert!((before.db_at(freq) - after.db_at(freq)).abs() < 0.02);
        }
    }

    #[test]
    fn rows_of_cuts_become_one_steep_cut() {
        let bell = Band::new(FilterKind::Bell, 900.0, 3.0, 1.0);
        let eighth_order = [2.562_915, 0.509_796, 0.899_976, 0.601_345].map(cut);
        let bands = [&eighth_order[..2], &[bell], &eighth_order[2..]].concat();
        let joined = join_cascades(bands.clone());
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].slope, Slope::Db48);
        assert_same_sound(&bands, &joined);

        let linkwitz_riley = vec![cut(FRAC_1_SQRT_2); 2];
        assert_eq!(join_cascades(linkwitz_riley.clone()), linkwitz_riley);
    }

    #[test]
    fn too_many_bands_become_a_curve() {
        let mut draft = Draft::new();
        for i in 0..90 {
            let freq = 25.0 * 1.07f32.powi(i);
            draft.add_band(Side::Both, Band::new(FilterKind::Bell, freq, 0.5, 3.0));
        }
        let before = draft.bands.clone();
        let Finished { eq, .. } = draft.finish();
        assert!(eq.bands.len() < MAX_BANDS);
        let (before, after) = (Response::new(&before, 48e3), Response::new(&eq.bands, 48e3));
        for freq in [50.0, 400.0, 3000.0, 12_000.0] {
            let after = after.db_at(freq) + f64::from(eq.preamp);
            assert!((before.db_at(freq) - after).abs() < 0.6);
        }
    }
}
