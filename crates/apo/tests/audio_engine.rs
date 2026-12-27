//! Does to the DLL what audiodg.exe does to it, without the registry and without audiodg.exe.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dsp::Sound;
use link::{APO_CLASS, SettingsFile, device_key};
use purrametric_apo::{DllCanUnloadNow, DllGetClassObject, StreamFormat, float_media_type};
use windows::Win32::Foundation::{
    CLASS_E_NOAGGREGATION, E_INVALIDARG, E_NOTIMPL, HANDLE, S_FALSE, S_OK,
};
use windows::Win32::Media::Audio::Apo::*;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, IMMDevice, IMMDevice_Impl, IMMDeviceCollection, IMMDeviceCollection_Impl,
};
use windows::Win32::Media::KernelStreaming::{
    AUDIO_EFFECT_TYPE_EQUALIZER, AUDIO_EFFECT_TYPE_NOISE_SUPPRESSION,
    AUDIO_SIGNALPROCESSINGMODE_DEFAULT,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX, CoTaskMemAlloc, CoTaskMemFree, IClassFactory, STGM};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{
    GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PWSTR, Result, implement,
};

struct CountingAllocator;
thread_local!(static ALLOCATIONS: Cell<u64> = const { Cell::new(0) });

// SAFETY: passes everything on to the system's allocator.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: promised by our caller.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: promised by our caller.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const STEREO: StreamFormat = StreamFormat {
    channels: 2,
    channel_mask: 3,
    frames_per_second: 48_000.0,
};
const FRAMES: usize = 480;

/// What the DLL counts is shared by all tests, and so is the folder with the settings.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = std::env::temp_dir().join(format!("purrametric-apo-{}", std::process::id()));
    // SAFETY: Windows guards the environment itself.
    unsafe { std::env::set_var("ProgramData", folder) };
    turn
}

fn factory() -> IClassFactory {
    let mut factory = ptr::null_mut();
    // SAFETY: valid pointers, and the result carries a reference.
    unsafe {
        DllGetClassObject(&APO_CLASS, &IClassFactory::IID, &mut factory).unwrap();
        IClassFactory::from_raw(factory)
    }
}

/// Audiodg's own object around ours: it asks for each interface once, passes calls on to it, and
/// counts all references itself.
#[repr(C)]
struct Wrapper {
    calls: &'static IUnknown_Vtbl,
    references: AtomicU32,
    inner: *mut c_void,
}

static WRAPPER_CALLS: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: wrapper_query,
    AddRef: wrapper_add_ref,
    Release: wrapper_release,
};

unsafe extern "system" fn wrapper_query(
    this: *mut c_void,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: only called on a live wrapper whose inner object is set.
    unsafe {
        if *interface == IUnknown::IID {
            wrapper_add_ref(this);
            *object = this;
            return S_OK;
        }
        let inner = (*this.cast::<Wrapper>()).inner;
        ((**inner.cast::<*const IUnknown_Vtbl>()).QueryInterface)(inner, interface, object)
    }
}
unsafe extern "system" fn wrapper_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: only called on a live wrapper.
    unsafe { &(*this.cast::<Wrapper>()).references }.fetch_add(1, Ordering::SeqCst) + 1
}
unsafe extern "system" fn wrapper_release(this: *mut c_void) -> u32 {
    // SAFETY: only called on a live wrapper.
    unsafe { &(*this.cast::<Wrapper>()).references }.fetch_sub(1, Ordering::SeqCst) - 1
}

