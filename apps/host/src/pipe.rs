//! The pipes to the window. Plugins like to print, so they get no output of their own.

use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Write};
use std::mem::ManuallyDrop;
use std::os::windows::io::FromRawHandle;
use std::ptr;
use std::sync::atomic::AtomicPtr;
use std::sync::atomic::Ordering::Relaxed;

use serde::Serialize;
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
use windows::Win32::System::Console::{
    GetStdHandle, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};

/// Never closed: a plugin's runtime may have copied the handle before we took it away.
static OUTPUT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

/// Keeps standard output for [`send`]. Call it before anything of a plugin runs.
pub fn take_output() -> io::Result<()> {
    OUTPUT.store(take(STD_OUTPUT_HANDLE)?.0, Relaxed);
    Ok(())
}

pub fn take_input() -> io::Result<File> {
    let handle = take(STD_INPUT_HANDLE)?;
    // SAFETY: nobody else knows the handle any more.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

fn take(which: STD_HANDLE) -> io::Result<HANDLE> {
    // SAFETY: plain calls. Programs started by a plugin must not inherit the handle, or the pipe
    // stays open after we are gone.
    unsafe {
        let handle = GetStdHandle(which)?;
        SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;
        SetStdHandle(which, HANDLE::default())?;
        Ok(handle)
    }
}

pub fn send(message: &impl Serialize) -> io::Result<()> {
    send_line(&line(message))
}

/// A message as it goes over the pipe. The line break before it ends whatever a plugin managed to
/// print, so that only that is unreadable.
pub fn line(message: &impl Serialize) -> Vec<u8> {
    let mut line = vec![b'\n'];
    serde_json::to_writer(&mut line, message).expect("messages are plain data");
    line.push(b'\n');
    line
}

/// Doesn't allocate, so it also works while the process is crashing.
pub fn send_line(line: &[u8]) -> io::Result<()> {
    let handle = OUTPUT.load(Relaxed);
    if handle.is_null() {
        return Err(io::ErrorKind::NotConnected.into());
    }
    // SAFETY: the handle stays open for as long as the process runs, and this doesn't close it.
    let mut output = ManuallyDrop::new(unsafe { File::from_raw_handle(handle) });
    output.write_all(line)
}
