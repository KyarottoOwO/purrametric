use crate::math::{NARROW, WIDE, add_products, dot, mul_add, relu, sigmoid, tanh};
use crate::weights::Weights;

/// Sound features hold this many values for each step in frequency, next to each other.
pub const WIDTH: usize = 64;
pub type Cell = [f32; WIDTH];

/// Stored in panels of [`WIDE`] and then [`NARROW`] outputs, each with one row per input.
pub struct Matrix {
    inputs: usize,
    outputs: usize,
    panels: Box<[f32]>,
}

impl Matrix {
    /// The file has one row per output.
    pub fn read(weights: &mut Weights, outputs: usize, inputs: usize) -> Matrix {
        let rows = weights.take(outputs * inputs);
        let mut panels = Vec::with_capacity(outputs.next_multiple_of(NARROW) * inputs);
        let mut first = 0;
        while first < outputs {
            let width = panel_width(outputs - first);
            for input in 0..inputs {
                panels.extend((first..first + width).map(|output| {
                    if output < outputs {
                        rows[output * inputs + input]
                    } else {
                        0.0
                    }
                }));
            }
            first += width;
        }
        Matrix {
            inputs,
            outputs,
            panels: panels.into(),
        }
    }

    /// Adds the product with `inputs` to `outputs`.
    #[inline(always)]
    pub fn add_to<const FMA: bool>(&self, inputs: &[f32], outputs: &mut [f32]) {
        debug_assert_eq!((inputs.len(), outputs.len()), (self.inputs, self.outputs));
        let (wide, rest) = outputs.as_chunks_mut::<WIDE>();
        let (wide_panels, narrow_panels) = (self.panels).split_at(wide.len() * WIDE * self.inputs);
        for (outputs, panel) in wide
            .iter_mut()
            .zip(wide_panels.chunks_exact(WIDE * self.inputs))
        {
            add_products::<FMA, WIDE>(panel, inputs, outputs);
        }
        let panels = narrow_panels.chunks_exact(NARROW * self.inputs);
        for (outputs, panel) in rest.chunks_mut(NARROW).zip(panels) {
            let mut padded = [0.0; NARROW];
            padded[..outputs.len()].copy_from_slice(outputs);
            add_products::<FMA, NARROW>(panel, inputs, &mut padded);
            outputs.copy_from_slice(&padded[..outputs.len()]);
        }
    }
}

fn panel_width(outputs_left: usize) -> usize {
    if outputs_left >= WIDE { WIDE } else { NARROW }
}

pub struct Linear {
    matrix: Matrix,
    bias: Box<[f32]>,
}

impl Linear {
    pub fn read(weights: &mut Weights, outputs: usize, inputs: usize) -> Linear {
        Linear {
            matrix: Matrix::read(weights, outputs, inputs),
            bias: weights.take(outputs),
        }
    }

    #[inline(always)]
    pub fn run<const FMA: bool>(&self, inputs: &[f32], outputs: &mut [f32]) {
        outputs.copy_from_slice(&self.bias);
        self.matrix.add_to::<FMA>(inputs, outputs);
    }
}

/// Connects each part of the input only with the same part of the output.
pub struct Grouped {
    groups: Box<[Matrix]>,
    bias: Box<[f32]>,
}

impl Grouped {
    /// `outputs` and `inputs` are per group.
    pub fn read(weights: &mut Weights, groups: usize, outputs: usize, inputs: usize) -> Grouped {
        Grouped {
            groups: (0..groups)
                .map(|_| Matrix::read(weights, outputs, inputs))
                .collect(),
            bias: weights.take(groups * outputs),
        }
    }

    #[inline(always)]
    pub fn run<const FMA: bool>(&self, inputs: &[f32], outputs: &mut [f32]) {
        outputs.copy_from_slice(&self.bias);
        let count = self.groups.len();
        let inputs = inputs.chunks_exact(inputs.len() / count);
        let outputs = outputs.chunks_exact_mut(outputs.len() / count);
        for ((group, inputs), outputs) in self.groups.iter().zip(inputs).zip(outputs) {
            group.add_to::<FMA>(inputs, outputs);
        }
    }

