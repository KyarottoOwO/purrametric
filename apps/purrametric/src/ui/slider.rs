use gpui::{prelude::*, *};

use crate::theme::palette;
use crate::ui::drag::{Drag, DragPhase, DragTarget, track};

/// The value changed by hand, from 0 to 1.
pub struct Slid(pub f32);

/// A horizontal slider from 0 to 1. Double-click puts it back to its usual value.
pub struct Slider {
    value: f32,
    usual: f32,
    is_dragging: bool,
    pub is_dimmed: bool,
}

impl EventEmitter<Slid> for Slider {}

impl Slider {
    pub fn new(value: f32, usual: f32) -> Slider {
        Slider {
            value,
            usual,
            is_dragging: false,
            is_dimmed: false,
        }
    }

    pub fn show(&mut self, value: f32, is_dimmed: bool, cx: &mut Context<Self>) {
        if self.value != value || self.is_dimmed != is_dimmed {
            self.value = value;
            self.is_dimmed = is_dimmed;
            cx.notify();
        }
    }

    fn change(&mut self, value: f32, cx: &mut Context<Self>) {
        let value = value.clamp(0.0, 1.0);
        if value != self.value {
            self.value = value;
            cx.emit(Slid(value));
            cx.notify();
        }
    }
}

impl DragTarget for Slider {
    fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    fn drag(&mut self, drag: Drag, _: &mut Window, cx: &mut Context<Self>) {
        self.is_dragging = drag.phase != DragPhase::End;
        if drag.phase == DragPhase::Start && drag.clicks == 2 {
            self.is_dragging = false;
            self.change(self.usual, cx);
            return;
        }
        let along = (drag.position.x - drag.bounds.left()) / drag.bounds.size.width;
        self.change((along * 100.0).round() / 100.0, cx);
    }
}

impl Render for Slider {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let p = palette(cx);
        let (value, is_dimmed) = (self.value, self.is_dimmed);
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let middle = bounds.center().y;
                let x = bounds.left() + bounds.size.width * value;
                let bar = |right: Pixels, color: Hsla| {
                    let area = Bounds::from_corners(
                        point(bounds.left(), middle - px(2.0)),
                        point(right, middle + px(2.0)),
                    );
                    fill(area, color).corner_radii(px(2.0))
                };
                window.paint_quad(bar(bounds.right(), p.strong_line));
                window.paint_quad(bar(x, if is_dimmed { p.faint } else { p.accent }));
                let around = Bounds::centered_at(point(x, middle), size(px(20.0), px(20.0)));
                window.paint_quad(fill(around, p.background).corner_radii(px(10.0)));
                let thumb = Bounds::centered_at(point(x, middle), size(px(14.0), px(14.0)));
                let thumb_color = if is_dimmed { p.muted } else { p.text };
                window.paint_quad(fill(thumb, thumb_color).corner_radii(px(7.0)));
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                track(&view, &hitbox, window);
            },
        )
        .size_full()
    }
}
