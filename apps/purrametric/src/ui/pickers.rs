//! What the buttons of the main window open.

use chain::message::FoundPlugin;
use chain::{Band, Flow, Preset};
use devices::{Device, Kind};
use gpui::{prelude::*, *};

use crate::theme::palette;
use crate::ui::graph::thumbnail;
use crate::ui::widgets::{icon, menu_row};

pub type Pick<T> = std::rc::Rc<dyn Fn(T, &mut Window, &mut App)>;

pub fn device_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Microphone => "microphone",
        Kind::Line => "line",
        Kind::Speakers => "speakers",
        Kind::Headphones => "headphones",
        Kind::Screen => "screen",
    }
}

pub fn device_list(
    devices: &[Device],
    selected: Option<&str>,
    is_on: impl Fn(&str) -> bool,
    pick: Pick<String>,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let mut list = div()
        .id("devices")
        .w(px(360.0))
        .max_h(px(430.0))
        .overflow_y_scroll()
        .p(px(6.0));
    let groups = [
        (Flow::Recording, "Microphones"),
        (Flow::Playback, "Speakers and headphones"),
    ];
    for (flow, title) in groups {
        let mut group = devices
            .iter()
            .filter(|device| device.flow == flow)
            .peekable();
        if group.peek().is_none() {
            continue;
        }
        list = list.child(heading(title, cx));
        for device in group {
            let is_selected = selected == Some(device.id.as_str());
            let (id, pick) = (device.id.clone(), pick.clone());
            list = list.child(
                menu_row(SharedString::from(device.id.clone()), is_selected, cx)
                    .on_click(move |_, window, cx| pick(id.clone(), window, cx))
                    .child(icon(device_icon(device.kind), 17.0, p.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(device.name.clone()),
                    )
                    .when(is_on(&device.id), |row| {
                        row.child(div().size(px(7.0)).rounded_full().bg(p.accent))
                    }),
            );
        }
    }
    list
}

pub fn heading(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .px(px(10.0))
        .pt(px(10.0))
        .pb(px(5.0))
        .text_size(px(12.0))
        .text_color(palette(cx).faint)
        .child(text)
}

/// Presets as tiles with their curve. Own ones can be deleted.
pub fn preset_tiles<'a>(
    presets: impl Iterator<Item = (&'a Preset, bool)>,
    current: Option<&str>,
    pick: Pick<String>,
    delete: Pick<String>,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let mut tiles = div()
        .id("presets")
        .grid()
        .grid_cols(3)
        .gap(px(8.0))
        .max_h(px(372.0))
        .overflow_y_scroll();
    for (preset, is_own) in presets {
        let is_current = current == Some(preset.name.as_str());
        let (background, color) = if is_current {
            (p.accent, p.on_accent)
        } else {
            (p.raised, p.muted)
        };
        let name = SharedString::from(preset.name.clone());
        let (picked, deleted) = (preset.name.clone(), preset.name.clone());
        let (pick, delete) = (pick.clone(), delete.clone());
        tiles = tiles.child(
            div()
                .id(name.clone())
                .group("tile")
                .relative()
                .role(Role::Button)
                .aria_label(name.clone())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .h(px(94.0))
                .px(px(11.0))
                .py(px(10.0))
                .rounded(px(9.0))
                .cursor_pointer()
                .bg(background)
                .when(!is_current, |tile| tile.hover(|tile| tile.bg(p.hover)))
                .when(is_current, |tile| {
                    tile.text_color(p.on_accent)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .on_click(move |_, window, cx| pick(picked.clone(), window, cx))
                .child(div().flex_1().min_h_0().child(thumbnail(
                    preset.eq.bands.clone(),
                    color,
                    2.0,
                )))
                .child(div().text_size(px(12.0)).truncate().child(name))
                .when(is_own, |tile| {
                    tile.child(
                        div()
                            .id("delete")
                            .absolute()
                            .top(px(5.0))
                            .right(px(5.0))
                            .p(px(4.0))
                            .rounded(px(5.0))
                            .invisible()
                            .group_hover("tile", |button| button.visible())
                            .hover(|button| button.bg(p.panel))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                delete(deleted.clone(), window, cx);
                            })
                            .child(icon("trash", 14.0, color)),
                    )
                }),
        );
    }
    tiles
}

pub fn kind_icon(kind: chain::FilterKind) -> &'static str {
    use chain::FilterKind::*;
    match kind {
        LowCut => "low-cut",
        LowShelf => "low-shelf",
        Bell => "bell",
        HighShelf => "high-shelf",
        HighCut => "high-cut",
        Notch => "notch",
        BandPass => "band-pass",
    }
}

/// "2,900 Hz" and "12.5 kHz".
pub fn long_hz(hz: f32) -> String {
    if hz < 10_000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.1} kHz", hz / 1000.0)
    }
}

pub fn band_list(bands: &[Band], selected: usize, pick: Pick<usize>, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let rows = bands.iter().enumerate().map(|(index, band)| {
        let pick = pick.clone();
        menu_row(index, index == selected, cx)
            .on_click(move |_, window, cx| pick(index, window, cx))
            .when(!band.enabled, |row| row.text_color(p.faint))
            .child(div().w(px(16.0)).child((index + 1).to_string()))
            .child(icon(kind_icon(band.kind), 16.0, p.muted))
            .child(div().flex_1().child(band.kind.name()))
            .child(div().text_color(p.faint).child(long_hz(band.freq)))
    });
    div()
        .id("bands")
        .w(px(250.0))
        .max_h(px(360.0))
        .overflow_y_scroll()
        .p(px(6.0))
        .children(rows)
}

/// Rows of names with an optional icon in front.
pub fn choices<T: Copy + PartialEq + 'static>(
    width: f32,
    options: impl IntoIterator<Item = (T, SharedString, Option<&'static str>)>,
    chosen: Option<T>,
    pick: Pick<T>,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let rows = options
        .into_iter()
        .enumerate()
        .map(|(index, (value, name, icon_name))| {
            let pick = pick.clone();
            menu_row(index, chosen == Some(value), cx)
                .on_click(move |_, window, cx| pick(value, window, cx))
                .children(icon_name.map(|name| icon(name, 16.0, p.muted)))
                .child(name)
        });
    div().w(px(width)).p(px(6.0)).children(rows)
}

/// The plugins on this PC that match what was typed.
pub fn plugin_rows(
    plugins: &[FoundPlugin],
    search: &str,
    pick: Pick<FoundPlugin>,
    cx: &App,
) -> Vec<AnyElement> {
    let p = palette(cx);
    let search = search.trim().to_lowercase();
    let is_match = |plugin: &&FoundPlugin| {
        search.is_empty()
            || plugin.name.to_lowercase().contains(&search)
            || plugin.vendor.to_lowercase().contains(&search)
    };
    (plugins.iter().filter(is_match).enumerate())
        .map(|(index, plugin)| {
            let (picked, pick) = (plugin.clone(), pick.clone());
            menu_row(index, false, cx)
                .on_click(move |_, window, cx| pick(picked.clone(), window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(plugin.name.clone()),
                )
                .child(
                    div()
                        .max_w(px(130.0))
                        .truncate()
                        .text_color(p.faint)
                        .child(plugin.vendor.clone()),
                )
                .child(div().text_color(p.faint).child(plugin.format.name()))
                .into_any_element()
        })
        .collect()
}
