//! The main window: a device's sound runs down a wire, through one module after the other.

use chain::filter::{MAX_FREQ, MAX_GAIN, MAX_Q, MIN_FREQ, MIN_Q};
use chain::message::{FoundPlugin, Routing};
use chain::{Band, Chain, FilterKind, Flow, Plugin, Side, Slope};
use gpui::{prelude::*, *};

use crate::actions;
use crate::hosts::PluginState;
use crate::library::Library;
use crate::monitor::Monitor;
use crate::studio::Studio;
use crate::theme::{FONT, palette};
use crate::ui::faders::Faders;
use crate::ui::graph::{Graph, GraphEvent, Spectrum};
use crate::ui::live::{OutputMeter, Waves};
use crate::ui::number::{Entered, NumberField, Scale};
use crate::ui::pickers::{self, Pick};
use crate::ui::settings::SettingsPage;
use crate::ui::slider::{Slid, Slider};
use crate::ui::text_input::{TextEvent, TextInput};
use crate::ui::title_bar::{Title, title_bar};
use crate::ui::widgets::*;
use crate::ui::wire::{GUTTER, Wire, wire};

pub const SIZE: Size<Pixels> = size(px(604.0), px(742.0));
pub const SMALLEST: Size<Pixels> = size(px(560.0), px(480.0));

const VIRTUAL_CABLE_SITE: &str = "https://vb-audio.com/Cable/";

/// What is open on top of the window.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Devices,
    Presets,
    Bands,
    Kinds,
    Slopes,
    Band(Point<Pixels>),
    Plugins,
    VirtualMic,
}

/// A plugin being dragged to another place in the chain.
struct DraggedPlugin {
    name: SharedString,
}

impl Render for DraggedPlugin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .font_family(FONT)
            .text_size(px(13.0))
            .text_color(p.text)
            .bg(p.raised)
            .border_1()
            .border_color(p.accent)
            .rounded(px(6.0))
            .px(px(11.0))
            .py(px(6.0))
            .child(self.name.clone())
    }
}

