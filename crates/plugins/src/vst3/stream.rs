use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;

use vst3::Steinberg::IBStream_::IStreamSeekMode_::{kIBSeekCur, kIBSeekEnd, kIBSeekSet};
use vst3::Steinberg::{
    IBStream, IBStreamTrait, int32, int64, kInvalidArgument, kOutOfMemory, kResultOk, tresult,
};
use vst3::{Class, ComPtr, ComWrapper};

use crate::MAX_STATE_BYTES;

/// A file in memory that plugins write their state to and read it from.
pub struct Stream {
    contents: RefCell<Vec<u8>>,
    position: Cell<usize>,
}

impl Stream {
    pub fn new(contents: Vec<u8>) -> ComWrapper<Stream> {
        ComWrapper::new(Stream {
            contents: RefCell::new(contents),
            position: Cell::new(0),
        })
    }

    pub fn rewind(&self) {
        self.position.set(0);
    }

    pub fn take_contents(&self) -> Vec<u8> {
        self.contents.take()
    }
}

pub fn pointer(stream: &ComWrapper<Stream>) -> ComPtr<IBStream> {
    stream.to_com_ptr().expect("a stream is an IBStream")
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, wanted: int32, done: *mut int32) -> tresult {
        let contents = self.contents.borrow();
        let unread = contents.get(self.position.get()..).unwrap_or_default();
        let count = unread.len().min(wanted.max(0) as usize);
        // SAFETY: the plugin's buffer has room for `wanted` bytes; `done` may be null.
        unsafe {
            ptr::copy_nonoverlapping(unread.as_ptr(), buffer.cast(), count);
            write_if_wanted(done, count as int32);
        }
        self.position.set(self.position.get() + count);
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, count: int32, done: *mut int32) -> tresult {
        let Ok(count) = usize::try_from(count) else {
            return kInvalidArgument;
        };
        let start = self.position.get();
        let end = start.saturating_add(count);
        if end > MAX_STATE_BYTES {
            return kOutOfMemory;
        }
        let mut contents = self.contents.borrow_mut();
        if contents.len() < end {
            contents.resize(end, 0);
        }
        // SAFETY: the plugin's buffer holds `count` bytes; `done` may be null.
        unsafe {
            ptr::copy_nonoverlapping(buffer.cast(), contents[start..end].as_mut_ptr(), count);
            write_if_wanted(done, count as int32);
        }
        self.position.set(end);
        kResultOk
    }

    #[allow(non_upper_case_globals)]
    unsafe fn seek(&self, offset: int64, mode: int32, result: *mut int64) -> tresult {
        let origin = match mode {
            kIBSeekSet => 0,
            kIBSeekCur => self.position.get(),
            kIBSeekEnd => self.contents.borrow().len(),
            _ => return kInvalidArgument,
        };
        let position = (origin as i64).checked_add(offset);
        let Some(position) = position.and_then(|position| usize::try_from(position).ok()) else {
            return kInvalidArgument;
        };
        self.position.set(position);
        // SAFETY: null, or a place for the result.
        unsafe { write_if_wanted(result, position as int64) };
        kResultOk
    }

    unsafe fn tell(&self, position: *mut int64) -> tresult {
        // SAFETY: null, or a place for the result.
        unsafe { write_if_wanted(position, self.position.get() as int64) };
        kResultOk
    }
}

/// # Safety
/// `target` is null or valid for writing.
pub unsafe fn write_if_wanted<T>(target: *mut T, value: T) {
    if !target.is_null() {
        // SAFETY: not null, so the caller vouches for it.
        unsafe { target.write(value) };
    }
}
