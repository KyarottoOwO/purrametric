//! Turns a curve given as points into a few bands.
//!
//! Bands are added where the curve is missed most, and after each addition all of them are moved
//! together to the least squared error (Levenberg-Marquardt).

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use chain::filter::Response;
use chain::{Band, FilterKind};

const SAMPLE_RATE: f64 = 48_000.0;
const LOW: f64 = 20.0;
const STEPS_PER_OCTAVE: f64 = 24.0;
/// Up to 20 kHz.
const STEPS: usize = 240;

/// Outside of this the ear and most speakers forgive more, and so does the fit.
const STRICT: std::ops::RangeInclusive<f64> = 30.0..=16_000.0;
const LENIENT_WEIGHT: f64 = 0.4;

const GOOD_ENOUGH_DB: f64 = 0.4;
const BANDS_AT_ONCE: usize = 3;
/// While there are bands to come, and for the last touch.
const ROUGH_ROUNDS: usize = 5;
const FINE_ROUNDS: usize = 14;
/// Real curves need about ten. More only makes hopeless ones take longer.
const MAX_FITTED: usize = 24;
/// Keeps neighbouring bands from fighting each other with huge opposite gains.
const GAIN_COST: f64 = 0.002;
const LOUDEST_DB: f64 = 60.0;

const PARAMS_PER_BAND: usize = 3;
/// Range of ln(Hz), dB and ln(Q).
const BOUNDS: [(f64, f64); PARAMS_PER_BAND] = [(2.8, 9.98), (-24.0, 24.0), (-1.9, 2.4)];

/// dB at evenly spread frequencies between 20 Hz and 20 kHz.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve(Box<[f64; STEPS]>);

pub struct Fit {
    /// dB for all frequencies alike.
    pub level: f64,
    pub bands: Vec<Band>,
    /// dB, between 30 Hz and 16 kHz.
    pub worst_error: f64,
}

fn freq_at(step: usize) -> f64 {
    LOW * 2f64.powf(step as f64 / STEPS_PER_OCTAVE)
}

impl Curve {
    pub fn flat() -> Curve {
        Curve(Box::new([0.0; STEPS]))
    }

    /// Straight lines between the points on a logarithmic frequency scale and level outside of
    /// them, as in Equalizer APO. `None` without a usable point.
    pub fn through(mut points: Vec<(f64, f64)>) -> Option<Curve> {
        points.retain(|(freq, gain)| *freq > 0.0 && freq.is_finite() && gain.is_finite());
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (first, last) = (*points.first()?, *points.last()?);
        let mut right = 0;
        let gains = std::array::from_fn(|step| {
            let freq = freq_at(step);
            while right < points.len() && points[right].0 < freq {
                right += 1;
            }
            let gain = match right {
                0 => first.1,
                _ if right == points.len() => last.1,
                _ => {
                    let (from, to) = (points[right - 1], points[right]);
                    let share = (freq / from.0).ln() / (to.0 / from.0).ln();
                    from.1 + share * (to.1 - from.1)
                }
            };
            gain.clamp(-LOUDEST_DB, LOUDEST_DB)
        });
        Some(Curve(Box::new(gains)))
    }

    pub fn add(&mut self, other: &Curve) {
        for (gain, more) in self.0.iter_mut().zip(other.0.iter()) {
            *gain = (*gain + more).clamp(-LOUDEST_DB, LOUDEST_DB);
        }
    }

