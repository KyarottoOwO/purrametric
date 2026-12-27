//! The windows plugins show their controls in.

use std::rc::Rc;
use std::sync::{Arc, Once};

use anyhow::{Context, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GW_CHILD,
    GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetWindow, GetWindowLongPtrW,
    GetWindowRect, IDC_ARROW, IsIconic, LoadCursorW, RegisterClassExW, SW_RESTORE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, USER_DEFAULT_SCREEN_DPI, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_DPICHANGED, WM_ERASEBKGND, WM_NCCREATE, WM_NCDESTROY, WM_SETFOCUS,
    WM_SIZE, WM_SIZING, WM_TIMER, WMSZ_BOTTOMLEFT, WMSZ_LEFT, WMSZ_TOP, WMSZ_TOPLEFT,
    WMSZ_TOPRIGHT, WNDCLASSEXW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_MAXIMIZEBOX,
    WS_OVERLAPPEDWINDOW, WS_THICKFRAME,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::signals::Signals;

const CLASS: PCWSTR = w!("PurrametricPlugin");
const IDLE_TIMER: usize = 1;
const IDLE_MS: u32 = 16;

/// In pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Size {
    pub width: i32,
    pub height: i32,
}

/// What a plugin draws. Any of these calls may come back with a request for another size.
pub(crate) trait View {
    /// Whether it can draw itself larger for screens with many pixels. Windows does it otherwise.
    fn knows_scaling(&self) -> bool;
    fn set_scale(&self, scale: f32);
    fn size(&self) -> Size;
    fn can_resize(&self) -> bool;
    fn attach(&self, window: HWND) -> Result<()>;
    /// The nearest size the plugin can have.
    fn nearest_size(&self, size: Size) -> Size;
    fn window_resized(&self, size: Size);
    fn idle(&self);
    fn detach(&self);
}

/// What the window procedure can reach.
struct Contents {
    view: Box<dyn View>,
    signals: Arc<Signals>,
}

pub(crate) struct EditorWindow {
    window: HWND,
    contents: Rc<Contents>,
}

impl EditorWindow {
    pub fn open(title: &str, view: Box<dyn View>, signals: Arc<Signals>) -> Result<EditorWindow> {
        let _dpi = DpiAwareness::set(if view.knows_scaling() {
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        } else {
            DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED
        });
        let contents = Rc::new(Contents { view, signals });
        let view = &contents.view;
        let mut style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
        if !view.can_resize() {
            style &= !(WS_THICKFRAME | WS_MAXIMIZEBOX);
        }
        register_class();
        // SAFETY: the class exists, and `contents` outlives the window: `drop` destroys it first.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                &HSTRING::from(title),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                None,
                None,
                None,
                Some(Rc::as_ptr(&contents).cast()),
            )
        };
        let editor = EditorWindow {
            window: window.context("Windows couldn't open a window for this plugin.")?,
            contents,
        };
        let view = &editor.contents.view;
        view.set_scale(scale_of(editor.window));
        resize_contents(editor.window, view.size());
        view.attach(editor.window)?;
        resize_contents(editor.window, view.size());
        center(editor.window);
        // SAFETY: the window belongs to this thread; its procedure handles the timer.
        unsafe { SetTimer(Some(editor.window), IDLE_TIMER, IDLE_MS, None) };
        editor.show();
        Ok(editor)
    }

    /// Brings the window to the front.
    pub fn show(&self) {
        // SAFETY: plain calls for a window of this thread.
        unsafe {
            let how = if IsIconic(self.window).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.window, how);
            let _ = SetForegroundWindow(self.window);
        }
    }

    pub fn handle(&self) -> HWND {
        self.window
    }
}

impl Drop for EditorWindow {
    fn drop(&mut self) {
        self.contents.view.detach();
        // SAFETY: the window belongs to this thread, and its last message clears the pointer to
        // `contents`.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

/// Windows created meanwhile are measured in this way, and plugins create some of their own.
struct DpiAwareness(DPI_AWARENESS_CONTEXT);

impl DpiAwareness {
    fn set(wanted: DPI_AWARENESS_CONTEXT) -> DpiAwareness {
        // SAFETY: only changes how this thread measures.
        DpiAwareness(unsafe { SetThreadDpiAwarenessContext(wanted) })
    }
}

impl Drop for DpiAwareness {
    fn drop(&mut self) {
        // SAFETY: goes back to what it was.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: a class for the whole process, with a procedure of the right type.
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_procedure),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&class);
        }
    });
}

fn scale_of(window: HWND) -> f32 {
    // SAFETY: plain call; 0 for a window that is gone.
    let dpi = unsafe { GetDpiForWindow(window) };
    dpi.max(USER_DEFAULT_SCREEN_DPI) as f32 / USER_DEFAULT_SCREEN_DPI as f32
}

