//! Noise suppression, pitch and the equalizer.

use chain::{Band, Chain, FilterKind, MAX_BANDS, NoiseMethod, Side, Slope};
use gpui::{prelude::*, *};

use super::{Menu, Rack, SIDE};
use crate::theme::palette;
use crate::ui::part::{kept, kept_whole};
use crate::ui::pickers::{self, Choice};
use crate::ui::widgets::*;
use crate::ui::wire::{GUTTER, Wire, wire};

const NOISE: f32 = 106.0;
pub(super) const PITCH: f32 = 56.0;
const HEAD: f32 = 44.0;
const BAND_ROW: f32 = 38.0;

impl Rack {
    pub(super) fn noise(&self) -> impl IntoElement {
        div()
            .relative()
            .flex_none()
            .child(kept(&self.parts.noise, NOISE))
            .child(
                div()
                    .absolute()
                    .left(px(GUTTER))
                    .top(px(HEAD))
                    .h(px(50.0))
                    .flex()
                    .items_center()
                    .child(self.waves.clone()),
            )
    }

    pub(super) fn noise_module(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let chain = self.studio.read(cx).chain();
        let content = div()
            .child(
                self.header()
                    .child(self.title("Noise suppression"))
                    .child(self.method_buttons(chain.noise.method, cx))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(format!("{:.0}%", chain.noise.strength * 100.0)),
                    )
                    .child(toggle(
                        "noise on",
                        "Noise suppression",
                        chain.noise.enabled,
                        cx,
                        cx.processor(|this, is_on, _, cx| {
                            this.edit(cx, |chain| chain.noise.enabled = is_on);
                        }),
                    )),
            )
            .child(
                div().flex().items_center().justify_end().h(px(50.0)).child(
                    div()
                        .w(relative(0.32))
                        .max_w(px(260.0))
                        .h(px(24.0))
                        .child(self.strength.clone()),
                ),
            );
        let path = Wire {
            is_through: chain.noise.enabled,
            is_first: false,
            is_last: false,
            is_live: self.is_live(cx),
        };
        self.module("noise module", path, content, cx)
            .into_any_element()
    }

    pub(super) fn pitch_module(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let chain = self.studio.read(cx).chain();
        let content = self
            .header()
            .child(self.title("Pitch"))
            .child(div().text_color(p.faint).child("Adds about 20 ms of delay"))
            .child(div().flex_1())
            .child(div().w(px(80.0)).child(self.semitones.clone()))
            .child(toggle(
                "pitch on",
                "Pitch",
                chain.pitch.enabled,
                cx,
                cx.processor(|this, is_on, _, cx| {
                    this.edit(cx, |chain| chain.pitch.enabled = is_on);
                }),
            ));
        let path = Wire {
            is_through: chain.pitch.enabled,
            is_first: false,
            is_last: false,
            is_live: self.is_live(cx),
        };
        self.module("pitch module", path, content, cx)
            .into_any_element()
    }

    fn method_buttons(&self, chosen: NoiseMethod, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let buttons = NoiseMethod::ALL.map(|method| {
            let is_chosen = method == chosen;
            let about = match method {
                NoiseMethod::Clear => "Keeps your voice whole. Adds about 60 ms of delay",
                NoiseMethod::Light => {
                    "Uses less of the processor and adds about 20 ms, but can swallow quiet words"
                }
            };
            button(method.name(), Look::Plain, cx)
                .px(px(9.0))
                .h(px(24.0))
                .rounded(px(5.0))
                .role(Role::RadioButton)
                .aria_label(format!("{} noise suppression", method.name()))
                .aria_selected(is_chosen)
                .tooltip(tip(about))
                .when(is_chosen, |button| button.bg(p.hover).text_color(p.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |chain| chain.noise.method = method);
                }))
                .child(method.name())
        });
        div().flex().gap(px(2.0)).ml(px(4.0)).children(buttons)
    }

    pub(super) fn equalizer(&self, chain: &Chain, cx: &mut Context<Self>) -> impl IntoElement {
        let has_sliders = self.studio.read(cx).settings.show_sliders;
        let layer = || div().absolute().inset_0();
        let plot = if has_sliders {
            layer().child(kept_whole(&self.faders))
        } else {
            layer()
                .child(layer().child(self.spectrum.clone()))
                .child(layer().child(kept_whole(&self.graph)))
        };
        let path = Wire {
            is_through: chain.eq.enabled,
            is_first: false,
            is_last: false,
            is_live: self.is_live(cx),
        };
        div()
            .id("eq module")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(328.0))
            .pb(px(12.0))
            .border_t_1()
            .border_color(palette(cx).line)
            .child(wire(path, cx))
            .child(kept(&self.parts.eq_head, HEAD))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .mt(px(6.0))
                    .ml(px(GUTTER))
                    .mr(px(SIDE))
                    .child(plot),
            )
            .child(kept(&self.parts.band_row, BAND_ROW))
    }

    pub(super) fn eq_head(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let chain = self.studio.read(cx).chain();
        let count = match chain.eq.bands.len() {
            0 => "Flat".to_owned(),
            1 => "1 band".to_owned(),
            count => format!("{count} bands"),
        };
        let is_full = chain.eq.bands.len() >= MAX_BANDS;
        let views = div()
            .flex()
            .gap(px(1.0))
            .p(px(2.0))
            .rounded(px(7.0))
            .bg(p.panel)
            .child(self.view_button("curve", "Curve", false, cx))
            .child(self.view_button("sliders", "Sliders", true, cx));
        self.header()
            .w_full()
            .mt(px(12.0))
            .pl(px(GUTTER))
            .pr(px(SIDE))
            .child(self.title("Equalizer"))
            .child(div().text_color(p.faint).child(count))
            .child(div().flex_1())
            .child(views)
            .child(
                button("add band", Look::Plain, cx)
                    .when(is_full, |button| {
                        button
                            .opacity(0.5)
                            .tooltip(tip(format!("{MAX_BANDS} bands is as many as there can be")))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.graph.update(cx, |graph, cx| graph.add_somewhere(cx));
                    }))
                    .child(icon("plus", 15.0, p.muted))
                    .child("Band"),
            )
            .child(toggle(
                "eq on",
                "Equalizer",
                chain.eq.enabled,
                cx,
                cx.processor(|this, is_on, _, cx| {
                    this.edit(cx, |chain| chain.eq.enabled = is_on);
                }),
            ))
            .into_any_element()
    }

    fn view_button(
        &self,
        name: &'static str,
        label: &'static str,
        is_sliders: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let is_chosen = is_sliders == self.studio.read(cx).settings.show_sliders;
        button(name, Look::Plain, cx)
            .justify_center()
            .px_0()
            .w(px(30.0))
            .h(px(24.0))
            .rounded(px(5.0))
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_selected(is_chosen)
            .tooltip(tip(label))
            .when(is_chosen, |button| button.bg(p.hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_sliders {
                    (this.faders).update(cx, |faders, cx| faders.fill_if_empty(cx));
                }
                this.studio.update(cx, |studio, cx| {
                    studio.change_settings(cx, |settings| settings.show_sliders = is_sliders);
                });
            }))
            .child(icon(name, 15.0, if is_chosen { p.text } else { p.faint }))
    }

    pub(super) fn band_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let row = div()
            .flex()
            .size_full()
            .items_center()
            .gap(px(6.0))
            .pt(px(8.0))
            .pl(px(GUTTER))
            .pr(px(SIDE));
        let selected = self.graph.read(cx).selected();
        let Some(band) = self.studio.read(cx).eq().bands.get(selected).copied() else {
            return row
                .text_color(p.faint)
                .child("Double-click the graph to add a band, or pick a preset.")
                .into_any_element();
        };
        let band_menu = self.popover_of(Menu::Bands, Hang::Left, window, cx, |this, _, cx| {
            let pick = this.pick(cx, |this, index, window, cx| {
                this.graph.update(cx, |graph, cx| graph.select(index, cx));
                this.close_menu(window, cx);
                this.focus_graph(window, cx);
            });
            let bands = this.studio.read(cx).eq().bands;
            pickers::band_list(&bands, selected, &this.walk, pick, window, cx).into_any_element()
        });
        let kind_menu = self.popover_of(Menu::Kinds, Hang::Left, window, cx, |this, _, cx| {
            let pick = this.pick(cx, |this, kind, window, cx| {
                this.edit_band(cx, |band| band.kind = kind);
                this.close_menu(window, cx);
            });
            let kinds = FilterKind::ALL.map(|kind| Choice {
                value: kind,
                name: kind.name().into(),
                icon: Some(pickers::kind_icon(kind)),
                is_chosen: kind == band.kind,
            });
            pickers::choices(180.0, kinds, &this.walk, pick, window, cx).into_any_element()
        });
        let slope_menu = self.popover_of(Menu::Slopes, Hang::Right, window, cx, |this, _, cx| {
            let pick = this.pick(cx, |this, slope, window, cx| {
                this.edit_band(cx, |band| band.slope = slope);
                this.close_menu(window, cx);
            });
            let slopes = Slope::ALL.map(|slope| Choice {
                value: slope,
                name: slope_name(slope),
                icon: None,
                is_chosen: slope == band.slope,
            });
            pickers::choices(150.0, slopes, &this.walk, pick, window, cx).into_any_element()
        });
        let point_menu = match self.menu {
            Some(Menu::Band(at)) => Some(self.point_menu(&band, at, window, cx)),
            _ => None,
        };
        let middle = if band.kind.has_gain() {
            div().w(px(80.0)).child(self.gain.clone())
        } else if band.kind.has_slope() {
            div()
                .relative()
                .child(
                    button("slope", Look::Raised, cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open(Menu::Slopes, window, cx);
                        }))
                        .child(slope_name(band.slope))
                        .child(chevron(cx)),
                )
                .children(slope_menu)
        } else {
            div()
        };
        row.child(
            div()
                .relative()
                .child(
                    button("band", Look::Raised, cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open(Menu::Bands, window, cx);
                        }))
                        .when(!band.enabled, |button| button.text_color(p.muted))
                        .child(if band.enabled {
                            format!("Band {}", selected + 1)
                        } else {
                            format!("Band {}, off", selected + 1)
                        })
                        .child(chevron(cx)),
                )
                .children(band_menu),
        )
        .child(
            div()
                .relative()
                .child(
                    button("kind", Look::Raised, cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open(Menu::Kinds, window, cx);
                        }))
                        .child(icon(pickers::kind_icon(band.kind), 15.0, p.text))
                        .child(band.kind.name())
                        .child(chevron(cx)),
                )
                .children(kind_menu),
        )
        .children(point_menu)
        .child(div().flex_1())
        .child(div().w(px(88.0)).child(self.freq.clone()))
        .child(middle)
        .child(div().w(px(72.0)).child(self.q.clone()))
        .child(
            icon_button("remove band", "trash", "Remove band", cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.graph.update(cx, |graph, cx| graph.remove_selected(cx));
                },
            )),
        )
        .into_any_element()
    }

    /// The menu of a right-clicked node.
    fn point_menu(
        &self,
        band: &Band,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Clone, Copy)]
        enum Do {
            OnOff,
            Flatten,
            Side(Side),
            Remove,
        }
        let pick = self.pick(cx, |this, what, window, cx| {
            match what {
                Do::OnOff => this.edit_band(cx, |band| band.enabled = !band.enabled),
                Do::Flatten => this.edit_band(cx, |band| band.gain = 0.0),
                Do::Side(side) => this.edit_band(cx, |band| band.side = side),
                Do::Remove => {
                    this.graph.update(cx, |graph, cx| graph.remove_selected(cx));
                }
            }
            this.close_menu(window, cx);
        });
        let on_off = if band.enabled { "Turn off" } else { "Turn on" };
        let mut options = vec![Choice::plain(Do::OnOff, on_off)];
        if band.kind.has_gain() {
            options.push(Choice::plain(Do::Flatten, "Set to 0 dB"));
        }
        for (side, name) in [
            (Side::Both, "Both channels"),
            (Side::Left, "Left only"),
            (Side::Right, "Right only"),
        ] {
            options.push(Choice {
                icon: (side == band.side).then_some("check"),
                ..Choice::plain(Do::Side(side), name)
            });
        }
        options.push(Choice {
            icon: Some("trash"),
            ..Choice::plain(Do::Remove, "Remove")
        });
        let list = pickers::choices(170.0, options, &self.walk, pick, window, cx);
        self.menu_at(at, list, window, cx)
    }
}

fn slope_name(slope: Slope) -> SharedString {
    format!("{} dB/oct", slope.db_per_octave()).into()
}
