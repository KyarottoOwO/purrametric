//! The soundboard of one device: plays files into the microphone's sound, and to the user.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{Acquire, Release};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chain::Flow;
use chain::message::{Report, SoundboardSettings};
use devices::Com;
use devices::stream::{CHANNELS, Playback, SAMPLE_RATE};
use link::{Event, Wait};
use sounds::{Feed, Mixer, News, Player};
use windows::core::Result as WindowsResult;

use crate::pipe;
use crate::rack::RackAudio;
use crate::serve::AudioPriority;

/// How long opening an output may take before the sound starts without it.
const TIME_TO_OPEN: Duration = Duration::from_millis(1500);
/// Pauses between sounds aren't worth closing the output for.
const LINGER: Duration = Duration::from_secs(3);
/// How often to look whether the user has chosen another output.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// An output that fetches nothing for this long has stopped without saying so.
const PATIENCE_MS: u32 = 2000;

/// The soundboard as the thread that has the requests sees it.
pub struct Board {
    player: Player,
    audio: BoardAudio,
    ears: Option<Ears>,
    /// Has the event that wakes whoever has the microphone's sound.
    plugins: RackAudio,
}

impl Board {
    pub fn new(plugins: RackAudio) -> Board {
        Board {
            player: Player::new(|news| {
                let _ = pipe::send(&match news {
                    News::Started(sound) => Report::SoundStarted { sound },
                    News::Ended(sound) => Report::SoundEnded { sound },
                    News::Failed(sound, reason) => Report::SoundFailed { sound, reason },
                });
            }),
            audio: BoardAudio::default(),
            ears: None,
            plugins,
        }
    }

    pub fn audio(&self) -> BoardAudio {
        self.audio.clone()
    }

    /// Turns it off when `settings` is `None`.
    pub fn set(&mut self, microphone: &str, settings: Option<SoundboardSettings>) {
        let is_listening = settings.is_some_and(|settings| settings.listen);
        if !is_listening {
            self.ears = None;
        } else if self.ears.is_none() {
            self.ears = Ears::open(microphone)
                .inspect_err(|error| eprintln!("The sounds can't be played here: {error}"))
                .ok();
        }
        match settings {
            Some(settings) => {
                self.audio.feed.set_gain(settings.gain);
                if let Some(ears) = &self.ears {
                    ears.feed.set_gain(settings.gain);
                }
            }
            None => self.player.stop_all(),
        }
        if self.audio.is_on.swap(settings.is_some(), Release) != settings.is_some() {
            self.plugins.changed().set();
        }
    }

    pub fn press(&mut self, sound: &str, path: &Path) {
        if !self.audio.is_on() {
            return;
        }
        let mut feeds = vec![self.audio.feed.clone()];
        if let Some(ears) = &self.ears {
            ears.feed.expect_listener(TIME_TO_OPEN);
            ears.wake.set();
            feeds.push(ears.feed.clone());
        }
        self.player.press(sound, path, &feeds);
    }

    pub fn stop_all(&mut self) {
        self.player.stop_all();
    }
}

/// The soundboard as the thread with the microphone's sound sees it.
pub struct BoardAudio {
    feed: Arc<Feed>,
    is_on: Arc<AtomicBool>,
    mixer: Mixer,
}

impl Default for BoardAudio {
    fn default() -> Self {
        BoardAudio::of(Arc::new(Feed::new(SAMPLE_RATE)), Arc::default())
    }
}

impl Clone for BoardAudio {
    fn clone(&self) -> Self {
        BoardAudio::of(self.feed.clone(), self.is_on.clone())
    }
}

impl BoardAudio {
    fn of(feed: Arc<Feed>, is_on: Arc<AtomicBool>) -> BoardAudio {
        BoardAudio {
            mixer: Mixer::new(feed.clone()),
            feed,
            is_on,
        }
    }

    pub fn is_on(&self) -> bool {
        self.is_on.load(Acquire)
    }

    /// Adds the sounds that play. Never waits. With `is_mono` only one side counts, so both sides
    /// of the sounds go there.
    pub fn mix(&mut self, left: &mut [f32], right: &mut [f32], sample_rate: u32, is_mono: bool) {
        // Not only while it is on, so that the last sounds fade out.
        self.mixer.mix(left, right, sample_rate, is_mono);
    }
}

