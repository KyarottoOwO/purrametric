use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_BUFFER_SMALL,
    CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_DriverProvider, DEVPKEY_Device_EnumeratorName, DEVPKEY_Device_HardwareIds,
    DEVPKEY_Device_Parent, DEVPROPTYPE,
};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::HSTRING;

/// The driver's device behind one or more devices of Windows' sound settings.
#[derive(Clone, Debug, Default)]
pub(crate) struct Adapter {
    pub bus: String,
    pub hardware_ids: Vec<String>,
    pub provider: String,
}

impl Adapter {
    pub fn open(instance_id: &str) -> Option<Adapter> {
        let node = locate(instance_id)?;
        Some(Adapter {
            bus: text(node, &DEVPKEY_Device_EnumeratorName).unwrap_or_default(),
            hardware_ids: texts(node, &DEVPKEY_Device_HardwareIds),
            provider: text(node, &DEVPKEY_Device_DriverProvider).unwrap_or_default(),
        })
    }

    /// Whether there is no hardware behind it. A headset looks like a cable without this.
    pub fn is_software(&self) -> bool {
        ["ROOT", "SW", "SWD"]
            .iter()
            .any(|bus| self.bus.eq_ignore_ascii_case(bus))
    }
}

/// The adapter of an active playback or recording device, by its id in the device tree.
pub(crate) fn adapter_of(device_id: &str) -> Option<String> {
    let node = locate(&format!(r"SWD\MMDEVAPI\{device_id}"))?;
    text(node, &DEVPKEY_Device_Parent)
}

fn locate(instance_id: &str) -> Option<u32> {
    let mut node = 0;
    let instance_id = HSTRING::from(instance_id);
    // SAFETY: plain call with valid pointers.
    let result = unsafe { CM_Locate_DevNodeW(&mut node, &instance_id, CM_LOCATE_DEVNODE_NORMAL) };
    (result == CR_SUCCESS).then_some(node)
}

fn text(node: u32, key: &DEVPROPKEY) -> Option<String> {
    texts(node, key).into_iter().next()
}

fn texts(node: u32, key: &DEVPROPKEY) -> Vec<String> {
    let mut kind = DEVPROPTYPE::default();
    let mut bytes = 0;
    // SAFETY: without a buffer the call only tells how long the value is.
    let result = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, None, &mut bytes, 0) };
    if result != CR_BUFFER_SMALL {
        return Vec::new();
    }
    let mut units = vec![0u16; (bytes as usize).div_ceil(2)];
    let buffer = Some(units.as_mut_ptr().cast());
    // SAFETY: the buffer has room for at least `bytes` bytes.
    let result = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, buffer, &mut bytes, 0) };
    if result != CR_SUCCESS {
        return Vec::new();
    }
    units
        .split(|&unit| unit == 0)
        .filter(|text| !text.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}