    #[inline(always)]
    pub fn run_relu<const FMA: bool>(&self, inputs: &[f32], outputs: &mut [f32]) {
        self.run::<FMA>(inputs, outputs);
        relu(outputs);
    }
}

/// `N` is the state's size, `GATES` three times that.
pub struct Gru<const N: usize, const GATES: usize> {
    input: Linear,
    recurrent: Linear,
}

impl<const N: usize, const GATES: usize> Gru<N, GATES> {
    pub fn read(weights: &mut Weights) -> Self {
        Gru {
            input: Linear::read(weights, GATES, N),
            recurrent: Linear::read(weights, GATES, N),
        }
    }

    #[inline(always)]
    pub fn step<const FMA: bool>(&self, input: &[f32; N], state: &mut [f32; N]) {
        let (mut new, mut old) = ([0.0; GATES], [0.0; GATES]);
        self.input.run::<FMA>(input, &mut new);
        self.recurrent.run::<FMA>(state, &mut old);
        let (new, _) = new.as_chunks::<N>();
        let (old, _) = old.as_chunks::<N>();
        for i in 0..N {
            let reset = sigmoid::<FMA>(new[0][i] + old[0][i]);
            let keep = sigmoid::<FMA>(new[1][i] + old[1][i]);
            let candidate = tanh::<FMA>(mul_add::<FMA>(reset, old[2][i], new[2][i]));
            state[i] = mul_add::<FMA>(keep, state[i] - candidate, candidate);
        }
    }
}

struct Normalization {
    scale: Box<[f32]>,
    bias: Box<[f32]>,
}

impl Normalization {
    fn read(weights: &mut Weights) -> Normalization {
        Normalization {
            scale: weights.take(WIDTH),
            bias: weights.take(WIDTH),
        }
    }

    /// Adds `change` to `cell` after normalizing it.
    #[inline(always)]
    fn add<const FMA: bool>(&self, change: &Cell, cell: &mut Cell) {
        let mean = dot::<FMA>(change, &[1.0; WIDTH]) / WIDTH as f32;
        let centered = change.map(|value| value - mean);
        let variance = dot::<FMA>(&centered, &centered) / WIDTH as f32;
        let factor = 1.0 / (variance + 1e-5).sqrt();
        let scales = self.scale.iter().zip(&self.bias);
        for ((value, centered), (scale, bias)) in cell.iter_mut().zip(centered).zip(scales) {
            *value += mul_add::<FMA>(centered * factor, *scale, *bias);
        }
    }
}

/// Goes through the frequencies in both directions, and then on in time for each of them.
pub struct DualPath {
    up: Gru<WIDTH, 192>,
    down: Gru<WIDTH, 192>,
    across_out: Linear,
    across_normalization: Normalization,
    along: Gru<WIDTH, 192>,
    along_out: Linear,
    along_normalization: Normalization,
}

impl DualPath {
    pub fn read(weights: &mut Weights) -> DualPath {
        DualPath {
            up: Gru::read(weights),
            down: Gru::read(weights),
            across_out: Linear::read(weights, WIDTH, 2 * WIDTH),
            across_normalization: Normalization::read(weights),
            along: Gru::read(weights),
            along_out: Linear::read(weights, WIDTH, WIDTH),
            along_normalization: Normalization::read(weights),
        }
    }

    /// `both` is room for the results of both directions.
    #[inline(always)]
    pub fn run<const FMA: bool>(
        &self,
        cells: &mut [Cell],
        states: &mut [Cell],
        both: &mut [[Cell; 2]],
    ) {
        let mut state = [0.0; WIDTH];
        for (cell, [up, _]) in cells.iter().zip(&mut *both) {
            self.up.step::<FMA>(cell, &mut state);
            *up = state;
        }
        state.fill(0.0);
        for (cell, [_, down]) in cells.iter().zip(&mut *both).rev() {
            self.down.step::<FMA>(cell, &mut state);
            *down = state;
        }
        for ((cell, state), both) in cells.iter_mut().zip(states).zip(&*both) {
            let mut change = [0.0; WIDTH];
            self.across_out.run::<FMA>(both.as_flattened(), &mut change);
            self.across_normalization.add::<FMA>(&change, cell);
            self.along.step::<FMA>(cell, state);
            self.along_out.run::<FMA>(state, &mut change);
            self.along_normalization.add::<FMA>(&change, cell);
        }
    }
}

