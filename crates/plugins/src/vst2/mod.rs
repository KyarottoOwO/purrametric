//! VST2 plugins, for people who still have some.

mod abi;

use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, c_void};
use std::ops::Range;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicI32, AtomicPtr};

use anyhow::{Context, Result, bail, ensure};
use chain::PluginFormat;
use chain::message::FoundPlugin;
use windows::Win32::Foundation::HWND;

use self::abi::{
    EFFECT_MAGIC, EditorRect, Effect, EntryPoint, SHELL_CATEGORY, Speakers, Time, VST_VERSION, ask,
    asked, flag, thread_kind, time_flag,
};
use crate::audio::{AudioCall, Channels, Started};
use crate::editor::{Size, View, resize_contents};
use crate::library::{Function, Library};
use crate::plugin::{Format, name_or_file};
use crate::signals::Signals;
use crate::{HOST_NAME, MAX_CHANNELS, MAX_STATE_BYTES};

const TEMPO: f64 = 120.0;
/// The nominal lengths are 8 to 64 bytes, but plugins write past them.
const TEXT_BYTES: usize = 1024;
const WHOLE_BANK: i32 = 0;
/// Before anybody has said something else.
const USUAL_SAMPLE_RATE: i32 = 48_000;
const USUAL_BLOCK_FRAMES: i32 = 480;
const MOST_IN_SHELL: usize = 1000;

thread_local! {
    static IS_PROCESSING: Cell<bool> = const { Cell::new(false) };
    /// Which plugin of a shell to load. Asked for before the plugin knows its host.
    static WANTED_ID: Cell<i32> = const { Cell::new(0) };
}

/// What the plugin's questions are answered from. It has a pointer to this.
struct HostSide {
    signals: Arc<Signals>,
    /// The editor's window, or null.
    window: AtomicPtr<c_void>,
    sample_rate: AtomicI32,
    block_frames: AtomicI32,
    /// Written by the audio thread; plugins read it there.
    time: UnsafeCell<Time>,
}

/// An open plugin, closed when dropped.
struct Opened {
    effect: NonNull<Effect>,
    host: Box<HostSide>,
    library: Library,
}

impl Opened {
    fn load(path: &Path, id: i32, signals: &Arc<Signals>) -> Result<Opened> {
        let library = Library::load(path, PluginFormat::Vst2)?;
        let entry = (library.find(c"VSTPluginMain"))
            .or_else(|| library.find(c"main"))
            .context("This isn't a plugin.")?;
        WANTED_ID.set(id);
        // SAFETY: these exports have this type.
        let effect = unsafe { std::mem::transmute::<Function, EntryPoint>(entry)(answer) };
        let effect = NonNull::new(effect).context("This plugin didn't start.")?;
        // SAFETY: every plugin's effect starts with this number.
        let is_effect = unsafe { effect.as_ref() }.magic == EFFECT_MAGIC;
        ensure!(is_effect, "This plugin didn't start.");
        let host = Box::new(HostSide {
            signals: signals.clone(),
            window: AtomicPtr::default(),
            sample_rate: AtomicI32::new(USUAL_SAMPLE_RATE),
            block_frames: AtomicI32::new(USUAL_BLOCK_FRAMES),
            time: UnsafeCell::new(Time {
                sample_rate: f64::from(USUAL_SAMPLE_RATE),
                tempo: TEMPO,
                beats_per_bar: 4,
                beat_unit: 4,
                flags: time_flag::PLAYING
                    | time_flag::HAS_QUARTER_NOTE
                    | time_flag::HAS_TEMPO
                    | time_flag::HAS_BEATS,
                ..Time::default()
            }),
        });
        // SAFETY: this field is there for the host; `host` lives until the effect is closed.
        unsafe { (*effect.as_ptr()).for_host = (&raw const *host).cast_mut().cast() };
        let opened = Opened {
            effect,
            host,
            library,
        };
        opened.tell(ask::OPEN);
        Ok(opened)
    }