pub struct Rack {
    studio: Entity<Studio>,
    library: Entity<Library>,
    settings: Entity<SettingsPage>,
    graph: Entity<Graph>,
    spectrum: Entity<Spectrum>,
    faders: Entity<Faders>,
    waves: Entity<Waves>,
    output_meter: Entity<OutputMeter>,
    strength: Entity<Slider>,
    freq: Entity<NumberField>,
    gain: Entity<NumberField>,
    q: Entity<NumberField>,
    volume: Entity<NumberField>,
    preset_name: Entity<TextInput>,
    plugin_search: Entity<TextInput>,
    menu: Option<Menu>,
    is_naming_preset: bool,
    is_in_settings: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Rack {
    pub fn new(
        studio: Entity<Studio>,
        library: Entity<Library>,
        monitor: Entity<Monitor>,
        settings: Entity<SettingsPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Rack {
        let graph = cx.new(|cx| Graph::new(studio.clone(), cx));
        let spectrum = cx.new(|cx| Spectrum::new(monitor.clone(), true, cx));
        let faders = cx.new(|cx| Faders::new(studio.clone(), graph.clone(), cx));
        let strength = cx.new(|_| Slider::new(0.8, 0.8));
        let hz = Scale::Ratio { decimals: 0 };
        let db = Scale::Even {
            step: 0.1,
            decimals: 1,
        };
        let freq = cx.new(|cx| NumberField::new((MIN_FREQ, MAX_FREQ), hz, "Hz", cx));
        let gain = cx.new(|cx| NumberField::new((-MAX_GAIN, MAX_GAIN), db, "dB", cx).signed());
        let width = Scale::Ratio { decimals: 2 };
        let q = cx.new(|cx| NumberField::new((MIN_Q, MAX_Q), width, "Q", cx));
        let volume = cx.new(|cx| NumberField::new((-MAX_GAIN, MAX_GAIN), db, "dB", cx).signed());
        let preset_name = cx.new(|cx| TextInput::new("Name", cx));
        let plugin_search = cx.new(|cx| TextInput::new("Search plugins", cx));
        monitor.update(cx, |monitor, cx| monitor.run(window, cx));

        let subscriptions = vec![
            cx.observe(&studio, |this: &mut Rack, _, cx| this.refresh(cx)),
            cx.observe(&library, |_, _, cx| cx.notify()),
            cx.subscribe(&graph, |this: &mut Rack, _, event: &GraphEvent, cx| {
                if let GraphEvent::Menu(position) = event {
                    this.menu = Some(Menu::Band(*position));
                }
                this.refresh(cx);
            }),
            cx.subscribe(&strength, |this: &mut Rack, _, slid: &Slid, cx| {
                this.edit(cx, |chain| chain.noise.strength = slid.0);
            }),
            cx.subscribe(&freq, |this: &mut Rack, _, entered: &Entered, cx| {
                this.edit_band(cx, |band| band.freq = entered.0);
            }),
            cx.subscribe(&gain, |this: &mut Rack, _, entered: &Entered, cx| {
                this.edit_band(cx, |band| band.gain = entered.0);
            }),
            cx.subscribe(&q, |this: &mut Rack, _, entered: &Entered, cx| {
                this.edit_band(cx, |band| band.q = entered.0);
            }),
            cx.subscribe(&volume, |this: &mut Rack, _, entered: &Entered, cx| {
                this.edit(cx, |chain| {
                    chain.eq.auto_preamp = false;
                    chain.eq.preamp = entered.0;
                });
            }),
            cx.subscribe(&preset_name, |this: &mut Rack, _, event: &TextEvent, cx| {
                match event {
                    TextEvent::Accepted => this.save_preset(cx),
                    TextEvent::Cancelled => this.is_naming_preset = false,
                    TextEvent::Changed => {}
                }
                cx.notify();
            }),
            cx.subscribe(
                &plugin_search,
                |this: &mut Rack, _, event: &TextEvent, cx| {
                    if matches!(event, TextEvent::Cancelled) {
                        this.menu = None;
                    }
                    cx.notify();
                },
            ),
        ];
        let waves = cx.new(|cx| Waves::new(monitor.clone(), cx));
        let output_meter = cx.new(|cx| OutputMeter::new(monitor, cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut rack = Rack {
            studio,
            library,
            settings,
            graph,
            spectrum,
            faders,
            waves,
            output_meter,
            strength,
            freq,
            gain,
            q,
            volume,
            preset_name,
            plugin_search,
            menu: None,
            is_naming_preset: false,
            is_in_settings: false,
            focus,
            _subscriptions: subscriptions,
        };
        rack.refresh(cx);
        rack
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Chain)) {
        self.studio.update(cx, |studio, cx| studio.edit(cx, change));
    }

    fn edit_band(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Band)) {
        (self.graph).update(cx, |graph, cx| graph.edit_selected(cx, change));
    }

    /// Brings the fields and sliders in line with the chain.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let chain = self.studio.read(cx).chain();
        let is_noise_off = !(chain.enabled && chain.noise.enabled);
        self.strength.update(cx, |slider, cx| {
            slider.show(chain.noise.strength, is_noise_off, cx);
        });
        if let Some(band) = self.graph.read(cx).selected_band(cx) {
            self.freq.update(cx, |field, cx| field.show(band.freq, cx));
            self.gain.update(cx, |field, cx| field.show(band.gain, cx));
            self.q.update(cx, |field, cx| field.show(band.q, cx));
        }
        let volume = chain.eq.effective_preamp(48_000.0);
        (self.volume).update(cx, |field, cx| field.show(volume, cx));
        cx.notify();
    }

    fn open(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = Some(menu);
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.is_naming_preset = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn pick<T: 'static>(
        &self,
        cx: &Context<Self>,
        picked: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> Pick<T> {
        let this = cx.weak_entity();
        std::rc::Rc::new(move |value, window, cx| {
            let _ = this.update(cx, |this, cx| {
                picked(this, value, window, cx);
                cx.notify();
            });
        })
    }

    /// The popover of `menu`, if it is the open one.
    fn popover_of(
        &self,
        menu: Menu,
        hang: Hang,
        window: &Window,
        cx: &mut Context<Self>,
        content: impl FnOnce(&Self, &mut Context<Self>) -> AnyElement,
    ) -> Option<AnyElement> {
        if self.menu != Some(menu) {
            return None;
        }
        let content = content(self, cx);
        let this = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close_menu(window, cx));
        };
        Some(popover(hang, content, window, cx, close).into_any_element())
    }

