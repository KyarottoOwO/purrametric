//! The plugins of one device, in order.
//!
//! [`Rack`] belongs to the thread that loads and changes them, [`RackAudio`] to whichever thread
//! has sound. New orders go through a mailbox, and old ones come back through another, so the
//! sound never waits and never frees memory.

use std::cell::UnsafeCell;
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::Path;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use chain::message::Report;
use chain::store::{plugin_state_file, write_whole};
use link::Event;
use plugins::{MAX_STATE_BYTES, PluginAudio};
use windows::Win32::Foundation::HWND;

use crate::blame::{self, Suspect};
use crate::pipe;

/// The most frames [`RackAudio::process`] hands to a plugin at once.
pub const MAX_BLOCK: usize = 2048;

/// Until somebody says what the sound has.
const USUAL_SAMPLE_RATE: u32 = 48_000;
const FADE_FRAMES: usize = 512;
/// Without a block for this long there is no sound that could be disturbed.
const SILENT_AFTER_MS: u64 = 100;
const NEVER: u64 = u64::MAX;
const SAVE_AFTER: Duration = Duration::from_millis(1500);
/// When it didn't work the first time.
const SAVE_AGAIN_AFTER: Duration = Duration::from_secs(20);
/// Plugins may ask for a restart after every start. Each one in vain doubles the wait.
const RESTART_AFTER: Duration = Duration::from_millis(100);
const MOST_DOUBLINGS: u32 = 8;

/// A plugin in the way of the sound.
struct Voice {
    /// Only for whoever holds [`Shared::is_busy`].
    sound: UnsafeCell<VoiceSound>,
    is_wanted: AtomicBool,
    /// Faded out completely.
    is_out: AtomicBool,
    latency_frames: u32,
    /// How many frames replace everything the plugin holds back for its delay.
    fill_frames: u32,
    suspect: &'static Suspect,
}

struct VoiceSound {
    audio: PluginAudio,
    /// How much of the plugin is heard: 0 passes the sound by, 1 is the plugin alone.
    mix: f32,
    /// Frames the plugin gets before it is heard, until its own delay is filled.
    frames_to_fill: u32,
}

type Order = Vec<Arc<Voice>>;

struct Stage {
    order: Box<Order>,
    before: [Vec<f32>; 2],
}

struct Shared {
    stage: UnsafeCell<Stage>,
    is_busy: AtomicBool,
    /// A new order for the thread with the sound, and the one it replaced on its way back.
    next: AtomicPtr<Order>,
    replaced: AtomicPtr<Order>,
    started: Instant,
    /// When the last block ended, in milliseconds since `started`.
    last_block_ms: AtomicU64,
    latency_frames: AtomicU32,
    wanted_sample_rate: AtomicU32,
    /// What the plugins are ready for, or 0 without plugins.
    ready_sample_rate: AtomicU32,
    /// Wakes whoever has the sound: the plugins or their latency changed.
    changed: Event,
    /// Wakes the thread that owns the plugins.
    attention: Arc<Event>,
}

// SAFETY: the stage and the sound of each voice are only touched through `Turn`, which only one
// thread can have. Everything else is atomic.
unsafe impl Sync for Shared {}
// SAFETY: as above.
unsafe impl Sync for Voice {}

/// The right to touch the sound.
struct Turn<'a>(&'a Shared);

impl Shared {
    fn try_turn(&self) -> Option<Turn<'_>> {
        (!self.is_busy.swap(true, Acquire)).then_some(Turn(self))
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn is_silent(&self) -> bool {
        let last = self.last_block_ms.load(Relaxed);
        last == NEVER || self.now_ms() >= last + SILENT_AFTER_MS
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.is_busy.store(false, Release);
    }
}

impl Turn<'_> {
    fn stage(&mut self) -> &mut Stage {
        // SAFETY: there is one turn at a time, and this borrows it.
        unsafe { &mut *self.0.stage.get() }
    }

    fn sound_of(&mut self, voice: &Voice) -> &mut VoiceSound {
        // SAFETY: there is one turn at a time, and this borrows it.
        unsafe { &mut *voice.sound.get() }
    }

    /// Goes over to a new order if there is one. The place for the old one is free: only one
    /// order is ever on its way.
    fn accept_order(&mut self) {
        let next = self.0.next.swap(ptr::null_mut(), Acquire);
        if !next.is_null() {
            // SAFETY: made by `Box::into_raw` in `Rack::switch_to`, and taken once.
            let next = unsafe { Box::from_raw(next) };
            let old = std::mem::replace(&mut self.stage().order, next);
            self.0.replaced.store(Box::into_raw(old), Release);
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.accept_order();
        // SAFETY: there is one turn at a time. The order and `before` are used apart from the
        // voices' sound, which isn't part of the stage.
        let Stage { order, before } = unsafe { &mut *self.0.stage.get() };
        let [before_left, before_right] = before;
        let before = (
            &mut before_left[..left.len()],
            &mut before_right[..left.len()],
        );
        for voice in order.iter() {
            // SAFETY: as above, and an order has each voice once.
            let sound = unsafe { &mut *voice.sound.get() };
            voice.process(sound, left, right, (&mut *before.0, &mut *before.1));
        }
    }
}