    /// Copied out, because plugins change their effect whenever they like.
    fn flags(&self) -> i32 {
        // SAFETY: the effect is there until it is closed.
        unsafe { (*self.effect.as_ptr()).flags }
    }

    fn has(&self, flag: i32) -> bool {
        self.flags() & flag != 0
    }

    fn ask(&self, what: i32, index: i32, value: isize, pointer: *mut c_void, option: f32) -> isize {
        let effect = self.effect.as_ptr();
        // SAFETY: the effect is open, and each caller passes what this question needs.
        unsafe {
            match (*effect).dispatch {
                Some(dispatch) => dispatch(effect, what, index, value, pointer, option),
                None => 0,
            }
        }
    }

    fn tell(&self, what: i32) -> isize {
        self.ask(what, 0, 0, ptr::null_mut(), 0.0)
    }

    /// The text a plugin answers with, and the number that came with it.
    fn text(&self, what: i32) -> (String, isize) {
        let mut buffer = [0_u8; TEXT_BYTES];
        let answer = self.ask(what, 0, 0, buffer.as_mut_ptr().cast(), 0.0);
        let text = CStr::from_bytes_until_nul(&buffer).unwrap_or_default();
        (text.to_string_lossy().trim().to_owned(), answer)
    }

    fn is_shell(&self) -> bool {
        self.tell(ask::CATEGORY) == SHELL_CATEGORY
    }

    fn id(&self) -> i32 {
        // SAFETY: the effect is there until it is closed.
        unsafe { (*self.effect.as_ptr()).id }
    }

    fn editor_size(&self) -> Option<Size> {
        let mut rect: *const EditorRect = ptr::null();
        self.ask(ask::EDITOR_RECT, 0, 0, (&raw mut rect).cast(), 0.0);
        // SAFETY: null, or a rectangle of the plugin.
        let rect = unsafe { rect.as_ref() }?;
        Some(Size {
            width: i32::from(rect.right) - i32::from(rect.left),
            height: i32::from(rect.bottom) - i32::from(rect.top),
        })
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // Frees the effect; the library goes afterwards.
        self.tell(ask::CLOSE);
    }
}

pub fn list(path: &Path) -> Result<Vec<FoundPlugin>> {
    let nobody = Arc::new(Signals::new(|| ()));
    let opened = Opened::load(path, 0, &nobody)?;
    let vendor = opened.text(ask::VENDOR).0;
    let found = |name: String, id: i32| FoundPlugin {
        name: name_or_file(name, path),
        vendor: vendor.clone(),
        format: PluginFormat::Vst2,
        path: path.to_owned(),
        class_id: id_text(id),
    };
    if opened.is_shell() {
        let mut plugins = Vec::new();
        while plugins.len() < MOST_IN_SHELL {
            let (name, id) = opened.text(ask::NEXT_IN_SHELL);
            if id == 0 || name.is_empty() {
                break;
            }
            plugins.push(found(name, id as i32));
        }
        return Ok(plugins);
    }
    if opened.has(flag::IS_SYNTH) {
        return Ok(Vec::new());
    }
    Ok(vec![found(opened.text(ask::NAME).0, opened.id())])
}

fn id_text(id: i32) -> String {
    format!("{id:08X}")
}

pub struct Vst2 {
    opened: Rc<Opened>,
    is_active: bool,
}

impl Vst2 {
    pub fn load(path: &Path, class_id: &str, signals: &Arc<Signals>) -> Result<Vst2> {
        let id = u32::from_str_radix(class_id, 16).unwrap_or(0) as i32;
        let opened = Opened::load(path, id, signals)?;
        ensure!(
            !opened.has(flag::IS_SYNTH),
            "This plugin makes sound of its own, so it can't be used here."
        );
        ensure!(
            opened.has(flag::CAN_REPLACE),
            "This plugin is too old to be used here."
        );
        Ok(Vst2 {
            opened: Rc::new(opened),
            is_active: false,
        })
    }

