use chain::Flow;
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_ContainerId, PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
    PKEY_DeviceInterface_FriendlyName,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, DigitalAudioDisplayDevice, EndpointFormFactor, Headphones, Headset,
    IMMDevice, IMMDeviceEnumerator, IMMEndpoint, LineLevel, MMDeviceEnumerator, Microphone,
    PKEY_AudioEndpoint_FormFactor, SPDIF, eCapture, eCommunications, eConsole, eMultimedia,
    eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToStringAlloc};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{HSTRING, PWSTR, Result};

/// What a device looks like to people, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Microphone,
    Line,
    Speakers,
    Headphones,
    Screen,
}

/// Something Windows can play to or record from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Windows' id, which stays the same while the device keeps its port.
    pub id: String,
    /// As in Windows' sound settings, such as "Microphone (USB Audio Device)".
    pub name: String,
    /// The hardware alone, such as "USB Audio Device".
    pub hardware: String,
    pub flow: Flow,
    pub kind: Kind,
    pub is_default: bool,
    /// Shared by everything that is one piece of hardware, or one driver for virtual devices.
    pub container: String,
}

pub(crate) fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: plain COM call; the caller keeps COM running on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub(crate) fn find(id: &str) -> Result<IMMDevice> {
    // SAFETY: the id is a valid null-terminated string for the call.
    unsafe { enumerator()?.GetDevice(&HSTRING::from(id)) }
}

/// The devices that are plugged in and turned on, recording ones first, each kind by name.
pub fn list() -> Result<Vec<Device>> {
    let enumerator = enumerator()?;
    let mut devices = Vec::new();
    for flow in [Flow::Recording, Flow::Playback] {
        let data_flow = match flow {
            Flow::Recording => eCapture,
            Flow::Playback => eRender,
        };
        // SAFETY: COM calls on interfaces that live through the loop.
        unsafe {
            let default = (enumerator.GetDefaultAudioEndpoint(data_flow, eConsole))
                .and_then(|device| id_of(&device))
                .unwrap_or_default();
            let found = enumerator.EnumAudioEndpoints(data_flow, DEVICE_STATE_ACTIVE)?;
            let start = devices.len();
            for index in 0..found.GetCount()? {
                // One broken driver shouldn't hide every other device.
                if let Ok(device) = found.Item(index).and_then(|d| describe(&d, flow, &default)) {
                    devices.push(device);
                }
            }
            devices[start..].sort_by_key(|device: &Device| device.name.to_lowercase());
        }
    }
    Ok(devices)
}

/// Whether a device is plugged in and turned on.
pub fn is_active(device_id: &str) -> bool {
    // SAFETY: COM calls on an interface that lives through them.
    let state = find(device_id).and_then(|device| unsafe { device.GetState() });
    state.is_ok_and(|state| state == DEVICE_STATE_ACTIVE)
}

/// The device apps use unless told otherwise. For recording that is the one for calls, since
/// that is what most apps that record take.
pub fn default_device(flow: Flow) -> Option<String> {
    let (data_flow, role) = match flow {
        Flow::Recording => (eCapture, eCommunications),
        Flow::Playback => (eRender, eConsole),
    };
    // SAFETY: COM calls on an interface that lives through them.
    unsafe {
        let device = enumerator()
            .ok()?
            .GetDefaultAudioEndpoint(data_flow, role)
            .ok()?;
        id_of(&device).ok()
    }
}

/// Whether some of the PC's sound goes to this device by itself. There is a default for calls next
/// to the one for everything else.
pub fn is_default_output(device_id: &str) -> bool {
    [eConsole, eMultimedia, eCommunications].iter().any(|role| {
        // SAFETY: COM calls on interfaces that live through them.
        let default = unsafe {
            enumerator()
                .and_then(|enumerator| enumerator.GetDefaultAudioEndpoint(eRender, *role))
                .and_then(|device| id_of(&device))
        };
        default.is_ok_and(|id| id == device_id)
    })
}

/// # Safety
/// COM must be running on this thread.
pub(crate) unsafe fn id_of(device: &IMMDevice) -> Result<String> {
    // SAFETY: GetId allocates the text, which is freed after it was copied.
    unsafe { Ok(take_text(device.GetId()?)) }
}

/// # Safety
/// `text` must be null or come from the COM allocator, and isn't used afterwards.
pub(crate) unsafe fn take_text(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise; the text ends with a null.
    unsafe {
        let copy = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

/// # Safety
/// COM must be running on this thread.
unsafe fn describe(device: &IMMDevice, flow: Flow, default_id: &str) -> Result<Device> {
    // SAFETY: COM calls on interfaces that live through them.
    unsafe {
        let id = id_of(device)?;
        let store = device.OpenPropertyStore(STGM_READ)?;
        let hardware = text(&store, &PKEY_DeviceInterface_FriendlyName);
        let form = number(&store, &PKEY_AudioEndpoint_FormFactor);
        Ok(Device {
            is_default: id == default_id,
            name: friendly_name(&store),
            hardware,
            flow,
            kind: kind(flow, form),
            container: text(&store, &PKEY_Device_ContainerId),
            id,
        })
    }
}

/// The name people know a device by, such as "Microphone (USB Audio Device)".
///
/// # Safety
/// COM must be running on this thread.
pub(crate) unsafe fn friendly_name(store: &IPropertyStore) -> String {
    // SAFETY: the caller's promise.
    unsafe {
        let name = text(store, &PKEY_Device_FriendlyName);
        if name.is_empty() {
            text(store, &PKEY_Device_DeviceDesc)
        } else {
            name
        }
    }
}

#[allow(
    non_upper_case_globals,
    reason = "the Windows constants are named that way"
)]
fn kind(flow: Flow, form: Option<u32>) -> Kind {
    let form = form.map(|value| EndpointFormFactor(value as i32));
    match (flow, form) {
        (Flow::Recording, Some(LineLevel | SPDIF)) => Kind::Line,
        (Flow::Recording, _) => Kind::Microphone,
        (Flow::Playback, Some(Headphones | Headset | Microphone)) => Kind::Headphones,
        (Flow::Playback, Some(DigitalAudioDisplayDevice)) => Kind::Screen,
        (Flow::Playback, _) => Kind::Speakers,
    }
}

/// # Safety
/// COM must be running on this thread.
pub(crate) unsafe fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    // SAFETY: the value lives through the conversion, which allocates its own text.
    unsafe {
        let Ok(value) = store.GetValue(key) else {
            return String::new();
        };
        PropVariantToStringAlloc(&value).map_or_else(|_| String::new(), |text| take_text(text))
    }
}

unsafe fn number(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    // SAFETY: a COM call on a live interface.
    let value: PROPVARIANT = unsafe { store.GetValue(key).ok()? };
    u32::try_from(&value).ok()
}

/// Whether a device is plugged in and turned on.
pub fn is_active(id: &str) -> bool {
    // SAFETY: a COM call on an interface that lives through it.
    find(id).and_then(|device| unsafe { device.GetState() }) == Ok(DEVICE_STATE_ACTIVE)
}

/// Whether a device plays or records.
pub fn flow_of(id: &str) -> Result<Flow> {
    use windows::core::Interface;
    // SAFETY: COM calls on interfaces that live through them.
    let flow = unsafe { find(id)?.cast::<IMMEndpoint>()?.GetDataFlow()? };
    Ok(if flow == eCapture {
        Flow::Recording
    } else {
        Flow::Playback
    })
}
