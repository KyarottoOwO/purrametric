use std::sync::OnceLock;

use realfft::num_complex::Complex32;

use crate::layers::{Cell, DualPath, Grouped, Grow, Gru, Linear, Matrix, Shortcut, Shrink, WIDTH};
use crate::math::{dot, relu, sigmoid, tanh};
use crate::weights::Weights;
use crate::{BINS, Spectrum};

/// Bins below 4.8 kHz, where the network repairs voices instead of only turning bins down.
pub const LOW_BINS: usize = 96;
/// How many frames the repair of one frame draws from.
pub const TAPS: usize = 5;
/// Frames that a repair waits for the masks of the frames it needs.
const FRAMES_HELD: usize = 3;
/// How much of the running averages is kept for the next frame.
const MEMORY: f32 = 0.98;

const EMBEDDING: usize = 512;
type LargeGru = Gru<256, 768>;

pub struct Filter {
    /// For the frame two before the newest.
    pub mask: [f32; BINS],
    /// For the frame four before the newest, from the oldest frame to the newest.
    pub repairs: [[Complex32; TAPS]; LOW_BINS],
}

/// What a stream needs of its own. The layers are shared by all of them.
pub struct Network {
    layers: &'static Layers,
    average_level: [f32; BINS],
    average_size: [f32; LOW_BINS],
    levels: [[f32; BINS]; 3],
    /// The real parts and then the imaginary ones.
    waves: [[[f32; LOW_BINS]; 2]; 3],
    level_states: [[Cell; 40]; 2],
    wave_states: [[Cell; 48]; 2],
    encoder_state: [f32; 256],
    mask_states: [[f32; 256]; 2],
    repair_states: [[f32; 256]; 2],
    repairs: [[[Complex32; TAPS]; LOW_BINS]; FRAMES_HELD],
    past_low: [[Cell; LOW_BINS]; TAPS],
    newest: usize,
    room: Room,
    filter: Filter,
}

/// Results on their way from layer to layer.
struct Room {
    level_480: [Cell; 480],
    level_160: [Cell; 160],
    level_80: [Cell; 80],
    level_40: [Cell; 40],
    level_paths: [Cell; 40],
    wave_48: [Cell; 48],
    both: [[Cell; 2]; 48],
    up_40: [Cell; 40],
    up_80: [Cell; 80],
    up_160: [Cell; 160],
    up_480: [Cell; 480],
}

struct Layers {
    first_level: Box<[f32]>,
    first_size: Box<[f32]>,
    level_range: Box<[f32]>,

    level_in: Linear,
    level_shrinks: [Shrink; 3],
    level_paths: [DualPath; 2],
    wave_in: Matrix,
    wave_mix: Linear,
    wave_shrink: Shrink,
    wave_paths: [DualPath; 2],
    wave_embedding: Grouped,
    level_embedding: Grouped,
    encoder_in: Grouped,
    encoder: LargeGru,
    encoder_out: Grouped,

    mask_in: Grouped,
    mask_memory: [LargeGru; 2],
    mask_out: Grouped,
    mask_spread: Grouped,
    grows: [Grow; 3],
    last_shortcut: Shortcut,
    last_kernel: Box<[f32]>,
    last_bias: f32,

    repair_in: Grouped,
    repair_memory: [LargeGru; 2],
    repair_shortcut: Grouped,
    repair_out: Grouped,
    repair_past: [Matrix; TAPS],
    repair_past_bias: Box<[f32]>,
}

