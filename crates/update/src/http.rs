use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::Problem;

/// GitHub wants one. It says nothing about the PC, not even the version of the app.
const USER_AGENT: PCWSTR = w!("purrametric-updater");
const CONNECT_TIMEOUT_MS: i32 = 15_000;
const TRANSFER_TIMEOUT_MS: i32 = 30_000;
const READ_SIZE: usize = 64 * 1024;
const OK: u32 = 200;

#[derive(Clone, Copy)]
pub struct Server {
    pub name: &'static str,
    pub port: u16,
    pub is_encrypted: bool,
}

impl Server {
    pub const GITHUB: Server = Server {
        name: "github.com",
        port: INTERNET_DEFAULT_HTTPS_PORT,
        is_encrypted: true,
    };

    /// Hands what is at `path` to `receive`, piece by piece. Follows redirects, but never from an
    /// encrypted address to an open one.
    pub fn get(
        &self,
        path: &str,
        longest: u64,
        time_limit: Duration,
        mut receive: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<(), Problem> {
        let deadline = Instant::now() + time_limit;
        let request = self.request(path).map_err(Problem::Offline)?;
        let status = request.status().map_err(Problem::Offline)?;
        if status != OK {
            return Err(Problem::Server(status));
        }
        let mut buffer = vec![0; READ_SIZE];
        let mut received = 0;
        loop {
            let part = request.read(&mut buffer).map_err(Problem::Offline)?;
            if part.is_empty() {
                return Ok(());
            }
            received += part.len() as u64;
            if received > longest {
                return Err(Problem::Damaged);
            }
            if Instant::now() > deadline {
                return Err(Problem::Offline(io::ErrorKind::TimedOut.into()));
            }
            receive(part).map_err(Problem::Disk)?;
        }
    }

    fn request(&self, path: &str) -> io::Result<Request> {
        let encryption = if self.is_encrypted {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        // SAFETY: all texts are null-terminated and outlive the calls, and every handle is used
        // while its owner is alive.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                USER_AGENT,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(
                session.0,
                CONNECT_TIMEOUT_MS,
                CONNECT_TIMEOUT_MS,
                TRANSFER_TIMEOUT_MS,
                TRANSFER_TIMEOUT_MS,
            )?;
            let connection = Handle::new(WinHttpConnect(
                session.0,
                &HSTRING::from(self.name),
                self.port,
                0,
            ))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                null(),
                encryption,
            ))?;
            // A connection kept open holds up the end of the app for seconds.
            let unwanted = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_KEEP_ALIVE;
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&unwanted.to_ne_bytes()),
            )?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, null_mut())?;
            Ok(Request {
                request,
                _connection: connection,
                _session: session,
            })
        }
    }
}

struct Request {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Request {
    fn status(&self) -> io::Result<u32> {
        let mut status = 0u32;
        let mut size = size_of_val(&status) as u32;
        // SAFETY: Windows writes at most `size` bytes to `status`, which is a number as asked for.
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut size,
                null_mut(),
            )?;
        }
        Ok(status)
    }

    /// Empty at the end.
    fn read<'a>(&self, buffer: &'a mut [u8]) -> io::Result<&'a [u8]> {
        let mut length = 0;
        // SAFETY: Windows writes at most as many bytes as the buffer has.
        unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut length,
            )?;
        }
        Ok(&buffer[..length as usize])
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> io::Result<Handle> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Handle(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}
