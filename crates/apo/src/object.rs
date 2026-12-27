//! The COM object Windows' audio engine talks to.
//!
//! It is written by hand because the engine aggregates: it puts the object inside one of its own,
//! which then answers for identity and lifetime. `#[implement]` has no way to do that.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dsp::Sound;
use link::{APO_CLASS, LiveShape, Scope, SettingsFile};
use windows::Win32::Foundation::{
    CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, HANDLE,
    S_FALSE, S_OK,
};
use windows::Win32::Media::Audio::Apo::{
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG, APO_FLAG_DEFAULT,
    APO_FLAG_INPLACE, APO_REG_PROPERTIES, APOERR_ALREADY_INITIALIZED, APOERR_ALREADY_UNLOCKED,
    APOERR_APO_LOCKED, APOERR_FORMAT_NOT_SUPPORTED, APOERR_INVALID_APO_CLSID,
    APOERR_INVALID_OUTPUT_MAXFRAMECOUNT, APOERR_NOT_INITIALIZED, APOERR_NUM_CONNECTIONS_INVALID,
    APOInitBaseStruct, APOInitSystemEffects, APOInitSystemEffects2, APOInitSystemEffects3,
    BUFFER_INVALID, BUFFER_SILENT, BUFFER_VALID, IAudioMediaType, IAudioProcessingObject,
    IAudioProcessingObject_Vtbl, IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectConfiguration_Vtbl, IAudioProcessingObjectRT,
    IAudioProcessingObjectRT_Vtbl, IAudioSystemEffects, IAudioSystemEffects_Vtbl,
    IAudioSystemEffects2, IAudioSystemEffects2_Vtbl,
};
use windows::Win32::Media::Audio::IMMDeviceCollection;
use windows::Win32::Media::KernelStreaming::{
    AUDIO_EFFECT_TYPE_EQUALIZER, AUDIO_EFFECT_TYPE_NOISE_SUPPRESSION,
    AUDIO_SIGNALPROCESSINGMODE_DEFAULT, AUDIO_SIGNALPROCESSINGMODE_RAW,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};

use crate::Use;
use crate::format::{self, StreamFormat};
use crate::media_type::float_media_type;
use crate::stream::Stream;

const CONNECTION_DESCRIPTOR_SIGNATURE: u32 = u32::from_be_bytes(*b"ACDS");
const TEN_MS: Duration = Duration::from_millis(10);

/// Which field of [`Apo`] an interface pointer points at.
const IDENTITY: usize = 0;
const OBJECT: usize = 1;
const REALTIME: usize = 2;
const CONFIGURATION: usize = 3;
const EFFECTS: usize = 4;

/// An interface pointer is the address of one of the first five fields, so they stay in this order.
#[repr(C)]
pub struct Apo {
    identity: &'static IUnknown_Vtbl,
    object: &'static IAudioProcessingObject_Vtbl,
    realtime: &'static IAudioProcessingObjectRT_Vtbl,
    configuration: &'static IAudioProcessingObjectConfiguration_Vtbl,
    effects: &'static IAudioSystemEffects2_Vtbl,
    /// Who answers for identity and lifetime: the engine's object around this one, or `identity`.
    /// Not counted, or both would live for ever.
    outer: *mut c_void,
    references: AtomicU32,
    control: Mutex<Control>,
    /// Replaced only while unlocked. In between it belongs to the audio thread.
    stream: UnsafeCell<Option<Stream>>,
    has_failed: AtomicBool,
    _use: Use,
}

#[derive(Default)]
struct Control {
    is_initialized: bool,
    is_locked: bool,
    mode: GUID,
    /// Stays `None` when the engine only wants to know what this object can do.
    device_key: Option<String>,
    channels: u32,
    delay: Duration,
}