/// Plays the sounds on the default output. That is only open while there are any.
struct Ears {
    feed: Arc<Feed>,
    wake: Arc<Event>,
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Ears {
    fn open(microphone: &str) -> io::Result<Ears> {
        let feed = Arc::new(Feed::new(SAMPLE_RATE));
        let (wake, stop) = (Arc::new(Event::new()?), Arc::new(Event::new()?));
        let listener = Listener {
            microphone: microphone.to_owned(),
            mixer: Mixer::new(feed.clone()),
            feed: feed.clone(),
            wake: wake.clone(),
            stop: stop.clone(),
        };
        let thread = thread::Builder::new()
            .name("sounds".into())
            .spawn(move || listener.run())?;
        Ok(Ears {
            feed,
            wake,
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.feed.give_up();
    }
}

struct Listener {
    microphone: String,
    feed: Arc<Feed>,
    mixer: Mixer,
    wake: Arc<Event>,
    stop: Arc<Event>,
}

enum End {
    Stopped,
    NothingPlays,
    OtherOutput,
}

impl Listener {
    fn run(mut self) {
        let _com = Com::start();
        let _priority = AudioPriority::take();
        while let Ok(Wait::Set(1)) = Event::wait_any(&[&self.stop, &self.wake], None) {
            loop {
                match self.play() {
                    Ok(End::Stopped) => return,
                    Ok(End::NothingPlays) => break,
                    Ok(End::OtherOutput) => {}
                    Err(problem) => {
                        // The microphone's sound goes on, and the next press tries again.
                        eprintln!("The sounds can't be played here: {problem}");
                        break;
                    }
                }
            }
            self.feed.give_up();
        }
    }

    fn play(&mut self) -> WindowsResult<End> {
        let Some(output) = devices::default_device(Flow::Playback) else {
            return Ok(End::NothingPlays);
        };
        if self.is_heard_by_microphone(&output) {
            return Ok(End::NothingPlays);
        }
        let mut playback = Playback::open(&output)?;
        // Windows fetches one period at a time, and the second is for waking up late.
        let reserve = playback.period_frames()? as usize * 2;
        let mut block = vec![0.0; reserve * CHANNELS];
        let mut sides = [vec![0.0; reserve], vec![0.0; reserve]];
        self.fill(&mut playback, &mut block, &mut sides)?;
        playback.start()?;
        let mut last_sound = Instant::now();
        let mut looked_at = Instant::now();
        loop {
            let events = [&*self.stop, playback.fetched(), &self.wake];
            match Event::wait_any(&events, Some(PATIENCE_MS)) {
                Ok(Wait::Set(2)) => last_sound = Instant::now(),
                Ok(Wait::Set(1)) => self.fill(&mut playback, &mut block, &mut sides)?,
                Ok(Wait::TimedOut) => return Ok(End::NothingPlays),
                _ => return Ok(End::Stopped),
            }
            if !self.feed.is_idle() {
                last_sound = Instant::now();
            } else if last_sound.elapsed() > LINGER {
                return Ok(End::NothingPlays);
            }
            if looked_at.elapsed() > LOOK_AGAIN {
                looked_at = Instant::now();
                if devices::default_device(Flow::Playback).as_ref() != Some(&output) {
                    return Ok(End::OtherOutput);
                }
            }
        }
    }

    fn fill(
        &mut self,
        playback: &mut Playback,
        block: &mut [f32],
        [left, right]: &mut [Vec<f32>; 2],
    ) -> WindowsResult<()> {
        let waiting = playback.queued()?.in_buffer as usize;
        let frames = left.len().saturating_sub(waiting);
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        left.fill(0.0);
        right.fill(0.0);
        self.mixer.mix(left, right, SAMPLE_RATE, false);
        let block = &mut block[..frames * CHANNELS];
        let (pairs, _) = block.as_chunks_mut::<CHANNELS>();
        for ((pair, left), right) in pairs.iter_mut().zip(left).zip(right) {
            *pair = [*left, *right];
        }
        playback.write(block)?;
        Ok(())
    }

    /// Whether the output is the other end of the microphone, as with a virtual cable. The sounds
    /// would arrive twice.
    fn is_heard_by_microphone(&self, output: &str) -> bool {
        let cables = devices::cables().unwrap_or_default();
        (cables.iter()).any(|cable| cable.recording == self.microphone && cable.takes(output))
    }
}
