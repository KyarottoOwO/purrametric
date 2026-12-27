//! Tries out the audio part without the app, best on a virtual cable.
//!
//!     measure list
//!     measure state <device id>
//!     measure set <device id> <preamp in dB> [noise]
//!     measure record <recording id> <seconds>
//!     measure tone <playback id> <recording id> <hertz> <dB> <seconds>

use std::error::Error;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use chain::Flow;
use devices::Com;
use devices::stream::{CHANNELS, Capture, Playback, SAMPLE_RATE};
use dsp::Sound;
use link::{Event, Live, Scope, SettingsFile, Tap, device_key};

fn main() -> Result<(), Box<dyn Error>> {
    let _com = Com::start();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list"] => list()?,
        ["state", device] => state(device),
        ["set", device, preamp] => set(device, preamp.parse()?, None)?,
        ["set", device, preamp, "noise"] => set(device, preamp.parse()?, Some(1.0))?,
        ["record", device, seconds] => record(device, seconds.parse()?)?,
        ["blocks", device] => blocks(device)?,
        ["tone", playback, recording, hertz, db, seconds] => {
            let level = 10f32.powf(db.parse::<f32>()? / 20.0);
            let wait = Duration::from_secs_f32(seconds.parse()?);
            tone(playback, recording, hertz.parse()?, level, wait)?;
        }
        _ => return Err("see the top of this file for how to use it".into()),
    }
    Ok(())
}

fn list() -> windows::core::Result<()> {
    for device in devices::list()? {
        let flow = match device.flow {
            Flow::Playback => "plays",
            Flow::Recording => "records",
        };
        let default = if device.is_default { "default" } else { "" };
        let used = match devices::is_used_by_others(&device.id)? {
            true => "in use",
            false => "idle",
        };
        println!(
            "{} {flow:7} {used:6} {default:7} {}",
            device.id, device.name
        );
    }
    Ok(())
}

/// Prints when the last blocks of a running stream came, in ms, with the frames they had.
fn blocks(device: &str) -> std::io::Result<()> {
    let live = Live::open(Scope::System, &device_key(device))?;
    let (start, mut seen, mut late) = (Instant::now(), live.position(), live.late_answers());
    let mut report = String::new();
    while start.elapsed() < Duration::from_secs(1) {
        let (position, late_now) = (live.position(), live.late_answers());
        if position != seen {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let mark = if late_now == late { "" } else { "!" };
            report += &format!("{ms:.2}:{}{mark} ", position.wrapping_sub(seen));
            (seen, late) = (position, late_now);
        }
        std::hint::spin_loop();
    }
    println!("{report}");
    Ok(())
}

fn set(device: &str, preamp: f32, noise: Option<f32>) -> std::io::Result<()> {
    let settings = SettingsFile::open_or_create(&device_key(device))?;
    settings.write(&Sound::new(noise, false, preamp, false, &[]));
    Ok(())
}

fn state(device: &str) {
    println!("{:?}", setup::state(device));
    match Live::open(Scope::System, &device_key(device)) {
        Ok(live) => {
            let mut loudest = [Tap::Before, Tap::After].map(|tap| {
                let mut sound = [0.0; 4800];
                live.read_tap(tap, &mut sound);
                db(sound.iter().fold(0.0, |peak, s| peak.max(s.abs())))
            });
            loudest.sort_by(f32::total_cmp);
            println!(
                "{:?}, in use {}, frame {}, load {:.2} %, {} arrivals, {} late, peaks {loudest:.1?} dB",
                live.shape(),
                live.is_in_use(),
                live.position(),
                live.load() * 100.0,
                live.arrivals(),
                live.late_answers(),
            );
        }
        Err(problem) => println!("no stream: {problem}"),
    }
}

const QUEUED_FRAMES: u32 = SAMPLE_RATE / 40;

/// Prints how loud the tone is every half second, in dB below full scale.
fn tone(
    playback: &str,
    recording: &str,
    hertz: f32,
    level: f32,
    duration: Duration,
) -> Result<(), Box<dyn Error>> {
    let playback_id = playback;
    let mut playback = Playback::open(playback_id)?;
    let mut capture = Capture::open(recording)?;
    let step = hertz / SAMPLE_RATE as f32;
    let mut phase = 0.0f32;
    let mut part = Vec::new();
    let mut block = Vec::new();
    capture.start()?;
    playback.start()?;
    let end = Instant::now() + duration;
    let mut live = None;
    while Instant::now() < end {
        let waiting = playback.queued()?.in_buffer;
        block.clear();
        for _ in waiting..QUEUED_FRAMES {
            block.extend([level * (phase * TAU).sin(); CHANNELS]);
            phase = (phase + step).fract();
        }
        playback.write(&block)?;
        Event::wait_any(&[playback.fetched(), capture.ready()], Some(100))?;
        capture.read(|packet| part.extend(packet.sound.iter().step_by(CHANNELS)))?;
        if part.len() >= SAMPLE_RATE as usize / 2 {
            println!(
                "{:7.2} dB at {hertz} Hz, {:7.2} dB in all",
                loudness_at(&part, step),
                db(rms(&part))
            );
            part.clear();
            live = live.or_else(|| Live::open(Scope::System, &device_key(playback_id)).ok());
            if let Some(live) = &live {
                println!(
                    "    load {:.3} %, frame {}, {} late",
                    live.load() * 100.0,
                    live.position(),
                    live.late_answers()
                );
            }
        }
    }
    Ok(())
}

/// Keeps a microphone open.
fn record(device: &str, seconds: f32) -> Result<(), Box<dyn Error>> {
    let mut capture = Capture::open(device)?;
    capture.start()?;
    let end = Instant::now() + Duration::from_secs_f32(seconds);
    let mut frames = 0;
    while Instant::now() < end {
        capture.ready().wait(100);
        capture.read(|packet| frames += packet.sound.len() / CHANNELS)?;
    }
    println!("{frames} frames");
    Ok(())
}

fn rms(sound: &[f32]) -> f32 {
    (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
}

/// The peak of a sine of this frequency in the sound.
fn loudness_at(sound: &[f32], step: f32) -> f32 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, sample) in sound.iter().enumerate() {
        let angle = f64::from(step) * i as f64 * std::f64::consts::TAU;
        re += f64::from(*sample) * angle.cos();
        im += f64::from(*sample) * angle.sin();
    }
    db((2.0 * re.hypot(im) / sound.len() as f64) as f32)
}

fn db(value: f32) -> f32 {
    20.0 * value.max(1e-9).log10()
}
