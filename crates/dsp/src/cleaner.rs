use chain::NoiseMethod;
use dpdfnet::Denoiser;
use rnnoise::DenoiseState;

/// Both networks work on 10 ms of 48 kHz sound at a time.
pub const HOP: usize = dpdfnet::HOP;
const _: () = assert!(HOP == DenoiseState::FRAME_SIZE);

/// RNNoise expects the range of 16-bit samples.
const LIGHT_SCALE: f32 = 32_768.0;

/// The network behind each [`NoiseMethod`].
pub enum Cleaner {
    Clear(Denoiser),
    /// One for each channel.
    Light(Box<[Light]>),
}

pub struct Light {
    network: Box<DenoiseState<'static>>,
    clean: [f32; HOP],
    original_share: f32,
}

impl Cleaner {
    pub fn new(method: NoiseMethod, channels: usize) -> Cleaner {
        match method {
            NoiseMethod::Clear => Cleaner::Clear(Denoiser::new(channels)),
            NoiseMethod::Light => Cleaner::Light((0..channels).map(|_| Light::new()).collect()),
        }
    }

    /// Frames of 48 kHz sound, on top of the hop that has to be there first.
    pub fn delay(&self) -> usize {
        match self {
            Cleaner::Clear(_) => dpdfnet::DELAY,
            Cleaner::Light(_) => HOP,
        }
    }

    pub fn reset(&mut self) {
        match self {
            Cleaner::Clear(denoiser) => denoiser.reset(),
            Cleaner::Light(channels) => {
                for channel in channels {
                    channel.network.reset();
                }
            }
        }
    }

    /// Cleans a hop of each channel, leaving `original_share` of the original in. Returns how much
    /// of what comes out soon is voice, from 0 to 1.
    pub fn process(&mut self, hops: &mut [[f32; HOP]], original_share: f32) -> f32 {
        match self {
            Cleaner::Clear(denoiser) => denoiser.process(hops, original_share),
            Cleaner::Light(channels) => (channels.iter_mut().zip(hops))
                .map(|(channel, hop)| channel.process(hop, original_share))
                .fold(0.0, f32::max),
        }
    }
}

impl Light {
    fn new() -> Light {
        Light {
            network: DenoiseState::new(),
            clean: [0.0; HOP],
            original_share: 0.0,
        }
    }

    fn process(&mut self, hop: &mut [f32; HOP], original_share: f32) -> f32 {
        for sample in hop.iter_mut() {
            *sample *= LIGHT_SCALE;
        }
        let voice = self.network.process_frame(&mut self.clean, hop);
        let step = (original_share - self.original_share) / HOP as f32;
        let sources = self.clean.iter().zip(self.network.aligned_dry());
        for (i, (sample, (clean, original))) in hop.iter_mut().zip(sources).enumerate() {
            let share = self.original_share + step * (i + 1) as f32;
            *sample = (clean + share * (original - clean)) / LIGHT_SCALE;
        }
        self.original_share = original_share;
        voice
    }
}