impl Layers {
    fn shared() -> &'static Layers {
        static LAYERS: OnceLock<Layers> = OnceLock::new();
        LAYERS.get_or_init(|| {
            let mut weights = Weights::open();
            let layers = Layers::read(&mut weights);
            weights.finish();
            layers
        })
    }

    /// Fields are read in the order in which they are written here, which is that of the file.
    fn read(weights: &mut Weights) -> Layers {
        let w = weights;
        Layers {
            first_level: w.take(BINS),
            first_size: w.take(LOW_BINS),
            level_range: w.take(BINS),

            level_in: Linear::read(w, WIDTH, 9),
            level_shrinks: std::array::from_fn(|_| Shrink::read(w)),
            level_paths: std::array::from_fn(|_| DualPath::read(w)),
            wave_in: Matrix::read(w, WIDTH, 18),
            wave_mix: Linear::read(w, WIDTH, WIDTH),
            wave_shrink: Shrink::read(w),
            wave_paths: std::array::from_fn(|_| DualPath::read(w)),
            wave_embedding: Grouped::read(w, 32, 16, 96),
            level_embedding: Grouped::read(w, 32, 16, 80),
            encoder_in: Grouped::read(w, 16, 16, 64),
            encoder: Gru::read(w),
            encoder_out: Grouped::read(w, 16, 32, 16),

            mask_in: Grouped::read(w, 16, 16, 32),
            mask_memory: std::array::from_fn(|_| Gru::read(w)),
            mask_out: Grouped::read(w, 16, 32, 16),
            mask_spread: Grouped::read(w, 32, 80, 16),
            grows: [2, 2, 3].map(|copies| Grow::read(w, copies)),
            last_shortcut: Shortcut::read(w),
            last_kernel: w.take(3 * WIDTH),
            last_bias: w.take(1)[0],

            repair_in: Grouped::read(w, 8, 32, 64),
            repair_memory: std::array::from_fn(|_| Gru::read(w)),
            repair_shortcut: Grouped::read(w, 16, 16, 32),
            repair_out: Grouped::read(w, 16, 60, 16),
            repair_past: std::array::from_fn(|_| Matrix::read(w, 2 * TAPS, WIDTH)),
            repair_past_bias: w.take(2 * TAPS),
        }
    }
}

impl Network {
    pub fn new() -> Box<Network> {
        // Zeroed on the heap: at about 400 KB, building it on a stack could overflow a small one.
        // SAFETY: zero bytes are valid for every field but the reference, which is written before
        // anything can read it.
        let mut network = unsafe {
            let mut network = Box::<Network>::new_zeroed();
            (&raw mut (*network.as_mut_ptr()).layers).write(Layers::shared());
            network.assume_init()
        };
        network.reset();
        network
    }

    pub fn reset(&mut self) {
        self.average_level.copy_from_slice(&self.layers.first_level);
        self.average_size.copy_from_slice(&self.layers.first_size);
        self.levels.as_flattened_mut().fill(0.0);
        (self.waves.as_flattened_mut().as_flattened_mut()).fill(0.0);
        (self.level_states.as_flattened_mut().as_flattened_mut()).fill(0.0);
        (self.wave_states.as_flattened_mut().as_flattened_mut()).fill(0.0);
        self.encoder_state.fill(0.0);
        self.mask_states.as_flattened_mut().fill(0.0);
        self.repair_states.as_flattened_mut().fill(0.0);
        (self.repairs.as_flattened_mut().as_flattened_mut()).fill(Complex32::ZERO);
        (self.past_low.as_flattened_mut().as_flattened_mut()).fill(0.0);
    }

    pub fn run(&mut self, spectrum: &Spectrum) -> &Filter {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            // SAFETY: the processor has what the function needs.
            unsafe { self.run_with_avx2(spectrum) };
            return &self.filter;
        }
        self.run_with::<{ cfg!(target_arch = "aarch64") }>(spectrum);
        &self.filter
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn run_with_avx2(&mut self, spectrum: &Spectrum) {
        self.run_with::<true>(spectrum);
    }

    #[inline(always)]
    fn run_with<const FMA: bool>(&mut self, spectrum: &Spectrum) {
        self.newest = (self.newest + 1) % TAPS;
        self.follow_averages(spectrum);
        let embedding = self.encode::<FMA>();
        self.find_mask::<FMA>(&embedding);
        self.find_repairs::<FMA>(&embedding);
    }