    fn save_preset(&mut self, cx: &mut Context<Self>) {
        let name = self.preset_name.read(cx).text().to_owned();
        if !name.trim().is_empty() {
            (self.studio).update(cx, |studio, cx| studio.save_as_preset(&name, cx));
            self.is_naming_preset = false;
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "escape" if self.menu.is_some() => self.close_menu(window, cx),
            "escape" if self.is_in_settings => self.is_in_settings = false,
            "z" if keystroke.modifiers.control && keystroke.modifiers.shift => {
                self.studio.update(cx, |studio, cx| studio.redo(cx));
            }
            "z" if keystroke.modifiers.control => {
                self.studio.update(cx, |studio, cx| studio.undo(cx));
            }
            "y" if keystroke.modifiers.control => {
                self.studio.update(cx, |studio, cx| studio.redo(cx));
            }
            _ if self.focus.is_focused(window) && !self.is_in_settings => {
                if !self.graph.update(cx, |graph, cx| graph.key(event, cx)) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn toggle_device(&mut self, is_on: bool, cx: &mut Context<Self>) {
        actions::turn_device(&self.studio, is_on, cx);
    }

    fn module(
        &self,
        name: &'static str,
        height: f32,
        path: Wire,
        content: impl IntoElement,
        cx: &App,
    ) -> Stateful<Div> {
        div()
            .id(name)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .min_h(px(height))
            .border_t_1()
            .border_color(palette(cx).line)
            .pl(px(GUTTER))
            .pr(px(18.0))
            .pt(px(12.0))
            .child(wire(path, cx))
            .child(content)
    }

    fn header(&self) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(32.0))
            .text_size(px(13.0))
    }

    fn title(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(14.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text.into())
    }

    fn device_module(
        &self,
        chain: &Chain,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let device = studio.selected();
        let (name, kind_icon) = match device {
            Some(device) => (device.name.clone(), pickers::device_icon(device.kind)),
            None => ("No sound devices".to_owned(), "speakers"),
        };
        let preset = match studio.current_preset() {
            Some((name, true)) => format!("{name}, edited"),
            Some((name, false)) => name.to_owned(),
            None if chain.eq.bands.is_empty() => "Presets".to_owned(),
            None => "Own sound".to_owned(),
        };
        let device_menu = self.popover_of(Menu::Devices, Hang::Left, window, cx, |this, cx| {
            let pick = this.pick(cx, |this, id: String, window, cx| {
                this.studio.update(cx, |studio, cx| studio.select(&id, cx));
                this.close_menu(window, cx);
            });
            let studio = this.studio.read(cx);
            let selected = studio.settings.selected.as_deref();
            let is_on = |id: &str| studio.chain_of(id).is_some_and(|chain| chain.enabled);
            pickers::device_list(&studio.devices, selected, is_on, pick, cx).into_any_element()
        });
        let preset_menu = self.popover_of(Menu::Presets, Hang::Right, window, cx, |this, cx| {
            this.preset_menu(cx).into_any_element()
        });
        let content = self
            .header()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        button("device", Look::Plain, cx)
                            .flex_shrink_1()
                            .min_w_0()
                            .ml(px(-10.0))
                            .px(px(10.0))
                            .text_color(p.text)
                            .on_click(cx.listener(|this, _, _, cx| this.open(Menu::Devices, cx)))
                            .child(icon(kind_icon, 17.0, p.text))
                            .child(self.title(name).min_w_0().truncate())
                            .child(chevron(cx)),
                    )
                    .children(device_menu),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        button("preset", Look::Raised, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.open(Menu::Presets, cx)))
                            .child(div().max_w(px(170.0)).truncate().child(preset))
                            .child(chevron(cx)),
                    )
                    .children(preset_menu),
            )
            .child(toggle(
                "device on",
                "Process this device's sound",
                chain.enabled,
                cx,
                cx.processor(|this, is_on, _, cx| this.toggle_device(is_on, cx)),
            ));
        let path = Wire {
            is_through: true,
            is_first: true,
            is_last: false,
            is_live: chain.enabled,
        };
        self.module("device module", 56.0, path, content, cx)
    }

    fn preset_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let apply = self.pick(cx, |this, name: String, window, cx| {
            this.studio
                .update(cx, |studio, cx| studio.apply_preset(&name, cx));
            this.close_menu(window, cx);
        });
        let delete = self.pick(cx, |this, name: String, _, cx| {
            this.studio
                .update(cx, |studio, cx| studio.delete_preset(&name, cx));
        });
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let current = studio.current_preset().map(|(name, _)| name);
        let tiles = pickers::preset_tiles(studio.presets(), current, apply, delete, cx);
        let head = div().flex().items_center().gap(px(8.0)).h(px(30.0));
        let head = if self.is_naming_preset {
            head.child(self.preset_name.clone()).child(
                button("save preset", Look::Accent, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.save_preset(cx)))
                    .child("Save"),
            )
        } else {
            head.child(self.title("Presets").flex_1())
                .child(
                    button("import presets", Look::Plain, cx)
                        .tooltip(tip("From Equalizer APO, Peace, AutoEq or REW"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_menu(window, cx);
                            actions::import_presets(&this.studio, cx);
                        }))
                        .child(icon("folder", 15.0, p.muted))
                        .child("Import"),
                )
                .child(
                    button("name preset", Look::Raised, cx)
                        .on_click(cx.listener(|this, _, window, cx| this.name_preset(window, cx)))
                        .child(icon("plus", 15.0, p.muted))
                        .child("Save current"),
                )
        };
        div()
            .w(px(440.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(head)
            .child(tiles)
    }

    fn name_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let studio = self.studio.read(cx);
        let own = studio.current_preset().map(|(name, _)| name.to_owned());
        let name = own
            .filter(|name| studio.own_presets.iter().any(|own| own.name == *name))
            .unwrap_or_else(|| "My sound".into());
        self.is_naming_preset = true;
        (self.preset_name).update(cx, |input, cx| input.set_text(&name, cx));
        window.focus(&self.preset_name.focus_handle(cx), cx);
        cx.notify();
    }

    fn noise_module(&self, chain: &Chain, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let content = div()
            .child(
                self.header()
                    .child(self.title("Noise suppression"))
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
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.0))
                    .h(px(50.0))
                    .child(self.waves.clone())
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(260.0))
                            .min_w(px(110.0))
                            .h(px(24.0))
                            .child(self.strength.clone()),
                    ),
            );
        self.module(
            "noise module",
            106.0,
            Wire {
                is_through: chain.noise.enabled,
                is_first: false,
                is_last: false,
                is_live: chain.enabled,
            },
            content,
            cx,
        )
    }

    fn eq_module(
        &self,
        chain: &Chain,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let has_sliders = self.studio.read(cx).settings.show_sliders;
        let count = match chain.eq.bands.len() {
            0 => "Flat".to_owned(),
            1 => "1 band".to_owned(),
            count => format!("{count} bands"),
        };
        let view_button = |name: &'static str, label: &'static str, sliders: bool| {
            let is_chosen = sliders == has_sliders;
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(label)
                .tooltip(tip(label))
                .flex()
                .items_center()
                .justify_center()
                .w(px(30.0))
                .h(px(24.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(is_chosen, |button| button.bg(p.hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if sliders {
                        this.faders
                            .update(cx, |faders, cx| faders.fill_if_empty(cx));
                    }
                    this.studio.update(cx, |studio, cx| {
                        studio.change_settings(cx, |settings| settings.show_sliders = sliders);
                    });
                }))
                .child(icon(name, 15.0, if is_chosen { p.text } else { p.faint }))
        };
        let views = div()
            .flex()
            .gap(px(1.0))
            .p(px(2.0))
            .rounded(px(7.0))
            .bg(p.panel)
            .child(view_button("curve", "Curve", false))
            .child(view_button("sliders", "Sliders", true));
        let header = self
            .header()
            .child(self.title("Equalizer"))
            .child(div().text_color(p.faint).child(count))
            .child(div().flex_1())
            .child(views)
            .child(
                button("add band", Look::Plain, cx)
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
            ));
        let plot = if has_sliders {
            self.faders.clone().into_any_element()
        } else {
            // The curve is only drawn anew when it changes, not with every frame of the spectrum.
            let whole = || StyleRefinement::default().size_full();
            div()
                .relative()
                .size_full()
                .child(div().absolute().inset_0().child(self.spectrum.clone()))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(self.graph.clone().cached(whole())),
                )
                .into_any_element()
        };
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .mt(px(6.0))
                    .child(div().absolute().inset_0().child(plot)),
            )
            .child(self.band_row(chain, window, cx));
        self.module(
            "eq module",
            328.0,
            Wire {
                is_through: chain.eq.enabled,
                is_first: false,
                is_last: false,
                is_live: chain.enabled,
            },
            content,
            cx,
        )
        .flex_1()
        .pb(px(12.0))
    }

    fn band_row(&self, chain: &Chain, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(38.0))
            .pt(px(8.0));
        let selected = self.graph.read(cx).selected();
        let Some(band) = chain.eq.bands.get(selected).copied() else {
            return row
                .text_color(p.faint)
                .child("Double-click the graph to add a band, or pick a preset.");
        };
        let band_menu = self.popover_of(Menu::Bands, Hang::Left, window, cx, |this, cx| {
            let pick = this.pick(cx, |this, index, window, cx| {
                this.graph.update(cx, |graph, cx| graph.select(index, cx));
                this.close_menu(window, cx);
            });
            let bands = this.studio.read(cx).eq().bands;
            pickers::band_list(&bands, selected, pick, cx).into_any_element()
        });
        let kind_menu = self.popover_of(Menu::Kinds, Hang::Left, window, cx, |this, cx| {
            let pick = this.pick(cx, |this, kind, window, cx| {
                this.edit_band(cx, |band| band.kind = kind);
                this.close_menu(window, cx);
            });
            let kinds = FilterKind::ALL
                .map(|kind| (kind, kind.name().into(), Some(pickers::kind_icon(kind))));
            pickers::choices(180.0, kinds, Some(band.kind), pick, cx).into_any_element()
        });
        let slope_menu = self.popover_of(Menu::Slopes, Hang::Right, window, cx, |this, cx| {
            let pick = this.pick(cx, |this, slope, window, cx| {
                this.edit_band(cx, |band| band.slope = slope);
                this.close_menu(window, cx);
            });
            let slopes = Slope::ALL.map(|slope| (slope, slope_name(slope), None));
            pickers::choices(150.0, slopes, Some(band.slope), pick, cx).into_any_element()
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
                        .on_click(cx.listener(|this, _, _, cx| this.open(Menu::Slopes, cx)))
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
                        .on_click(cx.listener(|this, _, _, cx| this.open(Menu::Bands, cx)))
                        .child(format!("Band {}", selected + 1))
                        .child(chevron(cx)),
                )
                .children(band_menu),
        )
        .child(
            div()
                .relative()
                .child(
                    button("kind", Look::Raised, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.open(Menu::Kinds, cx)))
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
    }

    /// The menu of a right-clicked node.
    fn point_menu(
        &self,
        band: &Band,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Clone, Copy, PartialEq)]
        enum Choice {
            OnOff,
            Flatten,
            Side(Side),
            Remove,
        }
        let pick = self.pick(cx, |this, choice, window, cx| {
            match choice {
                Choice::OnOff => this.edit_band(cx, |band| band.enabled = !band.enabled),
                Choice::Flatten => this.edit_band(cx, |band| band.gain = 0.0),
                Choice::Side(side) => this.edit_band(cx, |band| band.side = side),
                Choice::Remove => {
                    this.graph.update(cx, |graph, cx| graph.remove_selected(cx));
                }
            }
            this.close_menu(window, cx);
        });
        let on_off = if band.enabled { "Turn off" } else { "Turn on" };
        let mut options: Vec<(Choice, SharedString, Option<&'static str>)> =
            vec![(Choice::OnOff, on_off.into(), None)];
        if band.kind.has_gain() {
            options.push((Choice::Flatten, "Set to 0 dB".into(), None));
        }
        for (side, name) in [
            (Side::Both, "Both channels"),
            (Side::Left, "Left only"),
            (Side::Right, "Right only"),
        ] {
            options.push((Choice::Side(side), name.into(), None));
        }
        options.push((Choice::Remove, "Remove".into(), Some("trash")));
        let chosen = Some(Choice::Side(band.side));
        let list = pickers::choices(170.0, options, chosen, pick, cx);
        let this = cx.weak_entity();
        popover_at(at, list, window, cx, move |window, cx| {
            let _ = this.update(cx, |this, cx| this.close_menu(window, cx));
        })
        .into_any_element()
    }

    fn plugin_module(
        &self,
        index: usize,
        plugin: &Plugin,
        chain: &Chain,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let state = self.studio.read(cx).plugin_state(&plugin.id);
        let format = plugin.format.name();
        let (status, color) = match state {
            _ if !plugin.enabled => (format!("{format}, bypassed"), p.faint),
            Some(PluginState::Loading) => (format!("{format}, loading"), p.faint),
            Some(PluginState::Failed(reason)) => (reason.clone(), p.bad),
            _ => (format.to_owned(), p.faint),
        };
        let has_editor = matches!(
            state,
            Some(PluginState::Ready {
                has_editor: true,
                ..
            })
        );
        let name = SharedString::from(plugin.name.clone());
        let (open_id, remove_id, toggle_id) =
            (plugin.id.clone(), plugin.id.clone(), plugin.id.clone());
        let dragged = (plugin.id.clone(), name.clone());
        let name_color = if plugin.enabled { p.text } else { p.muted };
        let content = self
            .header()
            .child(self.title(name.clone()).text_color(name_color).truncate())
            .child(div().text_color(color).truncate().child(status))
            .child(div().flex_1())
            .child(
                div()
                    .invisible()
                    .group_hover("plugin", |button| button.visible())
                    .child(
                        icon_button("remove plugin", "trash", "Remove plugin", cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                (this.studio).update(cx, |studio, cx| {
                                    studio.remove_plugin(&remove_id, cx);
                                });
                            }),
                        ),
                    ),
            )
            .when(has_editor, |header| {
                header.child(
                    button("open plugin", Look::Raised, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.studio
                                .update(cx, |studio, _| studio.open_editor(&open_id));
                        }))
                        .child(icon("window", 15.0, p.muted))
                        .child("Open"),
                )
            })
            .child(toggle(
                "plugin on",
                name,
                plugin.enabled,
                cx,
                cx.processor(move |this, is_on, _, cx| {
                    let id = toggle_id.clone();
                    this.edit(cx, |chain| {
                        for plugin in chain.plugins.iter_mut().filter(|it| it.id == id) {
                            plugin.enabled = is_on;
                        }
                    });
                }),
            ));
        let path = Wire {
            is_through: plugin.enabled,
            is_first: false,
            is_last: false,
            is_live: chain.enabled,
        };
        div()
            .id(SharedString::from(plugin.id.clone()))
            .group("plugin")
            .on_drag(dragged, |(_, name), _, _, cx| {
                cx.new(|_| DraggedPlugin { name: name.clone() })
            })
            .drag_over::<(String, SharedString)>(move |row, _, _, _| row.bg(p.soft_accent))
            .on_drop(
                cx.listener(move |this, (id, _): &(String, SharedString), _, cx| {
                    (this.studio).update(cx, |studio, cx| studio.move_plugin(id, index, cx));
                }),
            )
            .child(self.module("plugin module", 56.0, path, content, cx))
    }

    fn add_plugin_module(
        &self,
        chain: &Chain,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let menu = self.popover_of(Menu::Plugins, Hang::Left, window, cx, |this, cx| {
            this.plugin_menu(cx).into_any_element()
        });
        let content = div().relative().w(px(130.0)).child(
            button("add plugin", Look::Plain, cx)
                .ml(px(-10.0))
                .px(px(10.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.library
                        .update(cx, |library, cx| library.refresh(false, cx));
                    (this.plugin_search).update(cx, |input, cx| input.set_text("", cx));
                    window.focus(&this.plugin_search.focus_handle(cx), cx);
                    this.open(Menu::Plugins, cx);
                }))
                .child(icon("plus", 15.0, p.muted))
                .child("Add plugin"),
        );
        let line = Bar {
            color: if chain.enabled {
                p.accent
            } else {
                p.strong_line
            },
        };
        div()
            .relative()
            .flex_none()
            .h(px(43.0))
            .border_t_1()
            .border_color(p.line)
            .pl(px(GUTTER))
            .pt(px(6.0))
            .child(line.render())
            .child(content.children(menu))
    }

    fn plugin_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let library = self.library.read(cx);
        let search = self.plugin_search.read(cx).text().to_owned();
        let pick = self.pick(cx, |this, found: FoundPlugin, window, cx| {
            this.close_menu(window, cx);
            actions::add_plugin(&this.studio, found, cx);
        });
        let rows = pickers::plugin_rows(&library.plugins, &search, pick, cx);
        let is_empty = rows.is_empty();
        let nothing = match (library.is_searching, library.plugins.is_empty()) {
            (true, _) => "Looking for plugins…",
            (false, true) => "No VST plugins found in the usual folders.",
            (false, false) => "Nothing matches.",
        };
        div()
            .w(px(420.0))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().flex().child(self.plugin_search.clone()))
            .child(
                div()
                    .id("found plugins")
                    .h(px(250.0))
                    .overflow_y_scroll()
                    .children(rows)
                    .when(is_empty, |list| {
                        list.child(
                            div()
                                .px(px(10.0))
                                .py(px(8.0))
                                .text_color(p.faint)
                                .child(nothing),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        button("add plugin folder", Look::Plain, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                actions::add_plugin_folder(&this.studio, &this.library, cx);
                            }))
                            .child(icon("folder", 15.0, p.muted))
                            .child("Add a folder"),
                    )
                    .child(
                        button("search again", Look::Plain, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                (this.library).update(cx, |library, cx| library.refresh(true, cx));
                            }))
                            .child(if library.is_searching {
                                "Searching…"
                            } else {
                                "Search again"
                            }),
                    ),
            )
    }

    fn output_module(
        &self,
        chain: &Chain,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let is_microphone = studio
            .selected()
            .is_some_and(|it| it.flow == Flow::Recording);
        let is_auto = chain.eq.auto_preamp;
        let is_virtual = chain.route.to_virtual_mic;
        let volume = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .id("auto volume")
                    .role(Role::Switch)
                    .aria_label("Automatic volume")
                    .aria_toggled(is_auto.into())
                    .tooltip(tip(
                        "Turns the sound down by as much as the EQ turns it up, so it can't distort",
                    ))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .text_color(if is_auto { p.accent } else { p.faint })
                    .when(is_auto, |chip| chip.bg(p.soft_accent))
                    .hover(|chip| chip.bg(p.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit(cx, |chain| {
                            chain.eq.preamp = chain.eq.effective_preamp(48_000.0);
                            chain.eq.auto_preamp = !chain.eq.auto_preamp;
                        });
                    }))
                    .child("Auto"),
            )
            .child(div().w(px(80.0)).child(self.volume.clone()));
        let help = self.popover_of(Menu::VirtualMic, Hang::Right, window, cx, |this, cx| {
            this.virtual_mic_help(cx).into_any_element()
        });
        let header = self
            .header()
            .child(self.title("Output"))
            .child(
                div()
                    .flex_1()
                    .max_w(px(150.0))
                    .child(self.output_meter.clone()),
            )
            .child(div().flex_1())
            .child(volume)
            .when(is_microphone, |header| {
                header
                    .child(div().ml(px(8.0)).text_color(p.muted).child("Virtual mic"))
                    .child(
                        div()
                            .relative()
                            .child(toggle(
                                "virtual mic",
                                "Virtual microphone",
                                is_virtual,
                                cx,
                                cx.processor(|this, is_on, _, cx| {
                                    if !actions::use_virtual_mic(&this.studio, is_on, cx) {
                                        this.open(Menu::VirtualMic, cx);
                                    }
                                }),
                            ))
                            .children(help),
                    )
            });
        let content = div()
            .child(header)
            .when(is_microphone && is_virtual, |content| {
                content.child(self.virtual_mic_row(cx))
            });
        let path = Wire {
            is_through: true,
            is_first: false,
            is_last: true,
            is_live: chain.enabled,
        };
        self.module("output module", 56.0, path, content, cx)
    }

    fn virtual_mic_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let device = studio.settings.selected.clone().unwrap_or_default();
        let is_monitored = studio.hosts.is_monitored(&device);
        let name = actions::virtual_mic_name(studio);
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pb(px(12.0))
            .text_color(p.muted);
        let row = match (studio.hosts.routing(&device), name) {
            (Some(Routing::Failed { reason }), _) => {
                row.child(div().flex_1().text_color(p.bad).child(reason.clone()))
            }
            (_, Some(name)) => row.child(div().flex_1().child(format!(
                "In Discord, OBS and so on, pick “{name}” as the microphone."
            ))),
            (_, None) => row.child(
                div()
                    .flex_1()
                    .text_color(p.bad)
                    .child("The virtual cable it was sent to is gone."),
            ),
        };
        row.child("Hear yourself").child(toggle(
            "hear yourself",
            "Hear yourself",
            is_monitored,
            cx,
            cx.processor(|this, is_on, _, cx| {
                (this.studio).update(cx, |studio, cx| studio.set_monitoring(is_on, cx));
            }),
        ))
    }

    fn virtual_mic_help(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .w(px(330.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.title("This needs a virtual cable"))
            .child(div().text_color(p.muted).child(
                "A virtual microphone is a driver, and Purrametric doesn't come with one. \
                 VB-CABLE is free and works well. Install it, then turn this on again.",
            ))
            .child(div().text_color(p.muted).child(
                "You don't need it for the EQ: every app already gets the processed sound \
                 from your normal microphone.",
            ))
            .child(
                div().flex().child(
                    button("get cable", Look::Accent, cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.open_url(VIRTUAL_CABLE_SITE);
                            this.close_menu(window, cx);
                        }))
                        .child("Get VB-CABLE"),
                ),
            )
    }

    fn notices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let notices = self.studio.read(cx).notices.clone();
        let rows = notices.into_iter().enumerate().map(|(index, notice)| {
            let color = if notice.is_problem { p.warning } else { p.good };
            let symbol = if notice.is_problem {
                "warning"
            } else {
                "check"
            };
            div()
                .id(index)
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(15.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(icon(symbol, 16.0, color))
                .child(div().flex_1().min_w_0().child(notice.text))
                .child(
                    icon_button("dismiss", "close", "Dismiss", cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.studio
                                .update(cx, |studio, cx| studio.dismiss(index, cx));
                        },
                    )),
                )
        });
        div().flex_none().children(rows)
    }
}