    pub fn add_bands<'a>(&mut self, bands: impl IntoIterator<Item = &'a Band>) {
        let response = Response::new(bands, SAMPLE_RATE);
        let more = std::array::from_fn(|step| response.db_at(freq_at(step)));
        self.add(&Curve(Box::new(more)));
    }

    pub fn is_close_to(&self, other: &Curve) -> bool {
        (self.0.iter().zip(other.0.iter())).all(|(a, b)| (a - b).abs() < 0.01)
    }

    /// The fewest bands, up to `max_bands`, that follow this curve closely.
    pub fn fit(&self, max_bands: usize) -> Fit {
        let max_bands = max_bands.min(MAX_FITTED);
        let grid = Grid::new();
        let mut model = Model::level(median(&self.0[..]));
        let mut worst = grid.worst(&model.errors(self, &grid));
        if worst > GOOD_ENOUGH_DB && max_bands >= 2 {
            model.add_shelves();
            model.refine(self, &grid, ROUGH_ROUNDS);
            worst = grid.worst(&model.errors(self, &grid));
        }
        while worst > GOOD_ENOUGH_DB && model.kinds.len() < max_bands {
            let room = (max_bands - model.kinds.len()).min(BANDS_AT_ONCE);
            model.add_bells(&model.errors(self, &grid), &grid, room);
            model.refine(self, &grid, ROUGH_ROUNDS);
            worst = grid.worst(&model.errors(self, &grid));
        }
        let mut finer = model.clone();
        finer.refine(self, &grid, FINE_ROUNDS);
        let error = grid.worst(&finer.errors(self, &grid));
        if error < worst {
            (model, worst) = (finer, error);
        }
        while let Some(mut simpler) = model.without_weakest(&grid) {
            simpler.refine(self, &grid, ROUGH_ROUNDS);
            let error = grid.worst(&simpler.errors(self, &grid));
            if error > worst.max(GOOD_ENOUGH_DB) {
                break;
            }
            (model, worst) = (simpler, error);
        }
        let mut bands = model.bands();
        bands.sort_by(|a, b| a.freq.total_cmp(&b.freq));
        Fit {
            level: model.params[0],
            bands,
            worst_error: worst,
        }
    }
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

struct Grid {
    /// tan(pi * f / sample rate), which filters see instead of the frequency.
    warped: [f64; STEPS],
    weights: [f64; STEPS],
}

impl Grid {
    fn new() -> Grid {
        Grid {
            warped: std::array::from_fn(|step| (PI * freq_at(step) / SAMPLE_RATE).tan()),
            weights: std::array::from_fn(|step| match STRICT.contains(&freq_at(step)) {
                true => 1.0,
                false => LENIENT_WEIGHT,
            }),
        }
    }

    fn worst(&self, errors: &[f64; STEPS]) -> f64 {
        (errors.iter().enumerate())
            .filter(|(step, _)| STRICT.contains(&freq_at(*step)))
            .map(|(_, error)| error.abs())
            .fold(0.0, f64::max)
    }

    fn gains_of(&self, band: &Band) -> [f64; STEPS] {
        let sections = band.sections(SAMPLE_RATE);
        std::array::from_fn(|step| {
            let power: f64 = (sections.iter())
                .map(|section| section.power_at(self.warped[step]))
                .product();
            10.0 * power.max(1e-20).log10()
        })
    }
}

#[derive(Clone)]
struct Model {
    kinds: Vec<FilterKind>,
    /// The level, then ln(Hz), dB and ln(Q) of each band.
    params: Vec<f64>,
}

impl Model {
    fn level(level: f64) -> Model {
        Model {
            kinds: Vec::new(),
            params: vec![level],
        }
    }

    fn push(&mut self, kind: FilterKind, freq: f64, gain: f64, q: f64) {
        self.kinds.push(kind);
        let values = [freq.ln(), gain, q.ln()];
        let bounded = values.iter().zip(BOUNDS);
        (self.params).extend(bounded.map(|(value, (low, high))| value.clamp(low, high)));
    }

    fn band(&self, index: usize) -> Band {
        let at = 1 + index * PARAMS_PER_BAND;
        band_of(self.kinds[index], &self.params[at..at + PARAMS_PER_BAND])
    }

    fn bands(&self) -> Vec<Band> {
        (0..self.kinds.len()).map(|i| self.band(i)).collect()
    }

    fn errors(&self, target: &Curve, grid: &Grid) -> [f64; STEPS] {
        let mut errors: [f64; STEPS] = std::array::from_fn(|i| target.0[i] - self.params[0]);
        for index in 0..self.kinds.len() {
            for (error, gain) in errors.iter_mut().zip(grid.gains_of(&self.band(index))) {
                *error -= gain;
            }
        }
        errors
    }

    fn add_shelves(&mut self) {
        self.push(FilterKind::LowShelf, 110.0, 0.0, FRAC_1_SQRT_2);
        self.push(FilterKind::HighShelf, 7000.0, 0.0, FRAC_1_SQRT_2);
    }

