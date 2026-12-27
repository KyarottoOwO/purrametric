//! What this process asks of Windows before anything else.

use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::HSTRING;

use crate::blame;

/// How long the last host of a device may take to save what its plugins remember.
const HANDOVER_MS: u32 = 5000;

/// Makes this a process plugins can live in: no error boxes, windows with sharp text, and drag
/// and drop. For the thread that will have the plugins.
pub fn welcome_plugins() -> windows::core::Result<()> {
    // SAFETY: settings of our own process and thread. The DPI setting can't fail this early.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        blame::catch_crashes();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)
    }
}

/// Windows slows down processes without a visible window, which sound can't have.
pub fn keep_full_speed() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the structure is the one for this class. Older versions of Windows refuse it, and
    // don't slow anything down either.
    let _ = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast::<c_void>(),
            size_of_val(&state) as u32,
        )
    };
}

/// The right to be the host of a device, given up when this process ends, however it ends.
pub struct Turn(#[expect(dead_code, reason = "only has to stay open")] OwnedHandle);

impl Turn {
    /// Waits for a host that is about to end, so we don't read what it is still writing.
    pub fn take(device: &str) -> io::Result<Turn> {
        let mut settings = DefaultHasher::new();
        chain::store::user_folder().hash(&mut settings);
        let key = link::device_key(device);
        let name = format!("Local\\Purrametric-host-{key}-{:x}", settings.finish());
        // SAFETY: a valid name; the handle is fresh and owned from here on.
        unsafe {
            let mutex = CreateMutexW(None, false, &HSTRING::from(name))?;
            let owned = OwnedHandle::from_raw_handle(mutex.0);
            WaitForSingleObject(mutex, HANDOVER_MS);
            Ok(Turn(owned))
        }
    }
}