    /// Asks for stereo, or for mono if the plugin has only one channel. Says how many it uses.
    fn agree_on_channels(&self, inputs: usize, outputs: usize) -> (usize, usize) {
        let accepts = |mut input: Speakers, mut output: Speakers| {
            let (input, output) = ((&raw mut input) as isize, (&raw mut output).cast());
            self.opened.ask(ask::SET_SPEAKERS, 0, input, output, 0.0) == 1
        };
        // JUCE says yes to mono, keeps showing two channels and then fills only the first. So
        // mono is only for plugins that show no more than that.
        let is_stereo = accepts(Speakers::stereo(), Speakers::stereo());
        if !is_stereo && (inputs == 1 || outputs == 1) {
            accepts(Speakers::mono(), Speakers::mono());
        }
        (inputs.min(2), outputs.min(2))
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.is_active) {
            self.opened.tell(ask::STOP_PROCESSING);
            self.set_power(false);
        }
    }

    fn set_power(&self, is_on: bool) {
        self.opened
            .ask(ask::SET_POWER, 0, isize::from(is_on), ptr::null_mut(), 0.0);
    }

    /// The values of all parameters, for plugins that don't save themselves.
    fn values(&self) -> Vec<f32> {
        let effect = self.opened.effect.as_ptr();
        // SAFETY: the effect is open, and only asked for parameters it has.
        unsafe {
            let Some(get) = (*effect).get_parameter else {
                return Vec::new();
            };
            (0..(*effect).parameters)
                .map(|index| get(effect, index))
                .collect()
        }
    }
}

impl Drop for Vst2 {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start of a saved state, followed by the plugin's id, one of the kinds below and the rest.
const STATE_MAGIC: &[u8; 4] = b"VST2";
const OWN_STATE: u8 = 1;
const PARAMETER_VALUES: u8 = 2;

impl Format for Vst2 {
    fn start(&mut self, sample_rate: f64, max_frames: usize) -> Result<Started> {
        self.stop();
        let opened = &self.opened;
        let host = &opened.host;
        host.sample_rate.store(sample_rate as i32, Relaxed);
        host.block_frames.store(max_frames as i32, Relaxed);
        // SAFETY: no audio thread is using the plugin by the contract of `Format`.
        unsafe { (*host.time.get()).sample_rate = sample_rate };
        let null = ptr::null_mut();
        opened.ask(ask::SET_SAMPLE_RATE, 0, 0, null, sample_rate as f32);
        opened.ask(ask::SET_BLOCK_SIZE, 0, max_frames as isize, null, 0.0);

        let effect = opened.effect.as_ptr();
        // SAFETY: the effect is open.
        let shown = || unsafe { ((*effect).inputs, (*effect).outputs) };
        let count = |channels: i32| usize::try_from(channels).unwrap_or(0);
        let before = shown();
        let used = self.agree_on_channels(count(before.0), count(before.1));
        let (inputs, outputs) = (count(shown().0), count(shown().1));
        ensure!(
            used.0 > 0 && used.1 > 0 && inputs >= used.0 && outputs >= used.1,
            "This plugin has no way in or out for sound."
        );
        ensure!(
            inputs + outputs <= MAX_CHANNELS,
            "This plugin has too many channels."
        );
        self.set_power(true);
        self.is_active = true;
        self.opened.tell(ask::START_PROCESSING);
        let call = Vst2Call {
            effect: self.opened.effect,
            host: &raw const *self.opened.host,
        };
        // SAFETY: the effect is open.
        let latency = unsafe { (*effect).latency_frames };
        Ok(Started {
            call: Box::new(call),
            inputs: Channels::new(inputs, max_frames),
            outputs: Channels::new(outputs, max_frames),
            used_inputs: used.0,
            used_outputs: used.1,
            latency_frames: u32::try_from(latency).unwrap_or(0),
        })
    }

