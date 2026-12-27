//! The few things about windows and processes GPUI has no say in.

use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};

use anyhow::Result;
use chain::store;
use futures::channel::mpsc::UnboundedSender;
use gpui::Window;
use link::Event;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, SW_SHOW, ShowWindowAsync,
};
use windows::core::HSTRING;

use crate::app::AppEvent;

pub fn handle(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

pub fn bring_to_front(window: &Window) {
    if let Some(window) = handle(window) {
        // SAFETY: the handle belongs to the live window we were given.
        unsafe {
            let how = if IsIconic(window).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindowAsync(window, how);
        }
    }
    window.activate_window();
}

/// Copies of the app that keep their settings in different folders don't know each other.
fn name_for_this_user(what: &str) -> String {
    let mut folder = DefaultHasher::new();
    store::user_folder().hash(&mut folder);
    format!(r"Local\Purrametric.{what}.{:016x}", folder.finish())
}

fn show_event() -> Result<Event> {
    Ok(Event::named(&name_for_this_user("Show"))?)
}

/// Held by the first process of the app. Later ones make it show its window and leave.
pub struct OnlyInstance {
    _mutex: HANDLE,
}

impl OnlyInstance {
    pub fn claim() -> Result<Option<OnlyInstance>> {
        let name = HSTRING::from(name_for_this_user("Instance"));
        // SAFETY: the name is a valid string, and the handle stays open until the process ends.
        let (mutex, is_second) = unsafe {
            let mutex = CreateMutexW(None, false, &name)?;
            (mutex, GetLastError() == ERROR_ALREADY_EXISTS)
        };
        if is_second {
            // SAFETY: a plain call. It lets the first process take the focus from us.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            show_event()?.set();
            return Ok(None);
        }
        Ok(Some(OnlyInstance { _mutex: mutex }))
    }

    /// Tells about every later start of the app.
    pub fn watch(&self, events: UnboundedSender<AppEvent>) -> Result<()> {
        let started = show_event()?;
        std::thread::Builder::new()
            .name("second starts".into())
            .spawn(move || {
                while started.wait(u32::MAX) {
                    if events.unbounded_send(AppEvent::ShowWindow).is_err() {
                        break;
                    }
                }
            })?;
        Ok(())
    }
}
