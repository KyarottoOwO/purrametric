//! Made-up devices, plugins and sound, for working on the window and for pictures of it that show
//! nothing of the PC they were taken on. Only in builds with the `demo` feature.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chain::message::FoundPlugin;
use chain::{
    Band, Chain, DeviceSettings, FilterKind, Flow, Noise, Plugin, PluginFormat, Settings, presets,
};
use devices::{Device, Kind};
use dsp::Equalizer;
use link::{Live, LiveShape, Scope, SettingsFile, Tap};

use crate::hosts::PluginState;
use crate::studio::Hardware;

const MICROPHONE: &str = "{0.0.1.00000000}.{de300000-0000-4000-8000-000000000001}";

pub const PLUGINS_WORK: PluginState = PluginState::Ready {
    latency_frames: 0,
    has_editor: true,
};

/// Keeps everything away from the settings of a real installation, and starts anew each time.
pub fn use_own_folders() {
    let folder = std::env::temp_dir().join("purrametric-demo");
    let _ = std::fs::remove_dir_all(&folder);
    for name in ["APPDATA", "ProgramData"] {
        // SAFETY: called first thing in `main`, while there is only one thread.
        unsafe { std::env::set_var(name, folder.join(name)) };
    }
}

fn devices() -> Vec<Device> {
    let device = |number: u32, hardware: &str, what: &str, kind: Kind, flow: Flow| Device {
        id: MICROPHONE.replace("000001}", &format!("{number:06}}}")),
        name: format!("{what} ({hardware})"),
        hardware: hardware.into(),
        flow,
        kind,
        is_default: number == 1 || number == 3,
        container: hardware.into(),
    };
    use Flow::{Playback, Recording};
    vec![
        device(1, "Studio Mic", "Microphone", Kind::Microphone, Recording),
        device(2, "Webcam", "Microphone", Kind::Microphone, Recording),
        device(
            3,
            "Studio Headphones",
            "Headphones",
            Kind::Headphones,
            Playback,
        ),
        device(4, "USB DAC", "Speakers", Kind::Speakers, Playback),
        device(5, "Living Room TV", "Screen", Kind::Screen, Playback),
    ]
}

pub fn hardware() -> Hardware {
    Hardware {
        devices: devices(),
        ..Hardware::default()
    }
}

pub fn settings() -> Settings {
    let eq = presets::built_in()[1].eq.clone();
    let plugin = |id: &str, name: &str, enabled: bool| Plugin {
        id: id.into(),
        name: name.into(),
        vendor: "Example Audio".into(),
        format: PluginFormat::Vst3,
        path: PathBuf::from(format!("C:/VST3/{name}.vst3")),
        class_id: String::new(),
        enabled,
    };
    let chain = Chain {
        enabled: true,
        noise: Noise {
            enabled: true,
            ..Noise::default()
        },
        eq,
        plugins: vec![
            plugin("1", "Velvet Compressor", true),
            plugin("2", "Warm Tape", false),
        ],
        ..Chain::default()
    };
    let mut settings = Settings {
        selected: Some(MICROPHONE.into()),
        check_for_updates: false,
        ..Settings::default()
    };
    let device = DeviceSettings {
        name: devices()[0].name.clone(),
        flow: Flow::Recording,
        chain,
        preset: Some("Clear voice".into()),
    };
    settings.devices.insert(MICROPHONE.into(), device);
    settings
}

pub fn found_plugins() -> Vec<FoundPlugin> {
    [
        ("Velvet Compressor", PluginFormat::Vst3),
        ("Warm Tape", PluginFormat::Vst3),
        ("Gentle De-Esser", PluginFormat::Vst3),
        ("Room Reverb", PluginFormat::Vst2),
        ("Silk Limiter", PluginFormat::Vst3),
        ("Tone Pitcher", PluginFormat::Vst2),
    ]
    .map(|(name, format)| FoundPlugin {
        name: name.into(),
        vendor: "Example Audio".into(),
        format,
        path: PathBuf::from(format!("C:/VST3/{name}.vst3")),
        class_id: String::new(),
    })
    .into()
}