    fn save(&self) -> Result<Vec<u8>> {
        let mut state = STATE_MAGIC.to_vec();
        state.extend_from_slice(&self.opened.id().to_be_bytes());
        if !self.opened.has(flag::SAVES_ITSELF) {
            state.push(PARAMETER_VALUES);
            state.extend(self.values().into_iter().flat_map(f32::to_le_bytes));
            return Ok(state);
        }
        let mut chunk: *const u8 = ptr::null();
        let place = (&raw mut chunk).cast();
        let length = self.opened.ask(ask::GET_STATE, WHOLE_BANK, 0, place, 0.0);
        let length = usize::try_from(length).unwrap_or(0);
        ensure!(
            !chunk.is_null() && (1..=MAX_STATE_BYTES).contains(&length),
            "This plugin didn't hand over its settings."
        );
        state.push(OWN_STATE);
        // SAFETY: the plugin's memory, as long as it said, until the next call into it.
        state.extend_from_slice(unsafe { std::slice::from_raw_parts(chunk, length) });
        Ok(state)
    }

    fn restore(&self, state: &[u8]) -> Result<()> {
        let rest = state.strip_prefix(STATE_MAGIC);
        let (id, rest) = (rest.and_then(|rest| rest.split_first_chunk::<4>()))
            .context("These aren't plugin settings.")?;
        ensure!(
            *id == self.opened.id().to_be_bytes(),
            "These settings belong to another plugin."
        );
        match rest.split_first() {
            Some((&OWN_STATE, chunk)) => {
                let (length, chunk) = (chunk.len() as isize, chunk.as_ptr().cast_mut().cast());
                (self.opened).ask(ask::SET_STATE, WHOLE_BANK, length, chunk, 0.0);
            }
            Some((&PARAMETER_VALUES, values)) => {
                let effect = self.opened.effect.as_ptr();
                // SAFETY: the effect is open, and only given parameters it has.
                unsafe {
                    let (set, count) = ((*effect).set_parameter, (*effect).parameters);
                    let set = set.context("This plugin has no settings.")?;
                    let values = values.as_chunks::<4>().0.iter();
                    for (index, value) in (0..count).zip(values) {
                        set(effect, index, f32::from_le_bytes(*value).clamp(0.0, 1.0));
                    }
                }
            }
            _ => bail!("These settings are damaged."),
        }
        Ok(())
    }

    fn has_editor(&self) -> bool {
        self.opened.has(flag::HAS_EDITOR)
    }

    fn view(&self) -> Result<Box<dyn View>> {
        Ok(Box::new(Vst2View {
            opened: self.opened.clone(),
        }))
    }

    fn addresses(&self) -> Range<usize> {
        self.opened.library.addresses()
    }
}

struct Vst2Call {
    effect: NonNull<Effect>,
    host: *const HostSide,
}

impl AudioCall for Vst2Call {
    fn process(&mut self, inputs: &mut Channels, outputs: &mut Channels, frames: usize) -> bool {
        // SAFETY: `Plugin` keeps the effect open and the host side alive for as long as this
        // exists. Only this thread touches the time. All channels hold at least `frames`.
        unsafe {
            let effect = self.effect.as_ptr();
            let Some(process) = (*effect).process else {
                return false;
            };
            IS_PROCESSING.set(true);
            let (inputs, outputs) = (inputs.pointers(), outputs.pointers());
            process(effect, inputs.as_ptr(), outputs.as_ptr(), frames as i32);
            IS_PROCESSING.set(false);
            let time = (*self.host).time.get();
            (*time).frame += frames as f64;
            (*time).quarter_note = (*time).frame / (*time).sample_rate * TEMPO / 60.0;
        }
        true
    }
}

struct Vst2View {
    opened: Rc<Opened>,
}

impl View for Vst2View {
    fn knows_scaling(&self) -> bool {
        let feature = c"supportsViewDpiScaling".as_ptr().cast_mut().cast();
        self.opened.ask(ask::CAN_DO, 0, 0, feature, 0.0) == 1
    }

    fn set_scale(&self, scale: f32) {
        // An addition by PreSonus that JUCE and others understand.
        const PRESONUS: i32 = i32::from_be_bytes(*b"PreS");
        const SET_SCALE: isize = i32::from_be_bytes(*b"AeCs") as isize;
        if self.knows_scaling() {
            let null = ptr::null_mut();
            (self.opened).ask(ask::VENDOR_SPECIFIC, PRESONUS, SET_SCALE, null, scale);
        }
    }