static IDENTITY_CALLS: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: identity_query,
    AddRef: identity_add_ref,
    Release: identity_release,
};
static OBJECT_CALLS: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: passed_to_outer::<OBJECT>(),
    Reset: reset,
    GetLatency: get_latency,
    GetRegistrationProperties: get_registration_properties,
    Initialize: initialize,
    IsInputFormatSupported: is_format_supported,
    IsOutputFormatSupported: is_format_supported,
    GetInputChannelCount: get_input_channel_count,
};
static REALTIME_CALLS: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: passed_to_outer::<REALTIME>(),
    APOProcess: process,
    CalcInputFrames: same_frame_count,
    CalcOutputFrames: same_frame_count,
};
static CONFIGURATION_CALLS: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl {
        base__: passed_to_outer::<CONFIGURATION>(),
        LockForProcess: lock_for_process,
        UnlockForProcess: unlock_for_process,
    };
static EFFECTS_CALLS: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl {
    base__: IAudioSystemEffects_Vtbl {
        base__: passed_to_outer::<EFFECTS>(),
    },
    GetEffectsList: get_effects_list,
};

impl Apo {
    /// # Safety
    /// `outer` must be null or a live object that outlives this one, and `object` writable.
    pub unsafe fn create(
        outer: *mut c_void,
        interface: &GUID,
        object: *mut *mut c_void,
    ) -> HRESULT {
        // SAFETY: promised by the caller.
        unsafe { *object = ptr::null_mut() };
        if !outer.is_null() && *interface != IUnknown::IID {
            return CLASS_E_NOAGGREGATION;
        }
        let apo = Box::into_raw(Box::new(Apo {
            identity: &IDENTITY_CALLS,
            object: &OBJECT_CALLS,
            realtime: &REALTIME_CALLS,
            configuration: &CONFIGURATION_CALLS,
            effects: &EFFECTS_CALLS,
            outer,
            references: AtomicU32::new(1),
            control: Mutex::default(),
            stream: UnsafeCell::new(None),
            has_failed: AtomicBool::new(false),
            _use: Use::begin(),
        }));
        // SAFETY: `apo` was just made and nobody else knows it. Its address is that of its first
        // field, which makes it a valid identity pointer. The reference from above is given back
        // after the query has taken its own.
        unsafe {
            if outer.is_null() {
                (*apo).outer = apo.cast();
            }
            let result = identity_query(apo.cast(), interface, object);
            identity_release(apo.cast());
            result
        }
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// # Safety
/// `this` must be the interface pointer that field number `FIELD` of a live [`Apo`] stands for.
unsafe fn owner<'a, const FIELD: usize>(this: *mut c_void) -> &'a Apo {
    // SAFETY: promised by the caller; the fields before it are pointers of the same size.
    unsafe { &*this.cast::<*const c_void>().sub(FIELD).cast::<Apo>() }
}

unsafe extern "system" fn identity_query(
    this: *mut c_void,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM passes valid pointers. Every field is a pointer to calls that start with those
    // of IUnknown. The reference is counted by the interface that is handed out, so all but
    // `IDENTITY` count on the outer object.
    unsafe {
        let field = match *interface {
            IUnknown::IID => IDENTITY,
            IAudioProcessingObject::IID => OBJECT,
            IAudioProcessingObjectRT::IID => REALTIME,
            IAudioProcessingObjectConfiguration::IID => CONFIGURATION,
            IAudioSystemEffects::IID | IAudioSystemEffects2::IID => EFFECTS,
            _ => {
                *object = ptr::null_mut();
                return E_NOINTERFACE;
            }
        };
        let found = this.cast::<*const IUnknown_Vtbl>().add(field);
        ((**found).AddRef)(found.cast());
        *object = found.cast();
        S_OK
    }
}

unsafe extern "system" fn identity_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: called through the identity pointer of a live object.
    unsafe { owner::<IDENTITY>(this) }
        .references
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn identity_release(this: *mut c_void) -> u32 {
    // SAFETY: called through the identity pointer of a live object. Whoever gives back the last
    // reference is the only one left, and the object came from `Box::into_raw`.
    unsafe {
        let left = owner::<IDENTITY>(this)
            .references
            .fetch_sub(1, Ordering::Release)
            - 1;
        if left == 0 {
            fence(Ordering::Acquire);
            drop(Box::from_raw(this.cast::<Apo>()));
        }
        left
    }
}

const fn passed_to_outer<const FIELD: usize>() -> IUnknown_Vtbl {
    IUnknown_Vtbl {
        QueryInterface: outer_query::<FIELD>,
        AddRef: outer_add_ref::<FIELD>,
        Release: outer_release::<FIELD>,
    }
}

/// # Safety
/// As for [`owner`].
unsafe fn outer_calls<const FIELD: usize>(
    this: *mut c_void,
) -> (*mut c_void, &'static IUnknown_Vtbl) {
    // SAFETY: the outer object outlives this one, and any COM object starts with a pointer to its
    // calls, which are part of a loaded program.
    unsafe {
        let outer = owner::<FIELD>(this).outer;
        (outer, &**outer.cast::<*const IUnknown_Vtbl>())
    }
}

unsafe extern "system" fn outer_query<const FIELD: usize>(
    this: *mut c_void,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: called through this very field, with COM's usual arguments.
    unsafe {
        let (outer, calls) = outer_calls::<FIELD>(this);
        (calls.QueryInterface)(outer, interface, object)
    }
}

unsafe extern "system" fn outer_add_ref<const FIELD: usize>(this: *mut c_void) -> u32 {
    // SAFETY: called through this very field.
    unsafe {
        let (outer, calls) = outer_calls::<FIELD>(this);
        (calls.AddRef)(outer)
    }
}

unsafe extern "system" fn outer_release<const FIELD: usize>(this: *mut c_void) -> u32 {
    // SAFETY: called through this very field.
    unsafe {
        let (outer, calls) = outer_calls::<FIELD>(this);
        (calls.Release)(outer)
    }
}

fn guarded(body: impl FnOnce() -> HRESULT) -> HRESULT {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(E_FAIL)
}

unsafe extern "system" fn reset(_: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn get_latency(this: *mut c_void, latency: *mut i64) -> HRESULT {
    if latency.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: called through this interface of a live object, with a place for the answer.
        unsafe {
            let hundreds_of_ns = owner::<OBJECT>(this).control().delay.as_nanos() / 100;
            *latency = hundreds_of_ns as i64;
        }
        S_OK
    })
}

unsafe extern "system" fn get_registration_properties(
    _: *mut c_void,
    properties: *mut *mut APO_REG_PROPERTIES,
) -> HRESULT {
    if properties.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: the memory is large enough, written as a whole, and the caller's to free.
        unsafe {
            let memory = CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>());
            *properties = memory.cast();
            if memory.is_null() {
                return E_OUTOFMEMORY;
            }
            properties.read().write(APO_REG_PROPERTIES {
                clsid: APO_CLASS,
                Flags: APO_FLAG(APO_FLAG_INPLACE.0 | APO_FLAG_DEFAULT.0),
                szFriendlyName: wide("Purrametric"),
                szCopyrightInfo: wide("The Purrametric contributors"),
                u32MajorVersion: 1,
                u32MinorVersion: 0,
                u32MinInputConnections: 1,
                u32MaxInputConnections: 1,
                u32MinOutputConnections: 1,
                u32MaxOutputConnections: 1,
                u32MaxInstances: u32::MAX,
                u32NumAPOInterfaces: 1,
                iidAPOInterfaceList: [IAudioProcessingObject::IID],
            });
        }
        S_OK
    })
}

