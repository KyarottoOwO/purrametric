//! Everything the mouse can do, for people who use the keyboard.

use std::cell::{Cell, RefCell};

use gpui::{prelude::*, *};

use crate::theme::palette;

actions!(keyboard, [NextControl, PreviousControl]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextControl, None),
        KeyBinding::new("shift-tab", PreviousControl, None),
    ]);
}

/// The outline of whatever the keyboard is on. Inside of it, because a shadow around something
/// see-through fills it.
pub fn ring(cx: &App) -> Vec<BoxShadow> {
    vec![BoxShadow {
        spread_radius: px(2.0),
        inset: true,
        ..BoxShadow::new(px(0.0), px(0.0), palette(cx).text)
    }]
}

pub trait Reachable: StatefulInteractiveElement + Sized {
    /// Makes Tab stop here. Enter and Space then do what a click does.
    fn reachable(self, cx: &App) -> Self {
        let ring = ring(cx);
        self.tab_index(0).focus_visible(|style| style.shadow(ring))
    }
}

impl<T: StatefulInteractiveElement> Reachable for T {}

/// Lets the arrow keys walk through the rows of an open menu and keeps the one they are on in
/// sight. Make a new one each time a menu opens.
pub struct Walk {
    pub panel: FocusHandle,
    pub scroll: ScrollHandle,
    rows: RefCell<Vec<FocusHandle>>,
    count: Cell<usize>,
    chosen: Cell<Option<usize>>,
    columns: Cell<usize>,
    has_shown_chosen: Cell<bool>,
}

impl Walk {
    pub fn new(cx: &App) -> Walk {
        Walk {
            panel: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rows: RefCell::default(),
            count: Cell::new(0),
            chosen: Cell::new(None),
            columns: Cell::new(1),
            has_shown_chosen: Cell::new(false),
        }
    }

    /// Call before building the rows, each time they are built.
    pub fn begin(&self, columns: usize) {
        self.count.set(0);
        self.chosen.set(None);
        self.columns.set(columns);
    }

    /// Adds a row, which is child number `child` of the list that scrolls.
    pub fn row(
        &self,
        child: usize,
        is_chosen: bool,
        row: Stateful<Div>,
        window: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let index = self.count.replace(self.count.get() + 1);
        let mut rows = self.rows.borrow_mut();
        if rows.len() == index {
            rows.push(cx.focus_handle());
        }
        let focus = &rows[index];
        if focus.is_focused(window) && window.last_input_was_keyboard() {
            self.scroll.scroll_to_item(child);
        }
        if is_chosen {
            self.chosen.set(Some(index));
            if !self.has_shown_chosen.replace(true) {
                self.scroll.scroll_to_item(child);
            }
        }
        let ring = ring(cx);
        row.track_focus(focus)
            .focus_visible(|style| style.shadow(ring))
    }

    /// True when the key moved the focus.
    pub fn key(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        let count = self.count.get() as isize;
        if count == 0 || event.keystroke.modifiers.modified() {
            return false;
        }
        let columns = self.columns.get() as isize;
        let step = match event.keystroke.key.as_str() {
            "down" => columns,
            "up" => -columns,
            "right" if columns > 1 => 1,
            "left" if columns > 1 => -1,
            _ => return false,
        };
        let rows = self.rows.borrow();
        let current = rows.iter().position(|row| row.is_focused(window));
        let next = match current {
            Some(current) if columns == 1 => (current as isize + step).rem_euclid(count),
            Some(current) => {
                let next = current as isize + step;
                if (0..count).contains(&next) {
                    next
                } else {
                    current as isize
                }
            }
            None if step > 0 => self.chosen.get().unwrap_or(0) as isize,
            None => count - 1,
        };
        window.focus(&rows[next as usize], cx);
        true
    }

    /// Goes to the next control like Tab does elsewhere, but stays inside of the menu.
    pub fn tab(&self, is_forward: bool, window: &mut Window, cx: &mut App) {
        if is_forward {
            window.focus_next(cx);
            if !self.has_focus(window, cx) {
                window.focus(&self.panel, cx);
                window.focus_next(cx);
            }
            return;
        }
        window.focus_prev(cx);
        if !self.has_focus(window, cx) {
            // A menu is drawn last, so its last control is the last one of the window.
            window.blur(cx);
            window.focus_prev(cx);
        }
    }

    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        !self.panel.is_focused(window) && self.panel.contains_focused(window, cx)
    }
}