impl Voice {
    fn process(
        &self,
        sound: &mut VoiceSound,
        left: &mut [f32],
        right: &mut [f32],
        before: (&mut [f32], &mut [f32]),
    ) {
        let is_wanted = self.is_wanted.load(Acquire);
        let goal = if is_wanted { 1.0 } else { 0.0 };
        if sound.mix == goal {
            if is_wanted {
                self.suspect.run(|| sound.audio.process(left, right));
            } else {
                // It hears nothing while it is out, so what it holds back gets too old to play.
                sound.frames_to_fill = self.fill_frames;
                self.is_out.store(true, Release);
            }
            return;
        }
        before.0.copy_from_slice(left);
        before.1.copy_from_slice(right);
        self.suspect.run(|| sound.audio.process(left, right));
        if is_wanted && sound.frames_to_fill > 0 {
            sound.frames_to_fill = sound.frames_to_fill.saturating_sub(left.len() as u32);
            left.copy_from_slice(before.0);
            right.copy_from_slice(before.1);
            return;
        }
        let step = if is_wanted { 1.0 } else { -1.0 } / FADE_FRAMES as f32;
        let sides = left.iter_mut().zip(right).zip(before.0).zip(before.1);
        for (((left, right), before_left), before_right) in sides {
            sound.mix = (sound.mix + step).clamp(0.0, 1.0);
            *left = *before_left + (*left - *before_left) * sound.mix;
            *right = *before_right + (*right - *before_right) * sound.mix;
        }
    }
}

/// The plugins as an audio thread sees them. All clones are the same plugins; if two threads
/// process at once, the sound of one passes unchanged.
#[derive(Clone)]
pub struct RackAudio {
    shared: Arc<Shared>,
}

impl Default for RackAudio {
    fn default() -> Self {
        Rack::new(Arc::new(Event::new().expect("Windows is out of handles"))).audio()
    }
}

impl RackAudio {
    /// Runs stereo sound through every plugin that is on, in place. Never waits for the thread
    /// that loads and changes plugins.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let Some(mut turn) = self.shared.try_turn() else {
            return;
        };
        for (left, right) in left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK)) {
            turn.process(left, right);
        }
        let now = self.shared.now_ms();
        self.shared.last_block_ms.store(now, Relaxed);
    }

    /// How much later the sound comes out.
    pub fn latency_frames(&self) -> u32 {
        self.shared.latency_frames.load(Relaxed)
    }

    /// Says what the sound has from now on. Until the plugins are ready for it, which takes a
    /// moment, the sound passes unchanged. Fine to call for every block.
    pub fn set_sample_rate(&self, sample_rate: u32) {
        if self.shared.wanted_sample_rate.swap(sample_rate, Relaxed) != sample_rate {
            self.shared.attention.set();
        }
    }

    /// Whether there are plugins to hear at this rate.
    pub fn is_ready_for(&self, sample_rate: u32) -> bool {
        self.shared.ready_sample_rate.load(Acquire) == sample_rate
    }

    /// Set after the plugins or their latency changed. For one waiting thread.
    pub fn changed(&self) -> &Event {
        &self.shared.changed
    }
}

/// A plugin in the user's list.
struct Slot {
    wanted: chain::Plugin,
    loaded: Option<Loaded>,
    /// It didn't work. Tried again when the user turns it off and on.
    has_failed: bool,
}

struct Loaded {
    /// While the plugin is on. Before `plugin`, which has to go after it.
    voice: Option<Arc<Voice>>,
    plugin: plugins::Plugin,
    suspect: &'static Suspect,
    latency_frames: u32,
    /// Tells whether the state on disk is still the plugin's.
    saved: Option<u64>,
    /// The file has a state that couldn't be loaded.
    has_unread_file: bool,
    save_at: Option<Instant>,
    restart_at: Option<Instant>,
    restarts_in_vain: u32,
    wants_editor_closed: bool,
    /// Only trying tells whether a plugin really has a window.
    has_no_window: bool,
}

