//! The part that runs inside Windows' audio engine: noise suppression and EQ for every stream of a
//! device, and the exchange with the plugin host.
//!
//! The process it runs in, audiodg.exe, plays all sound of the PC and ends when anything in it
//! crashes. So nothing here may panic across the border to it, wait, or trust what other
//! processes write.

mod format;
mod media_type;
mod object;
mod stream;

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use link::APO_CLASS;
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE, S_OK};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

pub use format::StreamFormat;
pub use media_type::float_media_type;

use crate::object::Apo;

/// Objects and locks that need this DLL to stay loaded.
static USES: AtomicU32 = AtomicU32::new(0);

/// Part of every object, so the DLL stays while there is one.
struct Use;

impl Use {
    fn begin() -> Use {
        USES.fetch_add(1, Ordering::Relaxed);
        Use
    }
}

impl Drop for Use {
    fn drop(&mut self) {
        USES.fetch_sub(1, Ordering::Release);
    }
}

#[implement(IClassFactory)]
struct Factory;

#[allow(non_snake_case)]
impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        let outer = outer.as_ref().map_or(ptr::null_mut(), Interface::as_raw);
        // SAFETY: both pointers were checked, and COM keeps the outer object alive around ours.
        unsafe { Apo::create(outer, &*interface, object).ok() }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            USES.fetch_add(1, Ordering::Relaxed);
        } else {
            USES.fetch_sub(1, Ordering::Release);
        }
        Ok(())
    }
}

/// # Safety
/// Only for COM, which passes valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: the pointers were checked and come from COM.
    unsafe {
        *object = ptr::null_mut();
        if *class != APO_CLASS {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        IClassFactory::from(Factory).query(interface, object)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if USES.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