    #[inline(always)]
    fn follow_averages(&mut self, spectrum: &Spectrum) {
        self.levels.rotate_left(1);
        let levels = self.levels[2].iter_mut().zip(&mut self.average_level);
        for (((level, average), range), bin) in levels.zip(&self.layers.level_range).zip(spectrum) {
            let now = 10.0 * (bin.norm_sqr().sqrt() + 1e-10).log10();
            *average = MEMORY * *average + (1.0 - MEMORY) * now;
            *level = (now - *average) / range;
        }
        self.waves.rotate_left(1);
        let [real, imaginary] = &mut self.waves[2];
        let waves = real.iter_mut().zip(imaginary).zip(&mut self.average_size);
        for (((real, imaginary), average), bin) in waves.zip(spectrum) {
            *average = MEMORY * *average + (1.0 - MEMORY) * bin.norm_sqr().sqrt();
            let factor = 1.0 / (*average + 1e-12).sqrt();
            *real = bin.re * factor;
            *imaginary = bin.im * factor;
        }
    }

    #[inline(always)]
    fn encode<const FMA: bool>(&mut self) -> [f32; EMBEDDING] {
        let (layers, room) = (self.layers, &mut self.room);
        for (i, cell) in room.level_480.iter_mut().enumerate() {
            let mut around = [0.0; 9];
            gather(&self.levels, i, 480, &mut around);
            layers.level_in.run::<FMA>(&around, cell);
            relu(cell);
        }
        let [to_160, to_80, to_40] = &layers.level_shrinks;
        to_160.run::<FMA>(&room.level_480, &mut room.level_160);
        to_80.run::<FMA>(&room.level_160, &mut room.level_80);
        to_40.run::<FMA>(&room.level_80, &mut room.level_40);
        room.level_paths = room.level_40;
        for (path, states) in layers.level_paths.iter().zip(&mut self.level_states) {
            path.run::<FMA>(&mut room.level_paths, states, &mut room.both[..40]);
        }

        let newest_low = &mut self.past_low[self.newest];
        for (i, cell) in newest_low.iter_mut().enumerate() {
            let mut around = [0.0; 18];
            let (real, imaginary) = around.split_at_mut(9);
            gather(
                &self.waves.each_ref().map(|wave| wave[0]),
                i,
                LOW_BINS,
                real,
            );
            gather(
                &self.waves.each_ref().map(|wave| wave[1]),
                i,
                LOW_BINS,
                imaginary,
            );
            let mut parts = [0.0; WIDTH];
            layers.wave_in.add_to::<FMA>(&around, &mut parts);
            layers.wave_mix.run::<FMA>(&parts, cell);
            relu(cell);
        }
        layers.wave_shrink.run::<FMA>(newest_low, &mut room.wave_48);
        for (path, states) in layers.wave_paths.iter().zip(&mut self.wave_states) {
            path.run::<FMA>(&mut room.wave_48, states, &mut room.both);
        }

        let mut parts = [0.0; 2 * EMBEDDING];
        let (of_levels, of_waves) = parts.split_at_mut(EMBEDDING);
        let levels = room.level_paths.as_flattened();
        layers.level_embedding.run_relu::<FMA>(levels, of_levels);
        let waves = room.wave_48.as_flattened();
        layers.wave_embedding.run_relu::<FMA>(waves, of_waves);
        let mut input = [0.0; 256];
        layers.encoder_in.run_relu::<FMA>(&parts, &mut input);
        layers.encoder.step::<FMA>(&input, &mut self.encoder_state);
        let mut embedding = [0.0; EMBEDDING];
        (layers.encoder_out).run_relu::<FMA>(&self.encoder_state, &mut embedding);
        embedding
    }