    /// Puts bells on the widest and highest bumps the model misses.
    fn add_bells(&mut self, errors: &[f64; STEPS], grid: &Grid, count: usize) {
        let mut is_taken = [false; STEPS];
        for _ in 0..count {
            let loudness = |step: usize| errors[step].abs() * grid.weights[step];
            let peak = (0..STEPS)
                .filter(|step| !is_taken[*step])
                .max_by(|a, b| loudness(*a).total_cmp(&loudness(*b)));
            let Some(peak) = peak.filter(|peak| loudness(*peak) > GOOD_ENOUGH_DB / 2.0) else {
                return;
            };
            let gain = errors[peak];
            let is_part = |step: &usize| errors[*step] * gain.signum() > gain.abs() / 2.0;
            let above = (peak..STEPS).take_while(is_part).count();
            let below = (0..peak).rev().take_while(is_part).count();
            is_taken[peak - below..peak + above].fill(true);
            let octaves = (above + below) as f64 / STEPS_PER_OCTAVE;
            let q = 2f64.powf(octaves / 2.0) / (2f64.powf(octaves) - 1.0);
            self.push(FilterKind::Bell, freq_at(peak), gain, q);
        }
    }

    fn without_weakest(&self, grid: &Grid) -> Option<Model> {
        let effect = |index: usize| {
            (grid.gains_of(&self.band(index)).iter())
                .fold(0.0, |most: f64, gain| most.max(gain.abs()))
        };
        let (weakest, _) = (0..self.kinds.len())
            .map(|index| (index, effect(index)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let mut rest = self.clone();
        rest.kinds.remove(weakest);
        let at = 1 + weakest * PARAMS_PER_BAND;
        rest.params.drain(at..at + PARAMS_PER_BAND);
        Some(rest)
    }

    fn cost(&self, errors: &[f64; STEPS], grid: &Grid) -> f64 {
        let misses: f64 = (errors.iter().zip(&grid.weights))
            .map(|(error, weight)| (error * weight).powi(2))
            .sum();
        let gains = self.params.iter().skip(2).step_by(PARAMS_PER_BAND);
        misses + GAIN_COST * gains.map(|gain| gain * gain).sum::<f64>()
    }

    fn refine(&mut self, target: &Curve, grid: &Grid, max_rounds: usize) {
        let mut errors = self.errors(target, grid);
        let mut cost = self.cost(&errors, grid);
        let mut damping = 0.01;
        for _ in 0..max_rounds {
            let slopes = self.slopes(grid);
            let (matrix, pull) = self.normal_equations(&slopes, &errors);
            let better = (0..5).find_map(|_| {
                let moved = self.moved_by(solve(&matrix, &pull, damping)?);
                let new_errors = moved.errors(target, grid);
                let new_cost = moved.cost(&new_errors, grid);
                if new_cost < cost {
                    damping = (damping * 0.3).max(1e-6);
                    return Some((moved, new_errors, new_cost));
                }
                damping *= 5.0;
                None
            });
            let Some((moved, new_errors, new_cost)) = better else {
                return;
            };
            let has_settled = new_cost > cost * 0.99;
            (*self, errors, cost) = (moved, new_errors, new_cost);
            if has_settled {
                return;
            }
        }
    }

    /// How much every frequency's weighted gain changes with each parameter.
    fn slopes(&self, grid: &Grid) -> Vec<[f64; STEPS]> {
        const NUDGES: [f64; PARAMS_PER_BAND] = [1e-3, 1e-2, 1e-3];
        let mut slopes = Vec::with_capacity(self.params.len());
        slopes.push(grid.weights);
        let (bands, _) = self.params[1..].as_chunks::<PARAMS_PER_BAND>();
        for (kind, params) in self.kinds.iter().copied().zip(bands) {
            let here = grid.gains_of(&band_of(kind, params));
            for (param, nudge) in NUDGES.into_iter().enumerate() {
                let mut nudged = *params;
                nudged[param] += nudge;
                let there = grid.gains_of(&band_of(kind, &nudged));
                slopes.push(std::array::from_fn(|i| {
                    (there[i] - here[i]) / nudge * grid.weights[i]
                }));
            }
        }
        slopes
    }

    fn normal_equations(
        &self,
        slopes: &[[f64; STEPS]],
        errors: &[f64; STEPS],
    ) -> (Vec<Vec<f64>>, Vec<f64>) {
        let dot = |a: &[f64; STEPS], b: &[f64; STEPS]| -> f64 {
            a.iter().zip(b).map(|(a, b)| a * b).sum()
        };
        let weights = &slopes[0];
        let weighted: [f64; STEPS] = std::array::from_fn(|i| errors[i] * weights[i]);
        let mut matrix: Vec<Vec<f64>> = (0..slopes.len())
            .map(|row| {
                (0..=row)
                    .map(|column| dot(&slopes[row], &slopes[column]))
                    .collect()
            })
            .collect();
        let mut pull: Vec<f64> = slopes.iter().map(|slope| dot(slope, &weighted)).collect();
        for at in (2..slopes.len()).step_by(PARAMS_PER_BAND) {
            matrix[at][at] += GAIN_COST;
            pull[at] -= GAIN_COST * self.params[at];
        }
        (matrix, pull)
    }

    fn moved_by(&self, step: Vec<f64>) -> Model {
        let mut moved = self.clone();
        for (at, (param, change)) in moved.params.iter_mut().zip(step).enumerate() {
            let (low, high) = match at {
                0 => (-LOUDEST_DB, LOUDEST_DB),
                _ => BOUNDS[(at - 1) % PARAMS_PER_BAND],
            };
            *param = (*param + change).clamp(low, high);
        }
        moved
    }
}

fn band_of(kind: FilterKind, params: &[f64]) -> Band {
    let (freq, gain, q) = (params[0].exp(), params[1], params[2].exp());
    Band::new(kind, freq as f32, gain as f32, q as f32)
}

/// Solves `matrix * x = right` by Cholesky decomposition. `matrix` is the lower half of a symmetric
/// one, and `damping` shortens the step.
fn solve(matrix: &[Vec<f64>], right: &[f64], damping: f64) -> Option<Vec<f64>> {
    let size = right.len();
    let mut lower = matrix.to_vec();
    let mut x = right.to_vec();
    for row in 0..size {
        lower[row][row] = matrix[row][row] * (1.0 + damping) + 1e-9;
        let (above, below) = lower.split_at_mut(row);
        let current = &mut below[0];
        for column in 0..row {
            let done = dot_until(current, &above[column], column);
            current[column] = (current[column] - done) / above[column][column];
        }
        let rest = current[row] - dot_until(current, current, row);
        if rest.is_nan() || rest <= 0.0 {
            return None;
        }
        current[row] = rest.sqrt();
        x[row] = (x[row] - dot_until(current, &x, row)) / current[row];
    }
    for row in (0..size).rev() {
        let done: f64 = (row + 1..size).map(|i| lower[i][row] * x[i]).sum();
        x[row] = (x[row] - done) / lower[row][row];
    }
    Some(x)
}

fn dot_until(a: &[f64], b: &[f64], end: usize) -> f64 {
    a[..end].iter().zip(&b[..end]).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worst_miss(target: &Curve, fit: &Fit) -> f64 {
        let mut made = Curve(Box::new([fit.level; STEPS]));
        made.add_bands(&fit.bands);
        let misses: [f64; STEPS] = std::array::from_fn(|i| target.0[i] - made.0[i]);
        Grid::new().worst(&misses)
    }

    #[test]
    fn simple_curves_need_few_bands() {
        let level = Curve::through(vec![(1000.0, -4.0)]).unwrap();
        let fit = level.fit(32);
        assert!(fit.bands.is_empty() && (fit.level + 4.0).abs() < 1e-9);

        let mut shelf = Curve::flat();
        shelf.add_bands(&[Band::new(FilterKind::LowShelf, 120.0, 6.0, 0.7)]);
        let fit = shelf.fit(32);
        assert!(fit.bands.len() <= 2, "{} bands", fit.bands.len());
        assert!(worst_miss(&shelf, &fit) < GOOD_ENOUGH_DB);
    }

    #[test]
    fn a_curve_with_many_corners_is_followed() {
        let points = [
            (20.0, 4.0),
            (60.0, 5.5),
            (150.0, -1.0),
            (400.0, -3.0),
            (900.0, 0.5),
            (1500.0, 2.5),
            (2600.0, -4.0),
            (3500.0, 1.5),
            (5000.0, -2.0),
            (6500.0, -7.0),
            (8200.0, 0.0),
            (10_000.0, 3.0),
            (20_000.0, -6.0),
        ];
        let curve = Curve::through(points.to_vec()).unwrap();
        let fit = curve.fit(32);
        assert!((worst_miss(&curve, &fit) - fit.worst_error).abs() < 0.01);
        assert!(fit.worst_error < 0.6, "{} dB off", fit.worst_error);
    }

    #[test]
    fn wild_curves_end_and_stay_inside_the_limits() {
        let saw = |i: u32| {
            (
                20.0 * f64::from(i),
                if i.is_multiple_of(2) { 1e9 } else { -1e9 },
            )
        };
        let curve = Curve::through((0..1000).map(saw).collect()).unwrap();
        let fit = curve.fit(20);
        assert!(fit.bands.len() <= 20 && fit.worst_error.is_finite());
        assert_eq!(Curve::through(vec![(f64::NAN, 1.0), (-5.0, 1.0)]), None);
    }
}
