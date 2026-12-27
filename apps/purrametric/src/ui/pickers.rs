//! What the buttons of the main window open.

use chain::message::FoundPlugin;
use chain::{Band, Flow};
use devices::Kind;
use gpui::{prelude::*, *};

use crate::studio::Studio;
use crate::theme::palette;
use crate::ui::graph::thumbnail;
use crate::ui::keyboard::{Walk, ring};
use crate::ui::widgets::{icon, icon_button, is_cut_off, menu_row, tip};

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
    studio: &Studio,
    walk: &Walk,
    pick: Pick<String>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    let selected = studio.settings.selected.as_deref();
    walk.begin(1);
    let mut children = 0;
    let mut list = div()
        .id("devices")
        .w(px(360.0))
        .max_h(px(430.0))
        .overflow_y_scroll()
        .track_scroll(&walk.scroll)
        .p(px(6.0));
    if studio.devices.is_empty() {
        return list.child(
            div()
                .p(px(10.0))
                .text_color(p.muted)
                .child("Plug in a microphone or speakers and they show up here."),
        );
    }
    let groups = [
        (Flow::Recording, "Microphones"),
        (Flow::Playback, "Speakers and headphones"),
    ];
    for (flow, title) in groups {
        let mut group = studio
            .devices
            .iter()
            .filter(|device| device.flow == flow)
            .peekable();
        if group.peek().is_none() {
            continue;
        }
        list = list.child(heading(title, cx));
        children += 1;
        for device in group {
            let is_selected = selected == Some(device.id.as_str());
            let (id, pick) = (device.id.clone(), pick.clone());
            let row = menu_row(SharedString::from(device.id.clone()), is_selected, cx)
                .on_click(move |_, window, cx| pick(id.clone(), window, cx))
                .child(icon(device_icon(device.kind), 17.0, p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(device.name.clone()),
                )
                .when(studio.is_on(&device.id), |row| {
                    let color = if studio.is_working(&device.id) {
                        p.accent
                    } else {
                        p.warning
                    };
                    row.child(div().flex_none().size(px(7.0)).rounded_full().bg(color))
                });
            list = list.child(walk.row(children, is_selected, row, window, cx));
            children += 1;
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
pub fn preset_tiles(
    studio: &Studio,
    walk: &Walk,
    pick: Pick<String>,
    delete: Pick<String>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    const COLUMNS: u16 = 3;
    let p = palette(cx);
    let current = studio.current_preset().map(|(name, _)| name);
    walk.begin(COLUMNS.into());
    let tiles = studio
        .presets()
        .enumerate()
        .map(|(index, (preset, is_own))| {
            let is_current = current == Some(preset.name.as_str());
            let (background, color) = if is_current {
                (p.accent, p.on_accent)
            } else {
                (p.raised, p.muted)
            };
            let name = SharedString::from(preset.name.clone());
            let (picked, deleted) = (preset.name.clone(), preset.name.clone());
            let (pick, delete) = (pick.clone(), delete.clone());
            let tile = div()
                .id(index)
                .group("tile")
                .relative()
                .role(Role::Button)
                .aria_label(name.clone())
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(8.0))
                .h(px(94.0))
                .px(px(11.0))
                .py(px(10.0))
                .rounded(px(9.0))
                .cursor_pointer()
                .when(is_cut_off(&name, 16), |tile| {
                    tile.tooltip(tip(name.clone()))
                })
                .bg(background)
                .when(!is_current, |tile| tile.hover(|tile| tile.bg(p.hover)))
                .when(is_current, |tile| {
                    tile.text_color(p.on_accent)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .on_click(move |_, window, cx| pick(picked.clone(), window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(thumbnail(&preset.eq.bands, color, 2.0)),
                )
                .child(div().text_size(px(12.0)).truncate().child(name))
                .when(is_own, |tile| {
                    tile.child(
                        icon_button("delete", "trash", "Delete", cx)
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .size(px(24.0))
                            .bg(p.panel)
                            .opacity(0.0)
                            .group_hover("tile", |button| button.opacity(1.0))
                            .focus_visible(|button| button.opacity(1.0).shadow(ring(cx)))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                delete(deleted.clone(), window, cx);
                            }),
                    )
                });
            walk.row(index, is_current, tile, window, cx)
        });
    div()
        .id("presets")
        .grid()
        .grid_cols(COLUMNS)
        .gap(px(8.0))
        .max_h(px(372.0))
        .overflow_y_scroll()
        .track_scroll(&walk.scroll)
        .children(tiles)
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

/// "2900 Hz" and "12.5 kHz".
pub fn long_hz(hz: f32) -> String {
    if hz < 10_000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.1} kHz", hz / 1000.0)
    }
}

pub fn band_list(
    bands: &[Band],
    selected: usize,
    walk: &Walk,
    pick: Pick<usize>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let p = palette(cx);
    walk.begin(1);
    let rows = bands.iter().enumerate().map(|(index, band)| {
        let pick = pick.clone();
        let row = menu_row(index, index == selected, cx)
            .on_click(move |_, window, cx| pick(index, window, cx))
            .when(!band.enabled, |row| row.text_color(p.faint))
            .child(div().w(px(16.0)).child((index + 1).to_string()))
            .child(icon(kind_icon(band.kind), 16.0, p.muted))
            .child(div().flex_1().child(band.kind.name()))
            .child(div().text_color(p.faint).child(long_hz(band.freq)));
        walk.row(index, index == selected, row, window, cx)
    });
    div()
        .id("bands")
        .w(px(250.0))
        .max_h(px(360.0))
        .overflow_y_scroll()
        .track_scroll(&walk.scroll)
        .p(px(6.0))
        .children(rows)
}

/// One row of a small menu.
pub struct Choice<T> {
    pub value: T,
    pub name: SharedString,
    pub icon: Option<&'static str>,
    pub is_chosen: bool,
}

impl<T> Choice<T> {
    pub fn plain(value: T, name: &'static str) -> Choice<T> {
        Choice {
            value,
            name: name.into(),
            icon: None,
            is_chosen: false,
        }
    }
}

pub fn choices<T: Copy + 'static>(
    width: f32,
    choices: impl IntoIterator<Item = Choice<T>>,
    walk: &Walk,
    pick: Pick<T>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    walk.begin(1);
    let choices = choices.into_iter().collect::<Vec<_>>();
    let has_icons = choices.iter().any(|choice| choice.icon.is_some());
    let rows = choices.into_iter().enumerate().map(|(index, choice)| {
        let (pick, value) = (pick.clone(), choice.value);
        let row = menu_row(index, choice.is_chosen, cx)
            .on_click(move |_, window, cx| pick(value, window, cx))
            .when(has_icons, |row| {
                let symbol = choice.icon.map(|name| icon(name, 16.0, p.muted));
                row.child(div().flex_none().w(px(16.0)).children(symbol))
            })
            .child(choice.name);
        walk.row(index, choice.is_chosen, row, window, cx)
    });
    (div().w(px(width)).p(px(6.0)))
        .children(rows)
        .into_any_element()
}

/// The plugins on this PC that match what was typed.
pub fn matching<'a>(
    plugins: &'a [FoundPlugin],
    search: &str,
) -> impl Iterator<Item = &'a FoundPlugin> {
    let search = search.trim().to_lowercase();
    plugins.iter().filter(move |plugin| {
        plugin.name.to_lowercase().contains(&search)
            || plugin.vendor.to_lowercase().contains(&search)
    })
}

pub fn plugin_rows(
    plugins: &[FoundPlugin],
    search: &str,
    walk: &Walk,
    pick: Pick<FoundPlugin>,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let p = palette(cx);
    walk.begin(1);
    (matching(plugins, search).enumerate())
        .map(|(index, plugin)| {
            let (picked, pick) = (plugin.clone(), pick.clone());
            let row = menu_row(index, false, cx)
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
                .child(
                    div()
                        .flex_none()
                        .text_color(p.faint)
                        .child(plugin.format.name()),
                );
            walk.row(index, false, row, window, cx).into_any_element()
        })
        .collect()
}