fn wide<const N: usize>(text: &str) -> [u16; N] {
    let mut wide = [0; N];
    for (to, unit) in wide[..N - 1].iter_mut().zip(text.encode_utf16()) {
        *to = unit;
    }
    wide
}

/// What `Initialize` tells, whichever version of the structure Windows uses.
struct Beginning {
    mode: GUID,
    devices: ManuallyDrop<Option<IMMDeviceCollection>>,
    is_only_a_question: bool,
}

/// # Safety
/// `data` must have `size` readable bytes that hold one of the structures of that size.
unsafe fn read_beginning(size: usize, data: *const u8) -> Option<Beginning> {
    const V1: usize = size_of::<APOInitSystemEffects>();
    const V2: usize = size_of::<APOInitSystemEffects2>();
    const V3: usize = size_of::<APOInitSystemEffects3>();
    // SAFETY: promised by the caller. The copies hold their interfaces in `ManuallyDrop`, so no
    // reference is given back that belongs to the caller.
    unsafe {
        match size {
            V1 => {
                let from = data.cast::<APOInitSystemEffects>().read_unaligned();
                Some(Beginning {
                    mode: AUDIO_SIGNALPROCESSINGMODE_DEFAULT,
                    devices: from.pDeviceCollection,
                    is_only_a_question: false,
                })
            }
            V2 => {
                let from = data.cast::<APOInitSystemEffects2>().read_unaligned();
                Some(Beginning {
                    mode: from.AudioProcessingMode,
                    devices: from.pDeviceCollection,
                    is_only_a_question: from.InitializeForDiscoveryOnly.as_bool(),
                })
            }
            V3 => {
                let from = data.cast::<APOInitSystemEffects3>().read_unaligned();
                Some(Beginning {
                    mode: from.AudioProcessingMode,
                    devices: from.pDeviceCollection,
                    is_only_a_question: from.InitializeForDiscoveryOnly.as_bool(),
                })
            }
            _ => None,
        }
    }
}