/// Does what the audio part does for a device, to somebody who speaks in a noisy room.
pub fn speak() {
    const RATE: u32 = 48_000;
    const BLOCK: usize = 480;
    std::thread::spawn(|| {
        let key = link::device_key(MICROPHONE);
        let Ok(live) = Live::create(Scope::Session, &key) else {
            return;
        };
        live.claim(
            1,
            LiveShape {
                sample_rate: RATE,
                channels: 1,
            },
        );
        let mut speaker = Speaker::new(RATE as f32);
        let mut eq = Equalizer::new(f64::from(RATE), 1);
        let (mut voice, mut noise) = ([0.0; BLOCK], [0.0; BLOCK]);
        let started = Instant::now();
        for block in 1u32.. {
            speaker.speak(&mut voice, &mut noise);
            let mut sound: [f32; BLOCK] = std::array::from_fn(|i| voice[i] + noise[i]);
            live.write_tap(Tap::Before, &sound, 1);
            let wanted = SettingsFile::open(&key).ok().and_then(|file| file.read());
            if let Some(wanted) = wanted {
                let noise_left = 1.0 - wanted.noise.unwrap_or(0.0);
                sound = std::array::from_fn(|i| voice[i] + noise[i] * noise_left.powi(2));
                eq.set(wanted.preamp, wanted.bands());
                eq.process(&mut sound);
            }
            live.write_tap(Tap::After, &sound, 1);
            live.advance(BLOCK, 0.012);
            let next = started + Duration::from_millis(10) * block;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    });
}

/// A buzz through the resonances of a mouth that changes its shape with every syllable.
struct Speaker {
    rate: f32,
    mouth: Equalizer,
    random: u32,
    turn: f32,
    pitch: f32,
    seconds_left: f32,
    loudness: f32,
    wanted_loudness: f32,
    rumble: f32,
}

impl Speaker {
    fn new(rate: f32) -> Speaker {
        Speaker {
            rate,
            mouth: Equalizer::new(f64::from(rate), 1),
            random: 7,
            turn: 0.0,
            pitch: 120.0,
            seconds_left: 0.0,
            loudness: 0.0,
            wanted_loudness: 0.0,
            rumble: 0.0,
        }
    }

    /// Evenly spread from 0 to 1.
    fn random(&mut self) -> f32 {
        self.random = self
            .random
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.random >> 8) as f32 / (1 << 24) as f32
    }

    fn start_syllable(&mut self) {
        let is_pause = self.random() < 0.3;
        self.seconds_left = 0.09 + 0.16 * self.random();
        self.wanted_loudness = if is_pause {
            0.0
        } else {
            0.2 + 0.8 * self.random()
        };
        self.pitch = 105.0 + 45.0 * self.random();
        let throat = 350.0 + 450.0 * self.random();
        let tongue = 1000.0 + 1300.0 * self.random();
        let resonance = |freq, gain| Band::new(FilterKind::Bell, freq, gain, 3.0);
        self.mouth.set(
            -29.0,
            &[
                Band::new(FilterKind::LowCut, 100.0, 0.0, 0.7),
                resonance(throat, 14.0),
                resonance(tongue, 15.0),
                resonance(2700.0, 14.0),
                Band::new(FilterKind::HighShelf, 4500.0, -10.0, 0.7),
            ],
        );
    }

    fn speak(&mut self, voice: &mut [f32], noise: &mut [f32]) {
        self.seconds_left -= voice.len() as f32 / self.rate;
        if self.seconds_left <= 0.0 {
            self.start_syllable();
        }
        let breath = 0.03 * self.loudness;
        for (voice, noise) in voice.iter_mut().zip(noise) {
            self.loudness += (self.wanted_loudness - self.loudness) * 0.0008;
            self.turn = (self.turn + self.pitch / self.rate).fract();
            let buzz = (1.0 - 2.0 * self.turn) * self.loudness;
            *voice = buzz + breath * (self.random() - 0.5);
            let hiss = self.random() - 0.5;
            self.rumble += (hiss - self.rumble) * 0.02;
            *noise = 0.006 * hiss + 0.05 * self.rumble;
        }
        self.mouth.process(voice);
    }
}