    #[inline(always)]
    fn find_mask<const FMA: bool>(&mut self, embedding: &[f32; EMBEDDING]) {
        let (layers, room) = (self.layers, &mut self.room);
        let mut input = [0.0; 256];
        layers.mask_in.run_relu::<FMA>(embedding, &mut input);
        let output = remember::<FMA>(&layers.mask_memory, &input, &mut self.mask_states);
        let mut wanted = [0.0; EMBEDDING];
        layers.mask_out.run_relu::<FMA>(output, &mut wanted);
        (layers.mask_spread).run_relu::<FMA>(&wanted, room.up_40.as_flattened_mut());

        let [to_80, to_160, to_480] = &layers.grows;
        to_80.run::<FMA>(&mut room.up_40, &room.level_40, &mut room.up_80);
        to_160.run::<FMA>(&mut room.up_80, &room.level_80, &mut room.up_160);
        to_480.run::<FMA>(&mut room.up_160, &room.level_160, &mut room.up_480);
        (layers.last_shortcut).add_to::<FMA>(&room.level_480, &mut room.up_480);

        let last = room.up_480.len() - 1;
        let (kernel, _) = layers.last_kernel.as_chunks::<WIDTH>();
        for (i, gain) in self.filter.mask[..=last].iter_mut().enumerate() {
            let below = i.checked_sub(1).map(|below| (below, 0));
            let above = (i < last).then_some((i + 1, 2));
            let around = below.into_iter().chain([(i, 1)]).chain(above);
            let sum: f32 = around
                .map(|(cell, weights)| dot::<FMA>(&room.up_480[cell], &kernel[weights]))
                .sum();
            *gain = sigmoid::<FMA>(sum + layers.last_bias);
        }
        self.filter.mask[last + 1] = self.filter.mask[last - 1];
    }

    #[inline(always)]
    fn find_repairs<const FMA: bool>(&mut self, embedding: &[f32; EMBEDDING]) {
        let layers = self.layers;
        let mut input = [0.0; 256];
        layers.repair_in.run_relu::<FMA>(embedding, &mut input);
        let output = remember::<FMA>(&layers.repair_memory, &input, &mut self.repair_states);
        let mut sum = [0.0; 256];
        layers.repair_shortcut.run::<FMA>(embedding, &mut sum);
        for (sum, output) in sum.iter_mut().zip(output) {
            *sum += output;
        }
        let mut wanted = [0.0; 2 * TAPS * LOW_BINS];
        layers.repair_out.run::<FMA>(&sum, &mut wanted);

        self.filter.repairs = self.repairs[1];
        self.repairs.rotate_left(1);
        let (wanted, _) = wanted.as_chunks::<{ 2 * TAPS }>();
        for (bin, (repair, wanted)) in self.repairs[2].iter_mut().zip(wanted).enumerate() {
            let mut past = [0.0; 2 * TAPS];
            past.copy_from_slice(&layers.repair_past_bias);
            for (age, matrix) in layers.repair_past.iter().enumerate() {
                let frame = (self.newest + 1 + age) % TAPS;
                matrix.add_to::<FMA>(&self.past_low[frame][bin], &mut past);
            }
            let mut parts = [0.0; 2 * TAPS];
            for ((part, wanted), past) in parts.iter_mut().zip(wanted).zip(past) {
                *part = tanh::<FMA>(*wanted) + past.max(0.0);
            }
            let (parts, _) = parts.as_chunks::<2>();
            for (tap, [re, im]) in repair.iter_mut().zip(parts) {
                *tap = Complex32::new(*re, *im);
            }
        }
    }
}

#[inline(always)]
fn remember<'a, const FMA: bool>(
    [first, second]: &[LargeGru; 2],
    input: &[f32; 256],
    [first_state, second_state]: &'a mut [[f32; 256]; 2],
) -> &'a [f32; 256] {
    first.step::<FMA>(input, first_state);
    second.step::<FMA>(first_state, second_state);
    second_state
}

/// Three neighbours of three frames, with silence beyond the edges.
#[inline(always)]
fn gather<const N: usize>(frames: &[[f32; N]; 3], middle: usize, end: usize, to: &mut [f32]) {
    let (rows, _) = to.as_chunks_mut::<3>();
    for (row, frame) in rows.iter_mut().zip(frames) {
        if middle > 0 {
            row[0] = frame[middle - 1];
        }
        row[1] = frame[middle];
        if middle + 1 < end {
            row[2] = frame[middle + 1];
        }
    }
}