/// The plugins as their owner sees them.
pub struct Rack {
    slots: Vec<Slot>,
    /// The order the sound goes through at the moment.
    playing: Order,
    sample_rate: u32,
    shared: Arc<Shared>,
}

impl Rack {
    /// `attention` is set when [`Rack::look_after`] has something to do.
    pub fn new(attention: Arc<Event>) -> Rack {
        let silence = || vec![0.0; MAX_BLOCK];
        let stage = Stage {
            order: Box::default(),
            before: [silence(), silence()],
        };
        Rack {
            slots: Vec::new(),
            playing: Vec::new(),
            sample_rate: USUAL_SAMPLE_RATE,
            shared: Arc::new(Shared {
                stage: UnsafeCell::new(stage),
                is_busy: AtomicBool::new(false),
                next: AtomicPtr::default(),
                replaced: AtomicPtr::default(),
                started: Instant::now(),
                last_block_ms: AtomicU64::new(NEVER),
                latency_frames: AtomicU32::new(0),
                wanted_sample_rate: AtomicU32::new(USUAL_SAMPLE_RATE),
                ready_sample_rate: AtomicU32::new(0),
                changed: Event::new().expect("Windows is out of handles"),
                attention,
            }),
        }
    }

    pub fn audio(&self) -> RackAudio {
        RackAudio {
            shared: self.shared.clone(),
        }
    }

    /// Goes over to another list of plugins and touches only what is different.
    pub fn set_plugins(&mut self, wanted: Vec<chain::Plugin>) {
        let mut old = std::mem::take(&mut self.slots);
        for wanted in wanted {
            let known = old.iter().position(|slot| slot.holds(&wanted));
            let mut slot = known.map_or_else(|| Slot::new(&wanted), |at| old.remove(at));
            slot.has_failed &= !wanted.enabled || slot.wanted.enabled;
            slot.wanted = wanted;
            self.slots.push(slot);
        }
        let staying = self.slots.iter().filter(|slot| slot.wanted.enabled);
        self.rearrange(staying.filter_map(Slot::voice).collect());
        for slot in self.slots.iter_mut().filter(|slot| !slot.wanted.enabled) {
            slot.drop_voice();
        }
        for slot in &mut old {
            slot.unload(&self.shared);
        }
        self.start_missing();
    }