/// How much larger a window is than what is inside of its frame.
fn frame_size(window: HWND) -> Size {
    let mut frame = RECT::default();
    // SAFETY: plain calls with a valid pointer.
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongPtrW(window, GWL_STYLE) as u32);
        let extended = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        let dpi = GetDpiForWindow(window);
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, extended, dpi);
    }
    Size {
        width: frame.right - frame.left,
        height: frame.bottom - frame.top,
    }
}

pub(crate) fn resize_contents(window: HWND, size: Size) {
    if size.width <= 0 || size.height <= 0 {
        return;
    }
    let frame = frame_size(window);
    let (width, height) = (size.width + frame.width, size.height + frame.height);
    // SAFETY: plain call.
    let _ = unsafe {
        SetWindowPos(
            window,
            None,
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// Keeps the title bar on the screen even if the plugin is larger than it.
fn center(window: HWND) {
    let mut outer = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls with valid pointers.
    unsafe {
        let nearest = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if GetWindowRect(window, &mut outer).is_err()
            || !GetMonitorInfoW(nearest, &mut monitor).as_bool()
        {
            return;
        }
        let screen = monitor.rcWork;
        let place = |start: i32, end: i32, length: i32| start + ((end - start - length) / 2).max(0);
        let x = place(screen.left, screen.right, outer.right - outer.left);
        let y = place(screen.top, screen.bottom, outer.bottom - outer.top);
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, None, x, y, 0, 0, flags);
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: this message brings a CREATESTRUCTW, with the pointer given to CreateWindowExW.
        unsafe {
            let created = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, created.lpCreateParams as isize);
        }
    }
    // SAFETY: null, or `contents` of the EditorWindow, which outlives the window.
    let contents =
        unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Contents).as_ref() };
    if let Some(contents) = contents
        && let Some(result) = contents.handle(window, message, wparam, lparam)
    {
        return result;
    }
    if message == WM_NCDESTROY {
        // SAFETY: plain call; nothing may use the pointer from here on.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
    }
    // SAFETY: passes on exactly what came in.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl Contents {
    fn handle(
        &self,
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        const DONE: Option<LRESULT> = Some(LRESULT(0));
        match message {
            // The plugin paints every pixel; painting them before would flicker.
            WM_ERASEBKGND => Some(LRESULT(1)),
            // Closed by the owner later: code of the plugin may be waiting for this to return.
            WM_CLOSE => {
                self.signals.close_editor();
                DONE
            }
            WM_TIMER if wparam.0 == IDLE_TIMER => {
                self.view.idle();
                DONE
            }
            WM_SETFOCUS => {
                // SAFETY: plain calls; there may be no child.
                if let Ok(child) = unsafe { GetWindow(window, GW_CHILD) } {
                    // SAFETY: the child was there a moment ago, and it is no problem if not.
                    let _ = unsafe { SetFocus(Some(child)) };
                }
                DONE
            }
            WM_SIZE => {
                let mut inside = RECT::default();
                // SAFETY: plain calls with a valid pointer.
                let is_visible = unsafe {
                    GetClientRect(window, &mut inside).is_ok() && !IsIconic(window).as_bool()
                };
                if is_visible {
                    self.view.window_resized(Size {
                        width: inside.right,
                        height: inside.bottom,
                    });
                }
                DONE
            }
            WM_SIZING => {
                // SAFETY: this message brings the rectangle the window is about to have.
                let outer = unsafe { &mut *(lparam.0 as *mut RECT) };
                self.fit_dragged(window, wparam.0 as u32, outer);
                Some(LRESULT(1))
            }
            WM_DPICHANGED if self.view.knows_scaling() => {
                // SAFETY: this message brings the rectangle Windows suggests.
                let suggested = unsafe { *(lparam.0 as *const RECT) };
                let (x, y) = (suggested.left, suggested.top);
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                // SAFETY: plain call.
                let _ = unsafe { SetWindowPos(window, None, x, y, 0, 0, flags) };
                self.view.set_scale(scale_of(window));
                resize_contents(window, self.view.size());
                DONE
            }
            _ => None,
        }
    }

    /// Makes the window follow the sizes the plugin allows while its border is dragged. The side
    /// that isn't dragged stays in place.
    fn fit_dragged(&self, window: HWND, edge: u32, outer: &mut RECT) {
        let frame = frame_size(window);
        let nearest = self.view.nearest_size(Size {
            width: outer.right - outer.left - frame.width,
            height: outer.bottom - outer.top - frame.height,
        });
        let (width, height) = (nearest.width + frame.width, nearest.height + frame.height);
        if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
            outer.left = outer.right - width;
        } else {
            outer.right = outer.left + width;
        }
        if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
            outer.top = outer.bottom - height;
        } else {
            outer.bottom = outer.top + height;
        }
    }
}
