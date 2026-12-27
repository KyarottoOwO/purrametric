use gpui::{prelude::*, *};

use crate::theme::palette;

pub const GUTTER: f32 = 46.0;

/// The part of the signal's way that is next to one module.
#[derive(Clone, Copy)]
pub struct Wire {
    /// Whether the sound goes through this module or around it.
    pub is_through: bool,
    pub is_first: bool,
    pub is_last: bool,
    /// Whether anything is processed at all.
    pub is_live: bool,
}

const MIDDLE: f32 = 23.0;
const DETOUR: f32 = 11.0;
const NODE_Y: f32 = 28.0;
const BEND: f32 = 10.0;

pub fn wire(wire: Wire, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let color = if wire.is_live {
        p.accent
    } else {
        p.strong_line
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let bottom = bounds.size.height.as_f32();
            if wire.is_through {
                let from = if wire.is_first { NODE_Y } else { 0.0 };
                let to = if wire.is_last { NODE_Y } else { bottom };
                let line = Bounds::from_corners(at(MIDDLE - 1.0, from), at(MIDDLE + 1.0, to));
                window.paint_quad(fill(line, color));
                let node = Bounds::centered_at(at(MIDDLE, NODE_Y), size(px(12.0), px(12.0)));
                window.paint_quad(fill(node, color).corner_radii(px(6.0)));
                return;
            }
            let mut line = PathBuilder::stroke(px(2.0));
            line.move_to(at(MIDDLE, 0.0));
            line.line_to(at(MIDDLE, NODE_Y - 2.0 * BEND));
            line.cubic_bezier_to(
                at(DETOUR, NODE_Y),
                at(MIDDLE, NODE_Y - BEND),
                at(DETOUR, NODE_Y - BEND),
            );
            line.cubic_bezier_to(
                at(MIDDLE, NODE_Y + 2.0 * BEND),
                at(DETOUR, NODE_Y + BEND),
                at(MIDDLE, NODE_Y + BEND),
            );
            line.line_to(at(MIDDLE, bottom));
            if let Ok(path) = line.build() {
                window.paint_path(path, color);
            }
            let node = Bounds::centered_at(at(MIDDLE + 3.0, NODE_Y), size(px(11.0), px(11.0)));
            window.paint_quad(quad(
                node,
                px(5.5),
                p.background,
                px(1.6),
                p.faint,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .bottom_0()
    .w(px(GUTTER))
}

/// A piece of plain wire between modules.
pub fn bar(is_live: bool, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(MIDDLE - 1.0))
        .w(px(2.0))
        .bg(if is_live { p.accent } else { p.strong_line })
}