/// The device comes last, after the hardware it is a part of (Microsoft's SwapAPO sample).
fn device_key(devices: &Option<IMMDeviceCollection>) -> Option<String> {
    let devices = devices.as_ref()?;
    // SAFETY: calls on a live interface. The id is ours to free once it is copied.
    unsafe {
        let last = devices.GetCount().ok()?.checked_sub(1)?;
        let id = devices.Item(last).ok()?.GetId().ok()?;
        let key = id.to_string().map(|id| link::device_key(&id));
        CoTaskMemFree(Some(id.0.cast()));
        key.ok()
    }
}

/// Settings of a device before a stream has them open.
fn sound_of(device_key: Option<&str>) -> Sound {
    device_key
        .and_then(|key| SettingsFile::open(key).ok())
        .and_then(|settings| settings.read())
        .unwrap_or_default()
}

unsafe extern "system" fn initialize(this: *mut c_void, size: u32, data: *const u8) -> HRESULT {
    if data.is_null() || (size as usize) < size_of::<APOInitBaseStruct>() {
        return E_INVALIDARG;
    }
    guarded(|| {
        // SAFETY: the engine passes `size` bytes, and each structure starts with the base.
        let (base, beginning) = unsafe {
            let base = data.cast::<APOInitBaseStruct>().read_unaligned();
            (base, read_beginning(size as usize, data))
        };
        let Some(beginning) = beginning.filter(|_| base.cbSize == size) else {
            return E_INVALIDARG;
        };
        if base.clsid != APO_CLASS {
            return APOERR_INVALID_APO_CLSID;
        }
        // SAFETY: called through this interface of a live object.
        let mut control = unsafe { owner::<OBJECT>(this) }.control();
        if control.is_initialized {
            return APOERR_ALREADY_INITIALIZED;
        }
        if !beginning.is_only_a_question {
            control.device_key = device_key(&beginning.devices);
        }
        let sound = sound_of(control.device_key.as_deref());
        control.delay = TEN_MS * (u32::from(sound.noise.is_some()) + u32::from(sound.plugins));
        control.mode = beginning.mode;
        control.is_initialized = true;
        S_OK
    })
}

