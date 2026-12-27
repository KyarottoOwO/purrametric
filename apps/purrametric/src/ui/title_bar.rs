use gpui::{prelude::*, *};

use crate::theme::palette;
use crate::ui::widgets::{icon, icon_button};

pub const HEIGHT: f32 = 40.0;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub enum Title {
    App,
    /// A page over the main one, with a way back.
    Page {
        name: &'static str,
        back: OnClick,
    },
}

/// The window's own title bar. `extra` goes in front of the minimize button.
pub fn title_bar(
    title: Title,
    extra: impl IntoElement,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let text_color = if window.is_window_active() {
        p.text
    } else {
        p.muted
    };
    let maximize = if window.is_maximized() {
        "restore"
    } else {
        "maximize"
    };
    let area = div()
        .id("drag the window")
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .flex_1()
        .items_center()
        .gap(px(9.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_color);
    let (back, area) = match title {
        Title::App => (
            None,
            area.pl(px(14.0))
                .child(icon("logo", 18.0, p.accent))
                .child("Purrametric"),
        ),
        Title::Page { name, back } => {
            let back = icon_button("back", "left", "Back", cx).on_click(back);
            (Some(div().pl(px(6.0)).child(back)), area.child(name))
        }
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(HEIGHT))
        .w_full()
        .children(back)
        .child(area.h_full())
        .child(div().flex().items_center().child(extra))
        .child(caption_button(
            WindowControlArea::Min,
            "minimize",
            p.hover,
            cx,
        ))
        .child(caption_button(
            WindowControlArea::Max,
            maximize,
            p.hover,
            cx,
        ))
        .child(caption_button(WindowControlArea::Close, "close", p.bad, cx))
}

/// Windows itself reacts to these areas, which also brings its Snap menu.
fn caption_button(
    area: WindowControlArea,
    icon_name: &'static str,
    under_mouse: Hsla,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    div()
        .id(icon_name)
        .window_control_area(area)
        .flex()
        .items_center()
        .justify_center()
        .w(px(46.0))
        .h_full()
        .hover(move |button| button.bg(under_mouse))
        .child(icon(icon_name, 16.0, p.muted))
}