    fn size(&self) -> Size {
        self.opened.editor_size().unwrap_or(Size {
            width: 400,
            height: 300,
        })
    }

    fn can_resize(&self) -> bool {
        false
    }

    fn attach(&self, window: HWND) -> Result<()> {
        self.opened.host.window.store(window.0, Relaxed);
        self.opened.ask(ask::OPEN_EDITOR, 0, 0, window.0, 0.0);
        Ok(())
    }

    fn nearest_size(&self, _: Size) -> Size {
        self.size()
    }

    fn window_resized(&self, _: Size) {}

    fn idle(&self) {
        self.opened.tell(ask::IDLE_EDITOR);
    }

    fn detach(&self) {
        self.opened.tell(ask::CLOSE_EDITOR);
        self.opened.host.window.store(ptr::null_mut(), Relaxed);
    }
}

/// Answers a plugin's questions. They come from any thread, and the first ones before the plugin
/// has an effect.
unsafe extern "C" fn answer(
    effect: *mut Effect,
    what: i32,
    index: i32,
    value: isize,
    pointer: *mut c_void,
    _option: f32,
) -> isize {
    // SAFETY: null, or an effect with our pointer in the field for hosts, which starts as null.
    let host = unsafe {
        (effect.as_ref())
            .and_then(|effect| effect.for_host.cast_const().cast::<HostSide>().as_ref())
    };
    match what {
        asked::VERSION => VST_VERSION,
        asked::WANTED_ID => WANTED_ID.get() as isize,
        asked::SAMPLE_RATE => {
            host.map_or(USUAL_SAMPLE_RATE, |host| host.sample_rate.load(Relaxed)) as isize
        }
        asked::BLOCK_SIZE => {
            host.map_or(USUAL_BLOCK_FRAMES, |host| host.block_frames.load(Relaxed)) as isize
        }
        asked::THREAD_KIND if IS_PROCESSING.get() => thread_kind::AUDIO,
        asked::THREAD_KIND => thread_kind::WINDOW,
        asked::TIME => host.map_or(0, |host| host.time.get() as isize),
        // SAFETY: the plugin has room for 64 bytes.
        asked::VENDOR | asked::PRODUCT => unsafe { copy_name(pointer) },
        asked::VENDOR_VERSION => 1,
        // SAFETY: null, or text with a zero at the end.
        asked::CAN_DO => isize::from(unsafe { can_do(pointer) }),
        asked::PARAMETER_CHANGED | asked::DISPLAY_CHANGED => {
            if let Some(host) = host {
                host.signals.edited();
            }
            0
        }
        asked::IO_CHANGED => {
            if let Some(host) = host {
                host.signals.needs_restart();
            }
            isize::from(host.is_some())
        }
        asked::RESIZE_WINDOW => {
            let window = host.map_or(ptr::null_mut(), |host| host.window.load(Relaxed));
            if window.is_null() {
                return 0;
            }
            let size = Size {
                width: index,
                height: value as i32,
            };
            resize_contents(HWND(window), size);
            1
        }
        _ => 0,
    }
}

/// # Safety
/// `target` is null or has room for the name.
unsafe fn copy_name(target: *mut c_void) -> isize {
    if target.is_null() {
        return 0;
    }
    let target = target.cast::<u8>();
    // SAFETY: the caller vouches for the room.
    unsafe {
        ptr::copy_nonoverlapping(HOST_NAME.as_ptr(), target, HOST_NAME.len());
        *target.add(HOST_NAME.len()) = 0;
    }
    1
}

/// # Safety
/// `feature` is null or text with a zero at the end.
unsafe fn can_do(feature: *mut c_void) -> bool {
    const FEATURES: [&CStr; 3] = [c"sendVstTimeInfo", c"sizeWindow", c"startStopProcess"];
    // SAFETY: the caller vouches for the text.
    !feature.is_null() && FEATURES.contains(&unsafe { CStr::from_ptr(feature.cast()) })
}