    /// Loads and starts everything that is on but not heard yet, one after the other. What is
    /// there already keeps playing.
    fn start_missing(&mut self) {
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            if !slot.wanted.enabled || slot.has_failed || slot.voice().is_some() {
                continue;
            }
            match slot.start(self.sample_rate, &self.shared) {
                Ok(()) => {
                    self.switch_to(self.slots.iter().filter_map(Slot::voice).collect());
                    self.slots[index].report_ready();
                }
                Err(problem) => slot.fail(&problem, &self.shared),
            }
        }
    }

    /// Goes over to an order of voices that play already. The ones that leave or change places
    /// are faded out before, so there is no click; the others aren't touched.
    fn rearrange(&mut self, order: Order) {
        let is_same = |a: &Arc<Voice>, b: &Arc<Voice>| Arc::ptr_eq(a, b);
        let has = |order: &Order, voice: &Arc<Voice>| order.iter().any(|it| is_same(it, voice));
        let (staying, leaving): (Order, Order) =
            (self.playing.iter().cloned()).partition(|voice| has(&order, voice));
        let moving = moved(&staying, &order, is_same);
        if leaving.is_empty() && moving.is_empty() {
            return;
        }
        self.fade_out(leaving.iter().chain(&moving));
        self.switch_to(order);
        for voice in &moving {
            voice.is_wanted.store(true, Relaxed);
        }
    }

    fn fade_out<'a>(&self, voices: impl Iterator<Item = &'a Arc<Voice>> + Clone) {
        for voice in voices.clone() {
            voice.is_out.store(false, Relaxed);
            voice.is_wanted.store(false, Release);
        }
        while !self.shared.is_silent() && !voices.clone().all(|it| it.is_out.load(Acquire)) {
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Hands over a new order and waits until it is in use, which is with the next block or, if
    /// there is no sound, at once.
    fn switch_to(&mut self, order: Order) {
        self.playing.clone_from(&order);
        let latency = order.iter().map(|voice| voice.latency_frames).sum();
        let ready_rate = if order.is_empty() {
            0
        } else {
            self.sample_rate
        };
        let shared = &self.shared;
        shared.next.store(Box::into_raw(Box::new(order)), Release);
        let replaced = loop {
            let replaced = shared.replaced.swap(ptr::null_mut(), Acquire);
            if !replaced.is_null() {
                break replaced;
            }
            if shared.is_silent()
                && let Some(mut turn) = shared.try_turn()
            {
                turn.accept_order();
            } else {
                thread::sleep(Duration::from_millis(1));
            }
        };
        // SAFETY: made by `Box::into_raw` in `accept_order`, and taken once.
        drop(unsafe { Box::from_raw(replaced) });
        shared.latency_frames.store(latency, Relaxed);
        shared.ready_sample_rate.store(ready_rate, Release);
        shared.changed.set();
    }

    /// Stops a plugin without a click. It starts again with [`Rack::start_missing`].
    fn take_out(&mut self, index: usize) {
        if let Some(voice) = self.slots[index].voice() {
            let is_other = |it: &&Arc<Voice>| !Arc::ptr_eq(it, &voice);
            let rest = self.playing.iter().filter(is_other).cloned().collect();
            self.rearrange(rest);
            self.slots[index].drop_voice();
        }
    }

    fn change_sample_rate(&mut self, sample_rate: u32) {
        self.switch_to(Vec::new());
        for slot in &mut self.slots {
            slot.drop_voice();
            // Some plugins only refuse certain rates.
            slot.has_failed = false;
        }
        self.sample_rate = sample_rate;
        self.start_missing();
    }

    /// Does what has become due: saves, restarts, closes windows. Says when to come back at the
    /// latest.
    pub fn look_after(&mut self) -> Option<Instant> {
        let wanted_rate = self.shared.wanted_sample_rate.load(Relaxed);
        if wanted_rate != self.sample_rate {
            self.change_sample_rate(wanted_rate);
        }
        let now = Instant::now();
        let is_due = |time: Option<Instant>| time.is_some_and(|time| time <= now);
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            let Some(loaded) = &mut slot.loaded else {
                continue;
            };
            loaded.hear_news();
            if std::mem::take(&mut loaded.wants_editor_closed) {
                slot.close_editor();
                slot.save(&self.shared);
            } else if is_due(loaded.save_at) {
                slot.save(&self.shared);
            }
            if let Some(loaded) = &mut slot.loaded
                && is_due(loaded.restart_at)
            {
                loaded.restart_at = None;
                self.take_out(index);
            }
        }
        self.start_missing();
        let loaded = self.slots.iter().filter_map(|slot| slot.loaded.as_ref());
        loaded
            .flat_map(|it| [it.save_at, it.restart_at])
            .flatten()
            .min()
    }

    pub fn open_editor(&mut self, plugin: &str) {
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.wanted.id == plugin) else {
            return;
        };
        match slot.open_editor(&self.shared) {
            Ok(()) => slot.report_ready(),
            Err(problem) if slot.loaded.is_some() => {
                eprintln!(
                    "The window of {} didn't open: {problem:#}",
                    slot.wanted.name
                );
                slot.close_editor();
                slot.report_ready();
            }
            Err(problem) => slot.fail(&problem, &self.shared),
        }
    }

    pub fn close_editor(&mut self, plugin: &str) {
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.wanted.id == plugin) {
            slot.close_editor();
            slot.save(&self.shared);
        }
    }

    /// Takes the plugin's state from its file, which somebody else has written.
    pub fn reload_state(&mut self, plugin: &str) {
        let Some(index) = self.slots.iter().position(|slot| slot.wanted.id == plugin) else {
            return;
        };
        self.take_out(index);
        self.slots[index].restore();
        self.start_missing();
    }

    /// The plugin that gets the messages for this window.
    pub fn owner_of(&self, window: HWND) -> Option<&'static Suspect> {
        let loaded = self.slots.iter().filter_map(|slot| slot.loaded.as_ref());
        let owner = { loaded }.find(|it| it.plugin.owns_window(window))?;
        Some(owner.suspect)
    }
}

impl Drop for Rack {
    /// Saves everything and unloads the plugins.
    fn drop(&mut self) {
        self.rearrange(Vec::new());
        // All of them before the first is unloaded, which can hang or crash.
        for slot in &mut self.slots {
            slot.close_editor();
            slot.save(&self.shared);
        }
        for slot in &mut self.slots {
            slot.unload(&self.shared);
        }
    }
}

