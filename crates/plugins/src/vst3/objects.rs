//! What a plugin expects its host to have.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_void};
use std::ptr;
use std::sync::Arc;

use vst3::Steinberg::Vst::IAttributeList_::AttrID;
use vst3::Steinberg::Vst::RestartFlags_::{
    kIoChanged, kLatencyChanged, kParamValuesChanged, kReloadComponent,
};
use vst3::Steinberg::Vst::{
    Event, IAttributeList, IAttributeList_iid, IAttributeListTrait, IAudioProcessor_iid,
    IComponent_iid, IComponentHandler, IComponentHandler2, IComponentHandler2Trait,
    IComponentHandlerTrait, IConnectionPoint_iid, IEditController_iid, IEventList, IEventList_iid,
    IEventListTrait, IHostApplication, IHostApplicationTrait, IMessage, IMessage_iid,
    IMessageTrait, IParamValueQueue_iid, IParameterChanges_iid, IPlugInterfaceSupport,
    IPlugInterfaceSupportTrait, ParamID, ParamValue, String128, TChar,
};
use vst3::Steinberg::{
    FIDString, TBool, TUID, int32, int64, kInvalidArgument, kNoInterface, kNotImplemented,
    kResultFalse, kResultOk, tresult, uint32,
};
use vst3::{Class, ComPtr, ComWrapper};

use super::parameters::Mailbox;
use super::stream::write_if_wanted;
use crate::signals::Signals;
use crate::{HOST_NAME, MAX_STATE_BYTES};

pub struct HostApplication;

impl Class for HostApplication {
    type Interfaces = (IHostApplication, IPlugInterfaceSupport);
}

impl IHostApplicationTrait for HostApplication {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        let mut text: String128 = [0; 128];
        for (to, unit) in text.iter_mut().zip(HOST_NAME.encode_utf16()) {
            *to = unit;
        }
        // SAFETY: null, or a place for the name.
        unsafe { write_if_wanted(name, text) };
        kResultOk
    }

    unsafe fn createInstance(
        &self,
        class_id: *mut TUID,
        _interface_id: *mut TUID,
        object: *mut *mut c_void,
    ) -> tresult {
        // SAFETY: null, or an id.
        let created: *mut c_void = match unsafe { class_id.as_ref() } {
            Some(id) if *id == IMessage_iid => Message::create().into_raw().cast(),
            Some(id) if *id == IAttributeList_iid => Attributes::create().into_raw().cast(),
            _ => ptr::null_mut(),
        };
        // SAFETY: null, or a place for the pointer.
        unsafe { write_if_wanted(object, created) };
        if created.is_null() {
            kNoInterface
        } else {
            kResultOk
        }
    }
}

impl IPlugInterfaceSupportTrait for HostApplication {
    unsafe fn isPlugInterfaceSupported(&self, interface_id: *const TUID) -> tresult {
        let used = [
            IComponent_iid,
            IAudioProcessor_iid,
            IEditController_iid,
            IConnectionPoint_iid,
            IParameterChanges_iid,
            IParamValueQueue_iid,
            IEventList_iid,
        ];
        // SAFETY: null, or an id.
        let is_used = unsafe { interface_id.as_ref() }.is_some_and(|id| used.contains(id));
        if is_used { kResultOk } else { kResultFalse }
    }
}

/// What the two halves of a plugin send each other.
struct Message {
    id: RefCell<CString>,
    attributes: ComPtr<IAttributeList>,
}

impl Message {
    fn create() -> ComPtr<IMessage> {
        let message = Message {
            id: RefCell::default(),
            attributes: Attributes::create(),
        };
        (ComWrapper::new(message).to_com_ptr()).expect("a message is an IMessage")
    }
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        // SAFETY: null, or text with a zero at the end.
        let id = (!id.is_null()).then(|| unsafe { CStr::from_ptr(id) }.to_owned());
        self.id.replace(id.unwrap_or_default());
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_ptr()
    }
}

enum Attribute {
    Integer(i64),
    Float(f64),
    Text(Vec<u16>),
    Binary(Vec<u8>),
}

#[derive(Default)]
struct Attributes(RefCell<HashMap<CString, Attribute>>);

impl Attributes {
    fn create() -> ComPtr<IAttributeList> {
        (ComWrapper::new(Attributes::default()).to_com_ptr()).expect("it is an IAttributeList")
    }

    /// # Safety
    /// `id` is null or text with a zero at the end.
    unsafe fn set(&self, id: AttrID, value: Attribute) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: not null, so the caller vouches for it.
        let id = unsafe { CStr::from_ptr(id) }.to_owned();
        self.0.borrow_mut().insert(id, value);
        kResultOk
    }

    /// Hands the value to `take`, which says whether it was of the right kind.
    ///
    /// # Safety
    /// `id` is null or text with a zero at the end.
    unsafe fn get(&self, id: AttrID, take: impl FnOnce(&Attribute) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: not null, so the caller vouches for it.
        let id = unsafe { CStr::from_ptr(id) };
        match self.0.borrow().get(id).map(take) {
            Some(true) => kResultOk,
            _ => kResultFalse,
        }
    }
}

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

