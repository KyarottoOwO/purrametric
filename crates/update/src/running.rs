use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Threading::{
    CREATE_EVENT_MANUAL_RESET, CreateEventExW, CreateMutexExW, INFINITE,
    SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::core::{PCWSTR, w};

/// installer/purrametric.iss has the same names.
const RUNNING: PCWSTR = w!(r"Global\Purrametric.Running");
const QUIT: PCWSTR = w!(r"Global\Purrametric.Quit");

/// Setup may run as another person, an administrator, who the usual rights would keep out. Other
/// people at this PC may only wait, so they can't end the app.
const ACCESS: PCWSTR = w!("D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x00100000;;;IU)");

/// Tells Setup that the app is running, for as long as it exists, and lets Setup end the app.
pub struct RunningMarker {
    _running: OwnedHandle,
    quit: OwnedHandle,
}

impl RunningMarker {
    pub fn new() -> io::Result<RunningMarker> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text is null-terminated, and the descriptor is freed below.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                ACCESS,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let access = SYNCHRONIZATION_SYNCHRONIZE.0;
        // SAFETY: the names and the descriptor are valid during the calls.
        let handles = unsafe {
            let running = CreateMutexExW(Some(&security), RUNNING, 0, access);
            let quit = CreateEventExW(Some(&security), QUIT, CREATE_EVENT_MANUAL_RESET, access);
            LocalFree(Some(HLOCAL(descriptor.0)));
            (running.map(own), quit.map(own))
        };
        Ok(RunningMarker {
            _running: handles.0?,
            quit: handles.1?,
        })
    }

    /// Blocks until Setup wants to replace the app.
    pub fn wait_for_setup(&self) {
        // SAFETY: the handle is open for as long as `self` exists.
        unsafe { WaitForSingleObject(HANDLE(self.quit.as_raw_handle()), INFINITE) };
    }
}

fn own(handle: HANDLE) -> OwnedHandle {
    // SAFETY: only called with fresh handles nobody else has.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}
