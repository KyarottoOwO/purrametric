//! Keys that play sounds while another program is in front, such as a game.

use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use futures::channel::mpsc::UnboundedSender;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_0,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
};

use crate::app::AppEvent;

/// How many sounds have a key of their own: 1 to 9. The 0 stops them all.
pub const SOUNDS: usize = 9;

/// Runs until it is dropped, and then the keys belong to other programs again.
pub struct Shortcuts {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    /// The digits that another program has already.
    pub taken: Vec<u32>,
}

impl Shortcuts {
    pub fn start(events: UnboundedSender<AppEvent>) -> io::Result<Shortcuts> {
        let (send, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("shortcuts".into())
            .spawn(move || {
                let mut message = MSG::default();
                // SAFETY: a place for a message. This makes Windows create the thread's queue, so
                // that `drop` can always reach it.
                let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
                let digits = 0..=SOUNDS as u32;
                let (free, taken): (Vec<_>, Vec<_>) = digits.partition(|digit| register(*digit));
                // SAFETY: plain call.
                let _ = send.send((unsafe { GetCurrentThreadId() }, taken));
                // SAFETY: a place for the message. It returns 0 for `WM_QUIT` and -1 for errors.
                while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                    if message.message == WM_HOTKEY {
                        let digit = message.wParam.0;
                        let _ = events.unbounded_send(AppEvent::Shortcut(digit));
                    }
                }
                for digit in free {
                    // SAFETY: registered by this thread.
                    let _ = unsafe { UnregisterHotKey(None, digit as i32) };
                }
            })?;
        let (thread_id, taken) = started.recv().map_err(io::Error::other)?;
        Ok(Shortcuts {
            thread_id,
            thread: Some(thread),
            taken,
        })
    }
}

impl Drop for Shortcuts {
    fn drop(&mut self) {
        // SAFETY: plain call. The thread runs until it gets this, so the number is still its own.
        let is_told =
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok();
        if let Some(thread) = self.thread.take().filter(|_| is_told) {
            let _ = thread.join();
        }
    }
}

fn register(digit: u32) -> bool {
    let keys = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
    // SAFETY: plain call. Without a window, the messages go to this thread.
    unsafe { RegisterHotKey(None, digit as i32, keys, u32::from(VK_0.0) + digit) }.is_ok()
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;

    use super::*;

    #[test]
    fn keys_arrive_and_are_given_back() {
        let (send, mut events) = unbounded();
        let first = Shortcuts::start(send.clone()).unwrap();
        let second = Shortcuts::start(send.clone()).unwrap();
        // Another program on this PC may have some of them too.
        assert_eq!(second.taken.len(), SOUNDS + 1);
        // SAFETY: plain call. What Windows does when somebody presses the keys.
        unsafe { PostThreadMessageW(first.thread_id, WM_HOTKEY, WPARAM(3), LPARAM(0)) }.unwrap();
        let taken = first.taken.clone();
        drop((first, second));
        assert!(matches!(events.try_recv(), Ok(AppEvent::Shortcut(3))));
        assert_eq!(Shortcuts::start(send).unwrap().taken, taken);
    }
}