#[implement(IMMDevice)]
struct FakeDevice(&'static str);

#[allow(non_snake_case)]
impl IMMDevice_Impl for FakeDevice_Impl {
    fn Activate(
        &self,
        _: *const GUID,
        _: CLSCTX,
        _: *const PROPVARIANT,
        _: *mut *mut c_void,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OpenPropertyStore(&self, _: STGM) -> Result<IPropertyStore> {
        Err(E_NOTIMPL.into())
    }
    fn GetId(&self) -> Result<PWSTR> {
        let id = HSTRING::from(self.0);
        // SAFETY: room for the text and its zero, which the buffer has as well.
        unsafe {
            let copy = CoTaskMemAlloc((id.len() + 1) * 2).cast::<u16>();
            copy.copy_from(id.as_ptr(), id.len() + 1);
            Ok(PWSTR(copy))
        }
    }
    fn GetState(&self) -> Result<DEVICE_STATE> {
        Err(E_NOTIMPL.into())
    }
}

/// The hardware comes first and the device last, as in audiodg.
#[implement(IMMDeviceCollection)]
struct FakeDevices(&'static str);

#[allow(non_snake_case)]
impl IMMDeviceCollection_Impl for FakeDevices_Impl {
    fn GetCount(&self) -> Result<u32> {
        Ok(2)
    }
    fn Item(&self, index: u32) -> Result<IMMDevice> {
        match index {
            0 => Ok(FakeDevice("{2}.\\\\?\\some#hardware").into()),
            1 => Ok(FakeDevice(self.0).into()),
            _ => Err(E_INVALIDARG.into()),
        }
    }
}

fn initialize(apo: &IAudioProcessingObject, device: &'static str) -> Result<()> {
    let mut setup = APOInitSystemEffects2 {
        APOInit: APOInitBaseStruct {
            cbSize: size_of::<APOInitSystemEffects2>() as u32,
            clsid: APO_CLASS,
        },
        pDeviceCollection: ManuallyDrop::new(Some(FakeDevices(device).into())),
        AudioProcessingMode: AUDIO_SIGNALPROCESSINGMODE_DEFAULT,
        ..Default::default()
    };
    // SAFETY: the bytes of a live structure, whose one interface is given back afterwards.
    unsafe {
        let bytes = std::slice::from_raw_parts(
            (&raw const setup).cast::<u8>(),
            size_of::<APOInitSystemEffects2>(),
        );
        let result = apo.Initialize(bytes);
        ManuallyDrop::drop(&mut setup.pDeviceCollection);
        result
    }
}

fn connection(format: &IAudioMediaType, frames: usize) -> APO_CONNECTION_DESCRIPTOR {
    APO_CONNECTION_DESCRIPTOR {
        Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
        pBuffer: 0,
        u32MaxFrameCount: frames as u32,
        pFormat: ManuallyDrop::new(Some(format.clone())),
        u32Signature: u32::from_be_bytes(*b"ACDS"),
    }
}

struct Stream {
    configuration: IAudioProcessingObjectConfiguration,
    realtime: IAudioProcessingObjectRT,
}

impl Stream {
    fn start(apo: &IAudioProcessingObject, format: StreamFormat) -> Stream {
        let configuration: IAudioProcessingObjectConfiguration = apo.cast().unwrap();
        let format = float_media_type(format);
        let mut ends = [connection(&format, FRAMES), connection(&format, FRAMES)];
        // SAFETY: both connections live until after the call, and their formats are given back.
        unsafe {
            let (input, output) = (&raw const ends[0], &raw const ends[1]);
            (configuration.LockForProcess(&[input], &[output])).unwrap();
            for end in &mut ends {
                ManuallyDrop::drop(&mut end.pFormat);
            }
        }
        Stream {
            configuration,
            realtime: apo.cast().unwrap(),
        }
    }

    /// Runs a block through and returns what the output is marked as.
    fn run(&self, from: *mut f32, flags: APO_BUFFER_FLAGS, to: *mut f32) -> APO_BUFFER_FLAGS {
        let property = |buffer: *mut f32, flags| APO_CONNECTION_PROPERTY {
            pBuffer: buffer as usize,
            u32ValidFrameCount: FRAMES as u32,
            u32BufferFlags: flags,
            u32Signature: u32::from_be_bytes(*b"ACPS"),
        };
        let (input, mut output) = (property(from, flags), property(to, BUFFER_INVALID));
        let (inputs, mut outputs) = ([&raw const input], [&raw mut output]);
        let before = ALLOCATIONS.with(Cell::get);
        // SAFETY: one connection each way with buffers of the promised size.
        unsafe {
            (self.realtime.vtable().APOProcess)(
                self.realtime.as_raw(),
                1,
                inputs.as_ptr(),
                1,
                outputs.as_mut_ptr(),
            );
        }
        let allocated = ALLOCATIONS.with(Cell::get) - before;
        assert_eq!(allocated, 0, "the audio thread must not allocate");
        assert_eq!(output.u32ValidFrameCount, FRAMES as u32);
        output.u32BufferFlags
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: nothing is processing.
        unsafe { self.configuration.UnlockForProcess() }.unwrap();
    }
}

#[test]
fn lives_inside_the_engines_object() {
    let _turn = alone();
    let mut wrapper = Wrapper {
        calls: &WRAPPER_CALLS,
        references: AtomicU32::new(1),
        inner: ptr::null_mut(),
    };
    let outer = (&raw mut wrapper).cast::<c_void>();
    // SAFETY: the wrapper lives until the end of the test, and every raw call gets valid pointers.
    unsafe {
        let references = || (*outer.cast::<Wrapper>()).references.load(Ordering::SeqCst);
        let factory = factory();
        let create = |interface: &GUID, object: *mut *mut c_void| {
            (factory.vtable().CreateInstance)(factory.as_raw(), outer, interface, object)
        };
        let mut refused = ptr::null_mut();
        let result = create(&IAudioProcessingObject::IID, &mut refused);
        assert_eq!(result, CLASS_E_NOAGGREGATION);

        let mut inner = ptr::null_mut();
        create(&IUnknown::IID, &mut inner).unwrap();
        assert_eq!(references(), 1);
        (*outer.cast::<Wrapper>()).inner = inner;

        let engine = ManuallyDrop::new(IUnknown::from_raw(outer));
        let apo: IAudioProcessingObject = engine.cast().unwrap();
        let effects: IAudioSystemEffects2 = apo.cast().unwrap();
        assert!(apo.cast::<IAudioSystemEffects3>().is_err());
        assert_eq!(references(), 3);
        let identity = effects.cast::<IUnknown>().unwrap();
        assert_eq!(identity.as_raw(), outer);
        drop((apo, effects, identity));
        assert_eq!(references(), 1);

        assert_eq!(DllCanUnloadNow(), S_FALSE);
        drop(IUnknown::from_raw(inner));
    }
    assert_eq!(DllCanUnloadNow(), S_OK);
}

#[test]
fn a_stream_follows_the_settings_of_its_device() {
    let _turn = alone();
    const DEVICE: &str = "{0.0.0.00000000}.{11111111-2222-3333-4444-555555555555}";
    let settings = SettingsFile::open_or_create(&device_key(DEVICE)).unwrap();
    settings.write(&Sound::new(None, false, -6.0206, false, &[]));

    // SAFETY: plain creation.
    let apo: IAudioProcessingObject = unsafe { factory().CreateInstance(None) }.unwrap();
    initialize(&apo, DEVICE).unwrap();
    let again = initialize(&apo, DEVICE).unwrap_err().code();
    assert_eq!(again, APOERR_ALREADY_INITIALIZED);
    let stream = Stream::start(&apo, STEREO);

    let mut heard = vec![0.5f32; FRAMES * 2];
    let mut played = vec![9.0f32; FRAMES * 2];
    let is = |sound: &[f32], value: f32| sound.iter().all(|s| (s - value).abs() < 1e-3);

    let flags = stream.run(heard.as_mut_ptr(), BUFFER_VALID, played.as_mut_ptr());
    assert_eq!(flags, BUFFER_VALID);
    assert!(is(&played, 0.25) && is(&heard, 0.5));

    settings.write(&Sound::default());
    for _ in 0..5 {
        heard.fill(0.5);
        stream.run(heard.as_mut_ptr(), BUFFER_VALID, heard.as_mut_ptr());
    }
    assert!(is(&heard, 0.5), "in place, after the change");

    heard.fill(f32::NAN);
    let flags = stream.run(heard.as_mut_ptr(), BUFFER_SILENT, played.as_mut_ptr());
    assert_eq!(flags, BUFFER_SILENT);
    assert!(is(&played, 0.0), "a silent buffer may hold anything");

    settings.write(&Sound::new(Some(1.0), true, 0.0, false, &[]));
    for _ in 0..300 {
        heard.fill(0.5);
        stream.run(heard.as_mut_ptr(), BUFFER_VALID, heard.as_mut_ptr());
    }
    for _ in 0..300 {
        stream.run(heard.as_mut_ptr(), BUFFER_SILENT, heard.as_mut_ptr());
    }
    let flags = stream.run(heard.as_mut_ptr(), BUFFER_SILENT, heard.as_mut_ptr());
    assert_eq!(flags, BUFFER_SILENT, "the noise suppression has run dry");

    let effects: IAudioSystemEffects2 = apo.cast().unwrap();
    let (mut list, mut count) = (ptr::null_mut(), 0);
    // SAFETY: the list is ours to free.
    unsafe {
        (effects.GetEffectsList(&mut list, &mut count, HANDLE::default())).unwrap();
        let active = std::slice::from_raw_parts(list, count as usize);
        let expected = [
            AUDIO_EFFECT_TYPE_EQUALIZER,
            AUDIO_EFFECT_TYPE_NOISE_SUPPRESSION,
        ];
        assert_eq!(active, expected);
        CoTaskMemFree(Some(list.cast()));
    }
}

#[test]
fn suggests_the_format_of_the_other_side() {
    let _turn = alone();
    // SAFETY: plain creation.
    let apo: IAudioProcessingObject = unsafe { factory().CreateInstance(None) }.unwrap();
    let stereo = float_media_type(STEREO);
    let mono = float_media_type(StreamFormat {
        channels: 1,
        channel_mask: 4,
        ..STEREO
    });
    let ask = |opposite: *mut c_void, requested: &IAudioMediaType| {
        let mut answer = ptr::null_mut();
        // SAFETY: live objects, and the answer carries a reference.
        unsafe {
            let result = (apo.vtable().IsInputFormatSupported)(
                apo.as_raw(),
                opposite,
                requested.as_raw(),
                &mut answer,
            );
            (result, IAudioMediaType::from_raw(answer))
        }
    };
    let (result, answer) = ask(ptr::null_mut(), &mono);
    assert_eq!((result, answer.as_raw()), (S_OK, mono.as_raw()));
    let (result, answer) = ask(stereo.as_raw(), &stereo);
    assert_eq!((result, answer.as_raw()), (S_OK, stereo.as_raw()));
    let (result, answer) = ask(stereo.as_raw(), &mono);
    assert_eq!(result, S_FALSE);
    // SAFETY: the format lives as long as the object.
    let format = unsafe { *answer.GetAudioFormat() };
    assert_eq!({ format.nChannels }, 2);
}
