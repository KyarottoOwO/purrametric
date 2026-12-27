//! Where windows are on the screen: whether anybody can see ours, and where the popup belongs.

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use gpui::{Bounds, DisplayId, Pixels, Size, Window, point, px, size};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWMWINDOWATTRIBUTE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgnIndirect, DeleteObject, GetMonitorInfoW, HRGN,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, NULLREGION, RGN_DIFF,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use crate::win;

const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(500);
/// More windows than anybody has above ours. The list can change while it is walked.
const MAX_WINDOWS: usize = 2000;

/// Remembers whether a window can be seen, because finding out takes a look at every window
/// above it.
pub struct Sight {
    is_covered: bool,
    looked_at: Option<Instant>,
}

impl Sight {
    pub fn new() -> Sight {
        Sight {
            is_covered: false,
            looked_at: None,
        }
    }

    /// GPUI knows about minimized windows and other desktops, but not about windows in front.
    pub fn can_see(&mut self, window: &Window) -> bool {
        #[cfg(feature = "demo")]
        if crate::demo::has("watched") {
            return true;
        }
        if !window.is_visible() {
            return false;
        }
        let is_recent = (self.looked_at).is_some_and(|at| at.elapsed() < LOOK_AGAIN_AFTER);
        if !is_recent {
            self.looked_at = Some(Instant::now());
            self.is_covered = win::handle(window).is_some_and(is_covered);
        }
        !self.is_covered
    }
}

struct Region(HRGN);

impl Region {
    fn of(area: &RECT) -> Region {
        // SAFETY: the rectangle is valid. The region is ours and deleted when this is dropped.
        Region(unsafe { CreateRectRgnIndirect(area) })
    }

    /// Takes `area` away and tells whether nothing is left.
    fn cut(&mut self, area: &RECT) -> bool {
        let other = Region::of(area);
        // SAFETY: both regions are ours. The result may be one of the sources.
        unsafe { CombineRgn(Some(self.0), Some(self.0), Some(other.0), RGN_DIFF) == NULLREGION }
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: the region is ours and isn't selected into anything.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

fn is_covered(ours: HWND) -> bool {
    let Some(area) = frame(ours) else {
        return false;
    };
    let mut left = Region::of(&area);
    let mut above = ours;
    for _ in 0..MAX_WINDOWS {
        // SAFETY: a window that is gone by now makes this fail, which ends the walk.
        let Ok(window) = (unsafe { GetWindow(above, GW_HWNDPREV) }) else {
            return false;
        };
        above = window;
        if hides_what_is_behind(window)
            && let Some(area) = frame(window)
            && left.cut(&area)
        {
            return true;
        }
    }
    false
}

/// Overlays of games and drivers lie over the whole screen without showing anything, so everything
/// that could be one counts as see-through.
fn hides_what_is_behind(window: HWND) -> bool {
    let maybe_see_through =
        (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0;
    // SAFETY: plain questions about a window. They fail quietly if it is gone.
    unsafe {
        IsWindowVisible(window).as_bool()
            && !IsIconic(window).as_bool()
            && GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & maybe_see_through == 0
            && attribute::<u32>(window, DWMWA_CLOAKED) == Some(0)
    }
}

/// The part of a window that can be seen, without the invisible borders for resizing it.
fn frame(window: HWND) -> Option<RECT> {
    attribute(window, DWMWA_EXTENDED_FRAME_BOUNDS)
}

/// Only for attributes that are plain numbers.
fn attribute<T: Default + Copy>(window: HWND, which: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut value = T::default();
    // SAFETY: Windows writes at most the given size into `value`, which may hold any bits.
    unsafe {
        DwmGetWindowAttribute(
            window,
            which,
            (&raw mut value).cast::<c_void>(),
            size_of::<T>() as u32,
        )
    }
    .ok()?;
    Some(value)
}

/// Windows only rounds the corners of ordinary windows by itself.
pub fn round_corners(window: &Window) {
    let Some(window) = win::handle(window) else {
        return;
    };
    let how = DWMWCP_ROUND;
    // SAFETY: the value lives until the call returns. Windows 10 refuses it, which is fine.
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const how).cast::<c_void>(),
            size_of_val(&how) as u32,
        )
    };
}

/// An area of the screen in real pixels, as Windows counts them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl From<RECT> for Area {
    fn from(rect: RECT) -> Area {
        Area {
            left: rect.left as f32,
            top: rect.top as f32,
            right: rect.right as f32,
            bottom: rect.bottom as f32,
        }
    }
}

/// The screen the tray icon is on.
struct Screen {
    whole: Area,
    /// Without the taskbar.
    free: Area,
    scale: f32,
}

/// Where a popup of this size goes when the tray icon is at `icon`, and on which screen. The
/// height may come out smaller than asked for.
pub fn place_popup(icon: Area, wanted: Size<Pixels>) -> Option<(DisplayId, Bounds<Pixels>)> {
    let middle = POINT {
        x: ((icon.left + icon.right) / 2.0) as i32,
        y: ((icon.top + icon.bottom) / 2.0) as i32,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: all of the pointers are to locals of the right type.
    let monitor = unsafe {
        let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).ok().ok()?;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y).ok()?;
        monitor
    };
    let screen = Screen {
        whole: info.rcMonitor.into(),
        free: info.rcWork.into(),
        scale: dpi as f32 / 96.0,
    };
    let place = place_near(icon, wanted, &screen);
    Some((DisplayId::new(monitor.0 as u64), place))
}