/// Input and output have to be the same, so one answer serves both directions.
unsafe extern "system" fn is_format_supported(
    _: *mut c_void,
    opposite: *mut c_void,
    requested: *mut c_void,
    supported: *mut *mut c_void,
) -> HRESULT {
    if requested.is_null() || supported.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: COM passes live objects or null, and a place for the answer. What is put there
        // carries a reference of its own.
        unsafe {
            *supported = ptr::null_mut();
            let wanted = match format::read(requested) {
                Ok(format) => format,
                Err(code) => return code,
            };
            let other = match opposite.is_null() {
                true => wanted,
                false => match format::read(opposite) {
                    Ok(format) => format,
                    Err(code) => return code,
                },
            };
            if wanted == other {
                let same = IAudioMediaType::from_raw_borrowed(&requested).cloned();
                *supported = same.map_or(ptr::null_mut(), Interface::into_raw);
                S_OK
            } else {
                *supported = float_media_type(other).into_raw();
                S_FALSE
            }
        }
    })
}

unsafe extern "system" fn get_input_channel_count(this: *mut c_void, count: *mut u32) -> HRESULT {
    if count.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: called through this interface of a live object, with a place for the answer.
        unsafe {
            let control = owner::<OBJECT>(this).control();
            if !control.is_initialized {
                return APOERR_NOT_INITIALIZED;
            }
            *count = control.channels;
        }
        S_OK
    })
}

/// # Safety
/// `connection` must be null or valid.
unsafe fn format_of(connection: *const APO_CONNECTION_DESCRIPTOR) -> Result<StreamFormat, HRESULT> {
    // SAFETY: promised by the caller.
    let connection = unsafe { connection.as_ref() }.ok_or(E_POINTER)?;
    if connection.u32Signature != CONNECTION_DESCRIPTOR_SIGNATURE {
        return Err(E_INVALIDARG);
    }
    let media_type = (connection.pFormat.as_ref()).map_or(ptr::null_mut(), Interface::as_raw);
    // SAFETY: the connection keeps its format alive.
    unsafe { format::read(media_type) }
}

unsafe extern "system" fn lock_for_process(
    this: *mut c_void,
    input_count: u32,
    inputs: *const *const APO_CONNECTION_DESCRIPTOR,
    output_count: u32,
    outputs: *const *const APO_CONNECTION_DESCRIPTOR,
) -> HRESULT {
    if inputs.is_null() || outputs.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: called through this interface of a live object.
        let apo = unsafe { owner::<CONFIGURATION>(this) };
        let mut control = apo.control();
        if !control.is_initialized {
            return APOERR_NOT_INITIALIZED;
        }
        if control.is_locked {
            return APOERR_APO_LOCKED;
        }
        if input_count != 1 || output_count != 1 {
            return APOERR_NUM_CONNECTIONS_INVALID;
        }
        // SAFETY: the counts say that there is one connection each way.
        let (input, output) = unsafe { (*inputs, *outputs) };
        // SAFETY: the engine passes valid connections or null.
        let format = match unsafe { (format_of(input), format_of(output)) } {
            (Ok(input), Ok(output)) if input == output => input,
            (Ok(_), Ok(_)) => return APOERR_FORMAT_NOT_SUPPORTED,
            (Err(code), _) | (_, Err(code)) => return code,
        };
        // SAFETY: neither is null, or there would be no format.
        let (max_in, max_out) = unsafe { ((*input).u32MaxFrameCount, (*output).u32MaxFrameCount) };
        if max_in > max_out {
            return APOERR_INVALID_OUTPUT_MAXFRAMECOUNT;
        }

        let shape = LiveShape {
            sample_rate: format.frames_per_second as u32,
            channels: format.channels,
        };
        let key = control.device_key.as_deref().unwrap_or_default();
        let stream = Stream::new(key, shape, max_in as usize, Scope::System);
        control.delay = stream.delay();
        control.channels = format.channels;
        // SAFETY: unlocked, so the audio thread stays away until this call returns.
        unsafe { *apo.stream.get() = Some(stream) };
        apo.has_failed.store(false, Ordering::Relaxed);
        control.is_locked = true;
        S_OK
    })
}