/// Three neighbours in frequency, each of the [`WIDTH`] values by itself.
pub struct Neighbours {
    kernel: [Box<[f32]>; 3],
}

impl Neighbours {
    pub fn read(weights: &mut Weights) -> Neighbours {
        Neighbours {
            kernel: std::array::from_fn(|_| weights.take(WIDTH)),
        }
    }

    #[inline(always)]
    pub fn at<const FMA: bool>(&self, cells: &[Cell], middle: usize) -> Cell {
        let [below, here, above] = &self.kernel;
        let mut result = [0.0; WIDTH];
        multiply::<FMA>(here, &cells[middle], &mut result);
        if middle > 0 {
            multiply::<FMA>(below, &cells[middle - 1], &mut result);
        }
        if let Some(cell) = cells.get(middle + 1) {
            multiply::<FMA>(above, cell, &mut result);
        }
        result
    }
}

#[inline(always)]
fn multiply<const FMA: bool>(kernel: &[f32], cell: &Cell, sums: &mut Cell) {
    for ((sum, weight), value) in sums.iter_mut().zip(kernel).zip(cell) {
        *sum = mul_add::<FMA>(*weight, *value, *sum);
    }
}

/// Joins neighbours, leaving one step in frequency of every few.
pub struct Shrink {
    neighbours: Neighbours,
    mix: Linear,
}

impl Shrink {
    pub fn read(weights: &mut Weights) -> Shrink {
        Shrink {
            neighbours: Neighbours::read(weights),
            mix: Linear::read(weights, WIDTH, WIDTH),
        }
    }

    #[inline(always)]
    pub fn run<const FMA: bool>(&self, from: &[Cell], to: &mut [Cell]) {
        let stride = from.len() / to.len();
        for (i, cell) in to.iter_mut().enumerate() {
            let joined = self.neighbours.at::<FMA>(from, i * stride);
            self.mix.run::<FMA>(&joined, cell);
            relu(cell);
        }
    }
}

/// Undoes a [`Shrink`], with the help of what went into it.
pub struct Grow {
    shortcut: Shortcut,
    copies: Box<[Neighbours]>,
    mix: Linear,
}

impl Grow {
    pub fn read(weights: &mut Weights, copies: usize) -> Grow {
        Grow {
            shortcut: Shortcut::read(weights),
            copies: (0..copies).map(|_| Neighbours::read(weights)).collect(),
            mix: Linear::read(weights, WIDTH, WIDTH),
        }
    }

    #[inline(always)]
    pub fn run<const FMA: bool>(&self, from: &mut [Cell], earlier: &[Cell], to: &mut [Cell]) {
        self.shortcut.add_to::<FMA>(earlier, from);
        for (i, cells) in to.chunks_exact_mut(self.copies.len()).enumerate() {
            for (copy, cell) in self.copies.iter().zip(cells) {
                self.mix.run::<FMA>(&copy.at::<FMA>(from, i), cell);
                relu(cell);
            }
        }
    }
}

pub struct Shortcut {
    scale: Box<[f32]>,
    bias: Box<[f32]>,
}

impl Shortcut {
    pub fn read(weights: &mut Weights) -> Shortcut {
        Shortcut {
            scale: weights.take(WIDTH),
            bias: weights.take(WIDTH),
        }
    }

    #[inline(always)]
    pub fn add_to<const FMA: bool>(&self, from: &[Cell], to: &mut [Cell]) {
        for (to, from) in to.iter_mut().zip(from) {
            for (((to, from), scale), bias) in
                to.iter_mut().zip(from).zip(&self.scale).zip(&self.bias)
            {
                *to += mul_add::<FMA>(*from, *scale, *bias).max(0.0);
            }
        }
    }
}
