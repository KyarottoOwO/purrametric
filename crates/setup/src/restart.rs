//! Makes Windows read a device's effects again, which it only does when the device starts.

use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DI_NEEDREBOOT, DI_NEEDRESTART, DICS_FLAG_GLOBAL, DICS_PROPCHANGE, DIF_PROPERTYCHANGE, HDEVINFO,
    SP_CLASSINSTALL_HEADER, SP_DEVINFO_DATA, SP_DEVINSTALL_PARAMS_W, SP_PROPCHANGE_PARAMS,
    SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList, SetupDiDestroyDeviceInfoList,
    SetupDiGetDeviceInstallParamsW, SetupDiOpenDeviceInfoW, SetupDiSetClassInstallParamsW,
};
use windows::core::{HSTRING, Result};

use crate::endpoint::{DeviceId, active_since};

const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restarted {
    Yes,
    /// Windows can only do it together with the whole PC.
    WithThePc,
}

/// Interrupts everything that plays to or records from the device for a moment.
pub fn restart(id: &DeviceId) -> Result<Restarted> {
    let before = active_since(id);
    if change_properties(&format!(r"SWD\MMDEVAPI\{}", id.full()))? == Restarted::WithThePc {
        return Ok(Restarted::WithThePc);
    }
    let deadline = Instant::now() + PATIENCE;
    while active_since(id) == before && Instant::now() < deadline {
        sleep(Duration::from_millis(50));
    }
    Ok(Restarted::Yes)
}

struct DeviceSet(HDEVINFO);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        // SAFETY: the set is valid and destroyed once.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

/// What the device manager does after a driver's settings were changed: stop and start.
fn change_properties(instance: &str) -> Result<Restarted> {
    let header = SP_CLASSINSTALL_HEADER {
        cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32,
        InstallFunction: DIF_PROPERTYCHANGE,
    };
    let change = SP_PROPCHANGE_PARAMS {
        ClassInstallHeader: header,
        StateChange: DICS_PROPCHANGE,
        Scope: DICS_FLAG_GLOBAL,
        HwProfile: 0,
    };
    let mut device = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    let mut result = SP_DEVINSTALL_PARAMS_W {
        cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
        ..Default::default()
    };
    // SAFETY: all structures say their size and live through the calls. The parameters start with
    // their header, as `DIF_PROPERTYCHANGE` expects.
    unsafe {
        let set = DeviceSet(SetupDiCreateDeviceInfoList(None, None)?);
        SetupDiOpenDeviceInfoW(set.0, &HSTRING::from(instance), None, 0, Some(&mut device))?;
        SetupDiSetClassInstallParamsW(
            set.0,
            Some(&device),
            Some((&raw const change).cast()),
            size_of::<SP_PROPCHANGE_PARAMS>() as u32,
        )?;
        SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set.0, Some(&device))?;
        SetupDiGetDeviceInstallParamsW(set.0, Some(&device), &mut result)?;
    }
    Ok(if result.Flags.contains(DI_NEEDREBOOT | DI_NEEDRESTART) {
        Restarted::WithThePc
    } else {
        Restarted::Yes
    })
}
