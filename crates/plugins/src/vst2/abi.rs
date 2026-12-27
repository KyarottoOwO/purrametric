// SPDX-License-Identifier: BSD-3-Clause AND MIT
// Follows two descriptions made without Steinberg's SDK; NOTICE.md names them and their licences.
//! What a VST2 plugin and its host look like to each other.

use std::ffi::c_void;

/// "VstP"
pub const EFFECT_MAGIC: i32 = i32::from_be_bytes(*b"VstP");
/// VST 2.4
pub const VST_VERSION: isize = 2400;

pub type Dispatch = unsafe extern "C" fn(*mut Effect, i32, i32, isize, *mut c_void, f32) -> isize;
pub type EntryPoint = unsafe extern "C" fn(Dispatch) -> *mut Effect;
type Process<T> = unsafe extern "C" fn(*mut Effect, *const *mut T, *const *mut T, i32);

#[repr(C)]
pub struct Effect {
    pub magic: i32,
    pub dispatch: Option<Dispatch>,
    _process_adding: Option<Process<f32>>,
    pub set_parameter: Option<unsafe extern "C" fn(*mut Effect, i32, f32)>,
    pub get_parameter: Option<unsafe extern "C" fn(*mut Effect, i32) -> f32>,
    pub programs: i32,
    pub parameters: i32,
    pub inputs: i32,
    pub outputs: i32,
    pub flags: i32,
    pub for_host: *mut c_void,
    _for_host_too: isize,
    pub latency_frames: i32,
    _real_qualities: i32,
    _off_qualities: i32,
    _io_ratio: f32,
    _object: *mut c_void,
    _user: *mut c_void,
    pub id: i32,
    pub version: i32,
    pub process: Option<Process<f32>>,
    _process_f64: Option<Process<f64>>,
    _future: [u8; 56],
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Effect>() == 192);
    assert!(std::mem::offset_of!(Effect, programs) == 40);
    assert!(std::mem::offset_of!(Effect, for_host) == 64);
    assert!(std::mem::offset_of!(Effect, latency_frames) == 80);
    assert!(std::mem::offset_of!(Effect, id) == 112);
    assert!(std::mem::offset_of!(Effect, process) == 120);
};

/// Bits of [`Effect::flags`].
pub mod flag {
    pub const HAS_EDITOR: i32 = 1;
    pub const CAN_REPLACE: i32 = 1 << 4;
    pub const SAVES_ITSELF: i32 = 1 << 5;
    pub const IS_SYNTH: i32 = 1 << 8;
}

/// What the host asks of a plugin.
pub mod ask {
    pub const OPEN: i32 = 0;
    pub const CLOSE: i32 = 1;
    pub const SET_SAMPLE_RATE: i32 = 10;
    pub const SET_BLOCK_SIZE: i32 = 11;
    pub const SET_POWER: i32 = 12;
    pub const EDITOR_RECT: i32 = 13;
    pub const OPEN_EDITOR: i32 = 14;
    pub const CLOSE_EDITOR: i32 = 15;
    pub const IDLE_EDITOR: i32 = 19;
    pub const GET_STATE: i32 = 23;
    pub const SET_STATE: i32 = 24;
    pub const CATEGORY: i32 = 35;
    pub const SET_SPEAKERS: i32 = 42;
    pub const NAME: i32 = 45;
    pub const VENDOR: i32 = 47;
    pub const VENDOR_SPECIFIC: i32 = 50;
    pub const CAN_DO: i32 = 51;
    pub const NEXT_IN_SHELL: i32 = 70;
    pub const START_PROCESSING: i32 = 71;
    pub const STOP_PROCESSING: i32 = 72;
}

/// A file with many plugins in it, as an answer to [`ask::CATEGORY`].
pub const SHELL_CATEGORY: isize = 10;

/// What a plugin asks of its host.
pub mod asked {
    pub const PARAMETER_CHANGED: i32 = 0;
    pub const VERSION: i32 = 1;
    pub const WANTED_ID: i32 = 2;
    pub const TIME: i32 = 7;
    pub const IO_CHANGED: i32 = 13;
    pub const RESIZE_WINDOW: i32 = 15;
    pub const SAMPLE_RATE: i32 = 16;
    pub const BLOCK_SIZE: i32 = 17;
    pub const THREAD_KIND: i32 = 23;
    pub const VENDOR: i32 = 32;
    pub const PRODUCT: i32 = 33;
    pub const VENDOR_VERSION: i32 = 34;
    pub const CAN_DO: i32 = 37;
    pub const DISPLAY_CHANGED: i32 = 42;
}

/// Answers to [`asked::THREAD_KIND`].
pub mod thread_kind {
    pub const WINDOW: isize = 1;
    pub const AUDIO: isize = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorRect {
    pub top: i16,
    pub left: i16,
    pub bottom: i16,
    pub right: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Speaker {
    _position: [f32; 4],
    _name: [u8; 64],
    kind: i32,
    _future: [u8; 28],
}

const _: () = assert!(size_of::<Speaker>() == 112);

#[repr(C)]
pub struct Speakers {
    arrangement: i32,
    channels: i32,
    speakers: [Speaker; 8],
}

impl Speakers {
    pub fn mono() -> Speakers {
        Speakers::new(0, &[0])
    }

    pub fn stereo() -> Speakers {
        const LEFT: i32 = 1;
        const RIGHT: i32 = 2;
        Speakers::new(1, &[LEFT, RIGHT])
    }

    fn new(arrangement: i32, kinds: &[i32]) -> Speakers {
        let unused = Speaker {
            _position: [0.0; 4],
            _name: [0; 64],
            kind: 0,
            _future: [0; 28],
        };
        let mut speakers = [unused; 8];
        for (speaker, kind) in speakers.iter_mut().zip(kinds) {
            speaker.kind = *kind;
        }
        Speakers {
            arrangement,
            channels: kinds.len() as i32,
            speakers,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Time {
    pub frame: f64,
    pub sample_rate: f64,
    pub nanoseconds: f64,
    pub quarter_note: f64,
    pub tempo: f64,
    pub bar_start: f64,
    pub cycle_start: f64,
    pub cycle_end: f64,
    pub beats_per_bar: i32,
    pub beat_unit: i32,
    pub smpte_offset: i32,
    pub smpte_frame_rate: i32,
    pub frames_to_next_clock: i32,
    pub flags: i32,
}

const _: () = assert!(size_of::<Time>() == 88);

/// Bits of [`Time::flags`].
pub mod time_flag {
    pub const PLAYING: i32 = 1 << 1;
    pub const HAS_QUARTER_NOTE: i32 = 1 << 9;
    pub const HAS_TEMPO: i32 = 1 << 10;
    pub const HAS_BEATS: i32 = 1 << 13;
}