impl Slot {
    fn new(wanted: &chain::Plugin) -> Slot {
        Slot {
            wanted: wanted.clone(),
            loaded: None,
            has_failed: false,
        }
    }

    fn holds(&self, plugin: &chain::Plugin) -> bool {
        let is = &self.wanted;
        (&is.id, &is.path, is.format, &is.class_id)
            == (&plugin.id, &plugin.path, plugin.format, &plugin.class_id)
    }

    fn voice(&self) -> Option<Arc<Voice>> {
        self.loaded.as_ref()?.voice.clone()
    }

    /// Only after the voice was taken out of the order in use.
    fn drop_voice(&mut self) {
        if let Some(loaded) = &mut self.loaded {
            loaded.voice = None;
        }
    }

    fn load(&mut self, shared: &Shared) -> Result<&mut Loaded> {
        if self.loaded.is_none() {
            self.report_loading();
            let suspect = Suspect::new(&self.wanted.id);
            let attention = shared.attention.clone();
            let plugin = suspect.run(|| {
                let wanted = &self.wanted;
                let wake = move || attention.set();
                plugins::Plugin::load(&wanted.path, wanted.format, &wanted.class_id, wake)
            })?;
            blame::catch_crashes();
            suspect.set_code(plugin.addresses());
            self.loaded = Some(Loaded {
                voice: None,
                plugin,
                suspect,
                latency_frames: 0,
                saved: None,
                has_unread_file: false,
                save_at: None,
                restart_at: None,
                restarts_in_vain: 0,
                wants_editor_closed: false,
                has_no_window: false,
            });
            self.restore();
        }
        Ok(self.loaded.as_mut().expect("just loaded"))
    }

    fn start(&mut self, sample_rate: u32, shared: &Shared) -> Result<()> {
        let loaded = self.load(shared)?;
        let suspect = loaded.suspect;
        let mut audio = suspect.run(|| loaded.prepare(sample_rate))?;
        suspect.run(|| audio.warm_up());
        let latency_frames = audio.latency_frames();
        loaded.restarts_in_vain = if latency_frames == loaded.latency_frames {
            (loaded.restarts_in_vain + 1).min(MOST_DOUBLINGS)
        } else {
            0
        };
        loaded.latency_frames = latency_frames;
        let fill_frames = latency_frames.min(sample_rate);
        loaded.voice = Some(Arc::new(Voice {
            sound: UnsafeCell::new(VoiceSound {
                audio,
                mix: 0.0,
                frames_to_fill: fill_frames,
            }),
            is_wanted: AtomicBool::new(true),
            is_out: AtomicBool::new(false),
            latency_frames,
            fill_frames,
            suspect,
        }));
        Ok(())
    }

    fn open_editor(&mut self, shared: &Shared) -> Result<()> {
        self.load(shared)?;
        self.report_loading();
        let title = &self.wanted.name;
        let loaded = self.loaded.as_mut().expect("just loaded");
        let opened = loaded.suspect.run(|| loaded.plugin.open_editor(title));
        loaded.has_no_window = opened.is_err();
        opened
    }