/// Next to the edge of the screen the icon is at, which is where the taskbar is or, when it hides
/// itself, will be.
fn place_near(icon: Area, wanted: Size<Pixels>, screen: &Screen) -> Bounds<Pixels> {
    const MARGIN: f32 = 12.0;
    let margin = MARGIN * screen.scale;
    let Area {
        left,
        top,
        right,
        bottom,
    } = screen.free;
    let (width, height) = (
        (wanted.width.as_f32() * screen.scale).min(right - left - 2.0 * margin),
        (wanted.height.as_f32() * screen.scale).min(bottom - top - 2.0 * margin),
    );
    let (icon_x, icon_y) = (
        (icon.left + icon.right) / 2.0,
        (icon.top + icon.bottom) / 2.0,
    );
    let whole = screen.whole;
    let from_left = icon_x - whole.left;
    let from_right = whole.right - icon_x;
    let from_top = icon_y - whole.top;
    let from_bottom = whole.bottom - icon_y;
    let nearest = from_left.min(from_right).min(from_top).min(from_bottom);

    let centered_x = icon_x - width / 2.0;
    let centered_y = icon_y - height / 2.0;
    let (x, y) = if nearest == from_bottom {
        (centered_x, bottom.min(icon.top) - margin - height)
    } else if nearest == from_top {
        (centered_x, top.max(icon.bottom) + margin)
    } else if nearest == from_left {
        (left.max(icon.right) + margin, centered_y)
    } else {
        (right.min(icon.left) - margin - width, centered_y)
    };
    let x = x.min(right - margin - width).max(left + margin);
    let y = y.min(bottom - margin - height).max(top + margin);
    let logical = |pixels: f32| px(pixels / screen.scale);
    Bounds::new(
        point(logical(x), logical(y)),
        size(logical(width), logical(height)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WANTED: Size<Pixels> = Size {
        width: px(384.0),
        height: px(600.0),
    };

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Area {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    fn icon_at(x: f32, y: f32) -> Area {
        area(x - 16.0, y - 16.0, x + 16.0, y + 16.0)
    }

    fn assert_inside(place: Bounds<Pixels>, screen: &Screen) {
        let scale = screen.scale;
        assert!(place.left().as_f32() * scale >= screen.free.left);
        assert!(place.top().as_f32() * scale >= screen.free.top);
        assert!(place.right().as_f32() * scale <= screen.free.right);
        assert!(place.bottom().as_f32() * scale <= screen.free.bottom);
    }

    #[test]
    fn the_popup_sits_above_a_taskbar_at_the_bottom_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let bar = 48.0 * scale;
            let screen = Screen {
                whole: area(0.0, 0.0, 2560.0, 1440.0),
                free: area(0.0, 0.0, 2560.0, 1440.0 - bar),
                scale,
            };
            let place = place_near(icon_at(2000.0, 1440.0 - bar / 2.0), WANTED, &screen);
            assert_inside(place, &screen);
            assert_eq!(place.size, WANTED);
            assert!((place.center().x.as_f32() * scale - 2000.0).abs() < 1.0);
            let gap = 1440.0 - bar - place.bottom().as_f32() * scale;
            assert!((gap - 12.0 * scale).abs() < 1.0, "gap of {gap} at {scale}");
        }
    }

    #[test]
    fn the_popup_follows_the_taskbar_to_every_edge() {
        let whole = area(1920.0, 0.0, 3840.0, 1080.0);
        let cases = [
            (area(1920.0, 48.0, 3840.0, 1080.0), icon_at(3600.0, 24.0)),
            (area(1968.0, 0.0, 3840.0, 1080.0), icon_at(1944.0, 900.0)),
            (area(1920.0, 0.0, 3792.0, 1080.0), icon_at(3816.0, 900.0)),
        ];
        for (free, icon) in cases {
            let screen = Screen {
                whole,
                free,
                scale: 1.0,
            };
            assert_inside(place_near(icon, WANTED, &screen), &screen);
        }
    }

    #[test]
    fn a_taskbar_that_hides_itself_is_not_covered() {
        let whole = area(0.0, 0.0, 1920.0, 1080.0);
        let screen = Screen {
            whole,
            free: whole,
            scale: 1.0,
        };
        let place = place_near(icon_at(1700.0, 1056.0), WANTED, &screen);
        assert!(place.bottom() <= px(1040.0));
    }

    #[test]
    fn a_small_screen_gets_a_shorter_popup() {
        let screen = Screen {
            whole: area(0.0, 0.0, 1920.0, 1080.0),
            free: area(0.0, 0.0, 1920.0, 984.0),
            scale: 2.0,
        };
        let place = place_near(icon_at(1700.0, 1032.0), WANTED, &screen);
        assert_inside(place, &screen);
        assert!(place.size.height < WANTED.height);
    }
}