/// A piece of plain wire between modules.
struct Bar {
    color: Hsla,
}

impl Bar {
    fn render(self) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(22.0))
            .w(px(2.0))
            .bg(self.color)
    }
}

fn slope_name(slope: Slope) -> SharedString {
    format!("{} dB/oct", slope.db_per_octave()).into()
}

impl Focusable for Rack {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Rack {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let chain = self.studio.read(cx).chain();
        let is_in_settings = self.is_in_settings;
        let show_settings = |is_shown: bool| {
            cx.listener(move |this: &mut Rack, _: &ClickEvent, _, cx| {
                this.is_in_settings = is_shown;
                cx.notify();
            })
        };
        let title = if is_in_settings {
            Title::Page {
                name: "Settings",
                back: Box::new(show_settings(false)),
            }
        } else {
            Title::App
        };
        let gear = (!is_in_settings)
            .then(|| icon_button("settings", "gear", "Settings", cx).on_click(show_settings(true)));
        let extra = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pr(px(6.0))
            .children(actions::update_button(cx))
            .children(gear);
        let body = if is_in_settings {
            div()
                .id("settings page")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .border_t_1()
                .border_color(p.line)
                .child(self.settings.clone())
        } else {
            let plugins: Vec<AnyElement> = (chain.plugins.iter().enumerate())
                .map(|(index, plugin)| {
                    self.plugin_module(index, plugin, &chain, cx)
                        .into_any_element()
                })
                .collect();
            let modules = div()
                .flex()
                .flex_col()
                .min_h_full()
                .child(self.device_module(&chain, window, cx))
                .child(self.noise_module(&chain, cx))
                .child(self.eq_module(&chain, window, cx))
                .children(plugins)
                .child(self.add_plugin_module(&chain, window, cx));
            let modules = div()
                .id("modules")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(modules);
            div()
                .id("rack")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(modules)
                .child(self.output_module(&chain, window, cx))
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT)
            .text_size(px(13.0))
            .line_height(relative(1.35))
            .text_color(p.text)
            .bg(p.background)
            .child(title_bar(title, extra, window, cx))
            .child(self.notices(cx))
            .child(body)
    }
}
