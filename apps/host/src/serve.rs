//! Answers the audio engine, which sends its sound here for the plugins.

use std::io;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use link::{Event, Live, PluginReceive, Scope, Wait, device_key};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows::core::w;

use crate::rack::{MAX_BLOCK, RackAudio};

/// How often to look whether the audio engine has started a stream for the first time, or has
/// given up on us. It can't tell us either.
const LOOK_EVERY_MS: u32 = 1000;

/// Runs until it is dropped.
pub struct Server {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(scope: Scope, device: &str, plugins: RackAudio) -> io::Result<Server> {
        let stop = Arc::new(Event::new()?);
        let key = device_key(device);
        let thread = thread::Builder::new().name("plugins".into()).spawn({
            let stop = stop.clone();
            move || {
                let _priority = AudioPriority::take();
                if let Err(problem) = serve(scope, &key, plugins, &stop) {
                    eprintln!("The audio engine gets no answers any more: {problem}");
                }
            }
        })?;
        Ok(Server {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(scope: Scope, key: &str, plugins: RackAudio, stop: &Event) -> io::Result<()> {
    // Once opened it stays the same: a new audio engine finds this memory and goes on with it.
    let live = loop {
        match Live::open(scope, key) {
            Ok(live) => break live,
            Err(_) if stop.wait(LOOK_EVERY_MS) => return Ok(()),
            Err(_) => {}
        }
    };
    let events = [stop, plugins.changed(), live.wake()];
    loop {
        let (epoch, rate) = (live.epoch(), live.shape().sample_rate);
        if epoch != 0 && is_sane(rate) {
            plugins.set_sample_rate(rate);
            if plugins.is_ready_for(rate)
                && !answer(&live, epoch, rate, &mut plugins.clone(), &events)?
            {
                return Ok(());
            }
        }
        if live.epoch() == epoch && Event::wait_any(&events, Some(LOOK_EVERY_MS))? == Wait::Set(0) {
            return Ok(());
        }
    }
}

/// Runs one stream until it changes or the plugins do. False when it is time to stop.
fn answer(
    live: &Live,
    epoch: u32,
    rate: u32,
    plugins: &mut RackAudio,
    events: &[&Event; 3],
) -> io::Result<bool> {
    let (mut left, mut right) = ([0.0; MAX_BLOCK], [0.0; MAX_BLOCK]);
    let mut exchange = PluginReceive::start(live, plugins.latency_frames());
    while exchange.is_wanted() && live.epoch() == epoch && plugins.is_ready_for(rate) {
        if Event::wait_any(events, Some(LOOK_EVERY_MS))? == Wait::Set(0) {
            return Ok(false);
        }
        exchange.set_latency(plugins.latency_frames());
        loop {
            let frames = exchange.take(&mut left, &mut right);
            if frames == 0 {
                break;
            }
            plugins.process(&mut left[..frames], &mut right[..frames]);
            exchange.answer(&left[..frames], &right[..frames]);
        }
    }
    Ok(true)
}

/// The rate comes from shared memory, where anything could be.
fn is_sane(sample_rate: u32) -> bool {
    (8_000..=768_000).contains(&sample_rate)
}

/// Windows lets this thread go first, as it does for everything that must keep up with sound.
struct AudioPriority(Option<HANDLE>);

impl AudioPriority {
    fn take() -> AudioPriority {
        let mut task = 0;
        // SAFETY: a constant name, and a place for the number.
        AudioPriority(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok())
    }
}

impl Drop for AudioPriority {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            // SAFETY: the handle is from this thread.
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}
