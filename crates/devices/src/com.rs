use std::marker::PhantomData;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

/// Keeps COM ready on this thread. Threads that already run an apartment of their own, such as
/// the window's, keep it.
pub struct Com {
    must_close: bool,
    /// COM is set up per thread, so this may not leave the one it was made on.
    _stays_here: PhantomData<*const ()>,
}

impl Com {
    pub fn start() -> Com {
        // SAFETY: balanced by CoUninitialize on this same thread, and only when it succeeded.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Com {
            must_close: result.is_ok(),
            _stays_here: PhantomData,
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.must_close {
            // SAFETY: see `start`.
            unsafe { CoUninitialize() };
        }
    }
}