    fn close_editor(&mut self) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if loaded.plugin.is_editor_open() {
            loaded.suspect.run(|| loaded.plugin.close_editor());
            report(&Report::EditorClosed {
                plugin: self.wanted.id.clone(),
            });
        }
    }

    /// Goes back to the saved state.
    fn restore(&mut self) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        let path = plugin_state_file(&self.wanted.id);
        let restored = read_state(&path).and_then(|state| {
            let Some(state) = state else {
                return Ok(());
            };
            loaded.suspect.run(|| loaded.plugin.restore(&state))?;
            loaded.saved = Some(fingerprint(&state));
            loaded.save_at = None;
            loaded.has_unread_file = false;
            Ok(())
        });
        if let Err(problem) = restored {
            loaded.has_unread_file = true;
            let name = &self.wanted.name;
            eprintln!("The settings of {name} couldn't be loaded: {problem:#}");
        }
    }

    /// Writes the plugin's state to disk if it isn't there already. A file that couldn't be loaded
    /// stays until the user changes something, and is then kept next to the new one.
    fn save(&mut self, shared: &Shared) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        loaded.hear_news();
        let was_edited = loaded.save_at.take().is_some();
        if loaded.has_unread_file && !was_edited {
            return;
        }
        let saved = loaded.suspect.run(|| -> Result<()> {
            if was_edited {
                loaded.flush_edits(shared)?;
            }
            let state = loaded.plugin.save()?;
            let fingerprint = fingerprint(&state);
            if loaded.saved != Some(fingerprint) {
                let path = plugin_state_file(&self.wanted.id);
                if loaded.has_unread_file && path.exists() {
                    fs::copy(&path, path.with_extension("broken.state"))?;
                }
                loaded.has_unread_file = false;
                write_whole(&path, &state)?;
                loaded.saved = Some(fingerprint);
            }
            Ok(())
        });
        if let Err(problem) = saved {
            loaded.save_at = was_edited.then(|| Instant::now() + SAVE_AGAIN_AFTER);
            let name = &self.wanted.name;
            eprintln!("The settings of {name} couldn't be saved: {problem:#}");
        }
    }

    fn unload(&mut self, shared: &Shared) {
        self.close_editor();
        self.save(shared);
        if let Some(loaded) = self.loaded.take() {
            let suspect = loaded.suspect;
            suspect.run(|| drop(loaded));
            suspect.set_code(0..0);
        }
    }

    fn fail(&mut self, problem: &anyhow::Error, shared: &Shared) {
        eprintln!("{} doesn't work: {problem:#}", self.wanted.name);
        self.has_failed = true;
        self.unload(shared);
        report(&Report::PluginFailed {
            plugin: self.wanted.id.clone(),
            reason: problem.to_string(),
        });
    }

    fn report_loading(&self) {
        report(&Report::PluginLoading {
            plugin: self.wanted.id.clone(),
        });
    }

    fn report_ready(&self) {
        if let Some(loaded) = &self.loaded {
            report(&Report::PluginReady {
                plugin: self.wanted.id.clone(),
                latency_frames: loaded.latency_frames,
                has_editor: loaded.plugin.has_editor() && !loaded.has_no_window,
            });
        }
    }
}

impl Loaded {
    /// Gets the plugin ready for sound. What it says meanwhile is about just that, and no reason
    /// to save it or to start it again.
    fn prepare(&mut self, sample_rate: u32) -> Result<PluginAudio> {
        self.hear_news();
        let audio = self.plugin.prepare(sample_rate.into(), MAX_BLOCK)?;
        self.wants_editor_closed |= self.plugin.news().wants_editor_closed;
        self.restart_at = None;
        Ok(audio)
    }

    fn hear_news(&mut self) {
        let news = self.plugin.news();
        let now = Instant::now();
        if news.is_edited {
            self.save_at.get_or_insert(now + SAVE_AFTER);
        }
        if news.needs_restart {
            let wait = RESTART_AFTER * 2_u32.pow(self.restarts_in_vain);
            self.restart_at.get_or_insert(now + wait);
        }
        self.wants_editor_closed |= news.wants_editor_closed;
    }

    /// Edits normally reach the half that knows the state with the next block of sound.
    fn flush_edits(&mut self, shared: &Shared) -> Result<()> {
        match &self.voice {
            None => self.prepare(USUAL_SAMPLE_RATE)?.flush(),
            Some(voice) if shared.is_silent() => {
                if let Some(mut turn) = shared.try_turn() {
                    turn.sound_of(voice).audio.flush();
                }
            }
            Some(_) => {}
        }
        Ok(())
    }
}

/// Which voices change places: a single one if that explains the new order, else all.
fn moved<T: Clone>(old: &[T], new: &[T], is_same: impl Fn(&T, &T) -> bool) -> Vec<T> {
    let without = |list: &[T], left_out: &T| -> Vec<T> {
        let is_other = |it: &&T| !is_same(it, left_out);
        list.iter().filter(is_other).cloned().collect()
    };
    let is_equal = |a: &[T], b: &[T]| a.iter().zip(b).all(|(a, b)| is_same(a, b));
    if is_equal(old, new) {
        return Vec::new();
    }
    let explains = |it: &&T| is_equal(&without(old, it), &without(new, it));
    match old.iter().find(explains) {
        Some(one) => vec![one.clone()],
        None => old.to_vec(),
    }
}

fn read_state(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut state = Vec::new();
    let most = MAX_STATE_BYTES as u64 + 1;
    file.take(most).read_to_end(&mut state)?;
    ensure!((state.len() as u64) < most, "The file is too big.");
    Ok(Some(state))
}

fn fingerprint(state: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    state.hash(&mut hasher);
    hasher.finish()
}

/// Nobody is there to hear it once the window is gone, and then this process ends anyway.
fn report(report: &Report) {
    let _ = pipe::send(report);
}