unsafe extern "system" fn unlock_for_process(this: *mut c_void) -> HRESULT {
    guarded(|| {
        // SAFETY: called through this interface of a live object.
        let apo = unsafe { owner::<CONFIGURATION>(this) };
        let mut control = apo.control();
        if !control.is_locked {
            return APOERR_ALREADY_UNLOCKED;
        }
        control.is_locked = false;
        // SAFETY: the engine has stopped the audio thread before it unlocks.
        unsafe { *apo.stream.get() = None };
        S_OK
    })
}

unsafe extern "system" fn process(
    this: *mut c_void,
    _: u32,
    inputs: *const *const APO_CONNECTION_PROPERTY,
    _: u32,
    outputs: *mut *mut APO_CONNECTION_PROPERTY,
) {
    // SAFETY: the engine only calls this while locked, from one thread at a time, with the one
    // valid connection each way that was agreed on. Input and output may be the same, so nothing
    // here keeps a reference to either.
    unsafe {
        let apo = owner::<REALTIME>(this);
        let input = (*inputs).read();
        let output = *outputs;
        (*output).u32ValidFrameCount = input.u32ValidFrameCount;
        (*output).u32BufferFlags = input.u32BufferFlags;
        let Some(stream) = &mut *apo.stream.get() else {
            return;
        };
        if input.u32BufferFlags == BUFFER_INVALID {
            return;
        }

        let samples = input.u32ValidFrameCount as usize * stream.channels();
        let from = input.pBuffer as *const f32;
        let to = (*output).pBuffer as *mut f32;
        let was_silent = input.u32BufferFlags == BUFFER_SILENT;
        if was_silent {
            to.write_bytes(0, samples);
        } else if !ptr::eq(from, to) {
            to.copy_from(from, samples);
        }
        if apo.has_failed.load(Ordering::Relaxed) {
            return;
        }
        let sound = slice::from_raw_parts_mut(to, samples);
        match catch_unwind(AssertUnwindSafe(|| stream.process(sound))) {
            Ok(is_audible) if is_audible || !was_silent => {
                (*output).u32BufferFlags = BUFFER_VALID;
            }
            Ok(_) => {}
            Err(_) => apo.has_failed.store(true, Ordering::Relaxed),
        }
    }
}

unsafe extern "system" fn same_frame_count(_: *mut c_void, frames: u32) -> u32 {
    frames
}

/// Apps ask for this, for example to leave out their own noise suppression.
unsafe extern "system" fn get_effects_list(
    this: *mut c_void,
    effects: *mut *mut GUID,
    count: *mut u32,
    _changed: HANDLE,
) -> HRESULT {
    if effects.is_null() || count.is_null() {
        return E_POINTER;
    }
    guarded(|| {
        // SAFETY: called through this interface of a live object, with places for the answers.
        // The list is large enough, and the caller's to free.
        unsafe {
            *effects = ptr::null_mut();
            *count = 0;
            let control = owner::<EFFECTS>(this).control();
            if control.mode == AUDIO_SIGNALPROCESSINGMODE_RAW {
                return S_OK;
            }
            let sound = sound_of(control.device_key.as_deref());
            let mut active = vec![AUDIO_EFFECT_TYPE_EQUALIZER];
            if sound.noise.is_some() {
                active.push(AUDIO_EFFECT_TYPE_NOISE_SUPPRESSION);
            }
            let list = CoTaskMemAlloc(size_of_val(&active[..])).cast::<GUID>();
            if list.is_null() {
                return E_OUTOFMEMORY;
            }
            list.copy_from_nonoverlapping(active.as_ptr(), active.len());
            *effects = list;
            *count = active.len() as u32;
        }
        S_OK
    })
}
