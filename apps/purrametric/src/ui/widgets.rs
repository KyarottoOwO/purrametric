use std::rc::Rc;

use gpui::{prelude::*, *};

use crate::theme::palette;
use crate::ui::keyboard::{NextControl, PreviousControl, Reachable, Walk};

pub fn icon(name: &'static str, pixels: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(pixels))
        .flex_none()
        .text_color(color)
}

/// A switch. Its state is shown by whoever renders it; `on_change` gets the wanted one.
pub fn toggle(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    is_on: bool,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let (track, knob) = if is_on {
        (p.accent, p.on_accent)
    } else {
        (p.strong_line, p.muted)
    };
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(is_on.into())
        .reachable(cx)
        .flex_none()
        .cursor_pointer()
        .w(px(32.0))
        .h(px(18.0))
        .p(px(3.0))
        .rounded(px(9.0))
        .bg(track)
        .flex()
        .when(is_on, |track| track.justify_end())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_change(!is_on, window, cx);
        })
        .child(div().size(px(12.0)).rounded(px(6.0)).bg(knob))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Lies on the background until the mouse is over it.
    Plain,
    Raised,
    Accent,
}

/// The common shape of buttons and pickers. Add the content and an `on_click`.
pub fn button(id: impl Into<ElementId>, look: Look, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let button = div()
        .id(id)
        .role(Role::Button)
        .reachable(cx)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .whitespace_nowrap()
        .cursor_pointer();
    match look {
        Look::Plain => (button.text_color(p.muted)).hover(|b| b.bg(p.hover).text_color(p.text)),
        Look::Raised => button.bg(p.raised).hover(|b| b.bg(p.hover)),
        Look::Accent => button
            .bg(p.accent)
            .text_color(p.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|b| b.opacity(0.88)),
    }
}

/// A square button that only has an icon, so it needs a name for the tooltip and screen readers.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    name: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    button(id, Look::Plain, cx)
        .w(px(30.0))
        .px_0()
        .justify_center()
        .aria_label(name)
        .tooltip(tip(name))
        .child(icon(icon_name, 16.0, p.muted))
}

/// The little arrow that says a button opens something.
pub fn chevron(cx: &App) -> Svg {
    icon("down", 13.0, palette(cx).faint)
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .font_family(crate::theme::FONT)
            .text_size(px(12.0))
            .text_color(p.text)
            .bg(p.raised)
            .border_1()
            .border_color(p.strong_line)
            .rounded(px(6.0))
            .max_w(px(300.0))
            .px(px(9.0))
            .py(px(5.0))
            .child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// Whether a text surely doesn't fit where there is room for about `room` letters, so it takes a
/// tooltip to read all of it.
pub fn is_cut_off(text: &str, room: usize) -> bool {
    text.chars().nth(room).is_some()
}

/// Which corner of its button a popover hangs from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hang {
    Left,
    Right,
}

/// Shows `content` under the button it is a child of, above everything else. A click anywhere
/// outside of it calls `on_close` and does nothing more.
pub fn popover(
    hang: Hang,
    content: impl IntoElement,
    walk: &Rc<Walk>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (anchor, place) = match hang {
        Hang::Left => (Anchor::TopLeft, div().absolute().left_0().bottom(px(-6.0))),
        Hang::Right => (
            Anchor::TopRight,
            div().absolute().right_0().bottom(px(-6.0)),
        ),
    };
    place.children(floating(
        anchored().anchor(anchor),
        content,
        walk,
        window,
        cx,
        on_close,
    ))
}

/// The same, but at a place in the window, for right-clicks.
pub fn popover_at(
    at: Point<Pixels>,
    content: impl IntoElement,
    walk: &Rc<Walk>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div().absolute().children(floating(
        anchored().position(at),
        content,
        walk,
        window,
        cx,
        on_close,
    ))
}

fn floating(
    place: Anchored,
    content: impl IntoElement,
    walk: &Rc<Walk>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> [Deferred; 2] {
    let p = palette(cx);
    let backdrop = div()
        .w(window.viewport_size().width)
        .h(window.viewport_size().height)
        .occlude()
        .on_any_mouse_down(move |_, window, cx| {
            cx.stop_propagation();
            on_close(window, cx);
        });
    let (keys, next, previous) = (walk.clone(), walk.clone(), walk.clone());
    let panel = div()
        .occlude()
        .track_focus(&walk.panel)
        .on_key_down(move |event, window, cx| {
            if keys.key(event, window, cx) {
                cx.stop_propagation();
            }
        })
        .on_action(move |_: &NextControl, window, cx| next.tab(true, window, cx))
        .on_action(move |_: &PreviousControl, window, cx| previous.tab(false, window, cx))
        .bg(p.panel)
        .border_1()
        .border_color(p.strong_line)
        .rounded(px(10.0))
        .shadow_lg()
        .text_size(px(13.0))
        .text_color(p.text)
        .font_weight(FontWeight::NORMAL)
        .child(content);
    let place = place.snap_to_window_with_margin(px(8.0)).child(panel);
    [
        deferred(anchored().position(Point::default()).child(backdrop)).with_priority(1),
        deferred(place).with_priority(2),
    ]
}

/// A row of a menu or list.
pub fn menu_row(id: impl Into<ElementId>, is_chosen: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .role(Role::MenuItem)
        .aria_selected(is_chosen)
        .flex()
        .items_center()
        .gap(px(10.0))
        .h(px(34.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .when(is_chosen, |row| row.bg(p.soft_accent))
        .when(!is_chosen, |row| row.hover(|row| row.bg(p.hover)))
}

/// A level from 0 to 1, green, yellow and red like on a mixing desk.
pub fn meter(level: f32, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    const YELLOW_FROM: f32 = 0.7;
    const RED_FROM: f32 = 0.9;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let part = |from: f32, to: f32, color: Hsla| {
                let area = Bounds::from_corners(
                    point(bounds.left() + bounds.size.width * from, bounds.top()),
                    point(bounds.left() + bounds.size.width * to, bounds.bottom()),
                );
                fill(area, color).corner_radii(px(2.0))
            };
            window.paint_quad(part(0.0, 1.0, p.strong_line.opacity(0.6)));
            let color = match level {
                level if level > RED_FROM => p.bad,
                level if level > YELLOW_FROM => p.warning,
                _ => p.good,
            };
            if level > 0.0 {
                window.paint_quad(part(0.0, level.min(1.0), color));
            }
        },
    )
    .h(px(5.0))
    .w_full()
}
