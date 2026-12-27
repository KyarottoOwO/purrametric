use std::cell::Cell;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use vst3::Steinberg::Vst::ViewType::kEditor;
use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait};
use vst3::Steinberg::{
    IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewContentScaleSupport,
    IPlugViewContentScaleSupportTrait, IPlugViewTrait, ViewRect, kPlatformTypeHWND, kResultFalse,
    kResultOk, kResultTrue, tresult,
};
use vst3::{Class, ComPtr, ComRef, ComWrapper};
use windows::Win32::Foundation::HWND;

use super::parameters::Mailbox;
use crate::editor::{Size, View, resize_contents};

/// How a plugin asks for another window size.
struct Frame {
    window: Cell<HWND>,
    is_resizing: Cell<bool>,
}

impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, wanted: *mut ViewRect) -> tresult {
        // Plugins ask again while they are told about the size they just asked for.
        if view.is_null() || wanted.is_null() || self.is_resizing.replace(true) {
            return kResultFalse;
        }
        // SAFETY: the plugin passes its own view and a rectangle.
        let result = unsafe {
            resize_contents(self.window.get(), size_of_rect(&*wanted));
            ComRef::from_raw_unchecked(view).onSize(wanted)
        };
        self.is_resizing.set(false);
        result
    }
}

pub struct Vst3View {
    view: ComPtr<IPlugView>,
    scaling: Option<ComPtr<IPlugViewContentScaleSupport>>,
    frame: ComWrapper<Frame>,
    is_attached: Cell<bool>,
    controller: ComPtr<IEditController>,
    /// Values the plugin wants to show, such as levels, from its sound half.
    shown: Arc<Mailbox>,
}

impl Vst3View {
    pub fn new(controller: ComPtr<IEditController>, shown: Arc<Mailbox>) -> Result<Vst3View> {
        // SAFETY: the plugin gives away a reference to a view, or null.
        let view = unsafe { ComPtr::from_raw(controller.createView(kEditor)) }
            .context("This plugin has no window.")?;
        // SAFETY: a call to a live view with a constant text.
        let fits = unsafe { view.isPlatformTypeSupported(kPlatformTypeHWND) } == kResultTrue;
        ensure!(fits, "This plugin's window doesn't work on Windows.");
        Ok(Vst3View {
            scaling: view.cast(),
            view,
            frame: ComWrapper::new(Frame {
                window: Cell::default(),
                is_resizing: Cell::new(false),
            }),
            is_attached: Cell::new(false),
            controller,
            shown,
        })
    }
}

// SAFETY of all calls below: the view is alive, and only its own thread gets here.
impl View for Vst3View {
    fn knows_scaling(&self) -> bool {
        self.scaling.is_some()
    }

    fn set_scale(&self, scale: f32) {
        if let Some(scaling) = &self.scaling {
            // SAFETY: see above.
            unsafe { scaling.setContentScaleFactor(scale) };
        }
    }

    fn size(&self) -> Size {
        let mut rect = rect_of(Size {
            width: 0,
            height: 0,
        });
        // SAFETY: see above.
        unsafe { self.view.getSize(&mut rect) };
        size_of_rect(&rect)
    }

    fn can_resize(&self) -> bool {
        // SAFETY: see above.
        unsafe { self.view.canResize() == kResultTrue }
    }

    fn attach(&self, window: HWND) -> Result<()> {
        self.frame.window.set(window);
        let frame = self.frame.as_com_ref::<IPlugFrame>();
        let frame = frame.expect("a frame is an IPlugFrame");
        // SAFETY: see above; `self` keeps the frame until `detach`.
        let result = unsafe {
            self.view.setFrame(frame.as_ptr());
            self.view.attached(window.0, kPlatformTypeHWND)
        };
        self.is_attached.set(result == kResultOk);
        ensure!(result == kResultOk, "This plugin couldn't show its window.");
        Ok(())
    }

    fn nearest_size(&self, size: Size) -> Size {
        let mut rect = rect_of(size);
        // SAFETY: see above.
        unsafe { self.view.checkSizeConstraint(&mut rect) };
        size_of_rect(&rect)
    }

    fn window_resized(&self, size: Size) {
        if !self.frame.is_resizing.get() && size != self.size() {
            // SAFETY: see above.
            unsafe { self.view.onSize(&mut rect_of(size)) };
        }
    }

    fn idle(&self) {
        for (id, value) in self.shown.take_all() {
            // SAFETY: see above.
            unsafe { self.controller.setParamNormalized(id, value) };
        }
    }

    fn detach(&self) {
        // SAFETY: see above.
        unsafe {
            self.view.setFrame(std::ptr::null_mut());
            if self.is_attached.replace(false) {
                self.view.removed();
            }
        }
    }
}

fn rect_of(size: Size) -> ViewRect {
    ViewRect {
        left: 0,
        top: 0,
        right: size.width,
        bottom: size.height,
    }
}

fn size_of_rect(rect: &ViewRect) -> Size {
    Size {
        width: rect.right.saturating_sub(rect.left),
        height: rect.bottom.saturating_sub(rect.top),
    }
}