// SAFETY of all calls below: ids are zero-terminated texts and the other pointers are valid for
// the sizes given with them; plugins get both from the SDK's own headers.
impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        // SAFETY: see above.
        unsafe { self.set(id, Attribute::Integer(value)) }
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        let take = |attribute: &Attribute| match attribute {
            Attribute::Integer(stored) => {
                // SAFETY: see above.
                unsafe { write_if_wanted(value, *stored) };
                true
            }
            _ => false,
        };
        // SAFETY: see above.
        unsafe { self.get(id, take) }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        // SAFETY: see above.
        unsafe { self.set(id, Attribute::Float(value)) }
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        let take = |attribute: &Attribute| match attribute {
            Attribute::Float(stored) => {
                // SAFETY: see above.
                unsafe { write_if_wanted(value, *stored) };
                true
            }
            _ => false,
        };
        // SAFETY: see above.
        unsafe { self.get(id, take) }
    }

    unsafe fn setString(&self, id: AttrID, text: *const TChar) -> tresult {
        if text.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: see above.
        unsafe {
            let length = (0..)
                .take_while(|index| *text.add(*index) != 0)
                .take(MAX_STATE_BYTES)
                .count();
            let text = std::slice::from_raw_parts(text, length).to_vec();
            self.set(id, Attribute::Text(text))
        }
    }

    unsafe fn getString(&self, id: AttrID, text: *mut TChar, bytes: uint32) -> tresult {
        let room = (bytes as usize / size_of::<TChar>()).checked_sub(1);
        let Some(room) = room.filter(|_| !text.is_null()) else {
            return kInvalidArgument;
        };
        let take = |attribute: &Attribute| match attribute {
            Attribute::Text(stored) => {
                let count = stored.len().min(room);
                // SAFETY: see above.
                unsafe {
                    ptr::copy_nonoverlapping(stored.as_ptr(), text, count);
                    *text.add(count) = 0;
                }
                true
            }
            _ => false,
        };
        // SAFETY: see above.
        unsafe { self.get(id, take) }
    }

    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, bytes: uint32) -> tresult {
        let data = if data.is_null() {
            Vec::new()
        } else {
            // SAFETY: see above.
            unsafe { std::slice::from_raw_parts(data.cast(), bytes as usize) }.to_vec()
        };
        // SAFETY: see above.
        unsafe { self.set(id, Attribute::Binary(data)) }
    }

    unsafe fn getBinary(
        &self,
        id: AttrID,
        data: *mut *const c_void,
        bytes: *mut uint32,
    ) -> tresult {
        let take = |attribute: &Attribute| match attribute {
            Attribute::Binary(stored) => {
                // SAFETY: see above. The bytes stay until the attribute is set again.
                unsafe {
                    write_if_wanted(data, stored.as_ptr().cast());
                    write_if_wanted(bytes, stored.len() as uint32);
                }
                true
            }
            _ => false,
        };
        // SAFETY: see above.
        unsafe { self.get(id, take) }
    }
}

/// Hears about everything the user does in the plugin's window.
pub struct Handler {
    /// Changed parameters on their way to the sound.
    pub edits: Arc<Mailbox>,
    pub signals: Arc<Signals>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler, IComponentHandler2);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        self.edits.put(id, value);
        self.signals.edited();
        kResultOk
    }

    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        if flags & (kReloadComponent | kIoChanged | kLatencyChanged) != 0 {
            self.signals.needs_restart();
        }
        if flags & (kReloadComponent | kParamValuesChanged) != 0 {
            self.signals.edited();
        }
        kResultOk
    }
}

impl IComponentHandler2Trait for Handler {
    unsafe fn setDirty(&self, is_dirty: TBool) -> tresult {
        if is_dirty != 0 {
            self.signals.edited();
        }
        kResultOk
    }

    unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
        kNotImplemented
    }

    unsafe fn startGroupEdit(&self) -> tresult {
        kResultOk
    }

    unsafe fn finishGroupEdit(&self) -> tresult {
        kResultOk
    }
}

/// Some effects use the list of notes without looking whether there is one.
pub struct NoEvents;

impl Class for NoEvents {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for NoEvents {
    unsafe fn getEventCount(&self) -> int32 {
        0
    }

    unsafe fn getEvent(&self, _index: int32, _event: *mut Event) -> tresult {
        kInvalidArgument
    }

    unsafe fn addEvent(&self, _event: *mut Event) -> tresult {
        kResultFalse
    }
}
