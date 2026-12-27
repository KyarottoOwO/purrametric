//! Makes Windows read a device's effects again, which it only does when the device starts.

use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{
    BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, PCWSTR, Result, interface,
};

use crate::endpoint::{DeviceId, active_since};

const PATIENCE: Duration = Duration::from_secs(3);

/// Turns the device off and on again, like the sound control panel can. That interrupts whatever
/// plays to or records from it for a moment. False when it didn't help, and only a restart of the
/// PC will.
pub fn restart(id: &DeviceId) -> Result<bool> {
    let before = active_since(id);
    // SAFETY: a COM call; the caller keeps COM running on this thread.
    let policy: IPolicyConfig = unsafe { CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)? };
    let name = HSTRING::from(id.full());
    let turn = |is_on: bool| {
        // SAFETY: the name is valid for the call.
        unsafe { policy.set_endpoint_visibility(PCWSTR(name.as_ptr()), is_on.into()) }.ok()
    };
    turn(false)?;
    turn(true).or_else(|_| turn(true))?;

    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if active_since(id) != before {
            return Ok(true);
        }
        sleep(Duration::from_millis(20));
    }
    Ok(false)
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// What the sound control panel uses. Microsoft doesn't document it, but it is the same in every
/// Windows since 7. Only the last method is called, so the others just hold their places.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn get_mix_format(&self) -> HRESULT;
    fn get_device_format(&self) -> HRESULT;
    fn reset_device_format(&self) -> HRESULT;
    fn set_device_format(&self) -> HRESULT;
    fn get_processing_period(&self) -> HRESULT;
    fn set_processing_period(&self) -> HRESULT;
    fn get_share_mode(&self) -> HRESULT;
    fn set_share_mode(&self) -> HRESULT;
    fn get_property_value(&self) -> HRESULT;
    fn set_property_value(&self) -> HRESULT;
    fn set_default_endpoint(&self) -> HRESULT;
    fn set_endpoint_visibility(&self, id: PCWSTR, is_visible: BOOL) -> HRESULT;
}
