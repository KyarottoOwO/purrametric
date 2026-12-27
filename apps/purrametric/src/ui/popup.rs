//! The small window at the tray icon: switch presets, noise suppression and the virtual
//! microphone without opening the big one.

use chain::Flow;
use futures::channel::mpsc::UnboundedSender;
use gpui::{prelude::*, *};

use crate::actions;
use crate::app::AppEvent;
use crate::monitor::Monitor;
use crate::studio::Studio;
use crate::theme::{FONT, palette};
use crate::ui::graph::{Spectrum, thumbnail};
use crate::ui::pickers;
use crate::ui::slider::{Slid, Slider};
use crate::ui::widgets::*;

pub const WIDTH: f32 = 384.0;
const HEAD: f32 = 58.0;
const CURVE: f32 = 136.0;
const PRESET_ROW: f32 = 40.0;
const ROW: f32 = 54.0;
const SHOWN_PRESETS: usize = 5;

pub struct Popup {
    studio: Entity<Studio>,
    spectrum: Entity<Spectrum>,
    monitor: Entity<Monitor>,
    strength: Entity<Slider>,
    events: UnboundedSender<AppEvent>,
    is_picking_device: bool,
    first_preset: usize,
    _subscriptions: Vec<Subscription>,
}

/// How tall the popup is, which depends on what kind of device it shows.
pub fn height(studio: &Studio) -> f32 {
    let is_microphone = studio
        .selected()
        .is_some_and(|it| it.flow == Flow::Recording);
    let virtual_mic = if is_microphone { ROW } else { 0.0 };
    HEAD + CURVE + SHOWN_PRESETS as f32 * PRESET_ROW + 13.0 + ROW + virtual_mic + HEAD + 2.0
}

impl Popup {
    pub fn new(
        studio: Entity<Studio>,
        monitor: Entity<Monitor>,
        events: UnboundedSender<AppEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Popup {
        let strength = cx.new(|_| Slider::new(0.8, 0.8));
        let spectrum = cx.new(|cx| Spectrum::new(monitor.clone(), false, cx));
        monitor.update(cx, |monitor, cx| monitor.run(window, cx));
        let subscriptions = vec![
            cx.observe(&studio, |this: &mut Popup, _, cx| this.refresh(cx)),
            cx.subscribe(&strength, |this: &mut Popup, _, slid: &Slid, cx| {
                this.studio.update(cx, |studio, cx| {
                    studio.edit(cx, |chain| chain.noise.strength = slid.0);
                });
            }),
            cx.observe_window_activation(window, |this, window, _| {
                if !window.is_window_active() {
                    let _ = this.events.unbounded_send(AppEvent::ClosePopup);
                }
            }),
        ];
        let mut popup = Popup {
            studio,
            spectrum,
            monitor,
            strength,
            events,
            is_picking_device: false,
            first_preset: 0,
            _subscriptions: subscriptions,
        };
        popup.refresh(cx);
        popup
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let chain = self.studio.read(cx).chain();
        let is_off = !(chain.enabled && chain.noise.enabled);
        self.strength.update(cx, |slider, cx| {
            slider.show(chain.noise.strength, is_off, cx);
        });
        cx.notify();
    }

    fn head(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let is_on = studio.chain().enabled;
        let (name, kind) = match studio.selected() {
            Some(device) => (device.name.clone(), pickers::device_icon(device.kind)),
            None => ("No sound devices".to_owned(), "speakers"),
        };
        let menu = self.is_picking_device.then(|| {
            let this = cx.weak_entity();
            let pick: pickers::Pick<String> = std::rc::Rc::new(move |id, _, cx| {
                let _ = this.update(cx, |this: &mut Popup, cx| {
                    this.is_picking_device = false;
                    this.studio.update(cx, |studio, cx| studio.select(&id, cx));
                });
            });
            let selected = studio.settings.selected.as_deref();
            let is_on = |id: &str| studio.chain_of(id).is_some_and(|chain| chain.enabled);
            let list = pickers::device_list(&studio.devices, selected, is_on, pick, cx);
            let this = cx.weak_entity();
            popover(Hang::Left, list, window, cx, move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_picking_device = false;
                    cx.notify();
                });
            })
            .into_any_element()
        });
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(HEAD))
            .px(px(18.0))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(
                        button("device", Look::Plain, cx)
                            .ml(px(-10.0))
                            .px(px(10.0))
                            .max_w_full()
                            .text_color(p.text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.is_picking_device = true;
                                cx.notify();
                            }))
                            .child(icon(kind, 18.0, p.text))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(chevron(cx)),
                    )
                    .children(menu),
            )
            .child(toggle(
                "device on",
                "Process this device's sound",
                is_on,
                cx,
                cx.processor(|this, is_on, _, cx| actions::turn_device(&this.studio, is_on, cx)),
            ))
    }

    fn presets(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let current = studio.current_preset().map(|(name, _)| name.to_owned());
        let count = studio.presets().count();
        let rows = (studio.presets())
            .skip(self.first_preset)
            .take(SHOWN_PRESETS)
            .map(|(preset, _)| {
                let is_current = current.as_deref() == Some(preset.name.as_str());
                let name = preset.name.clone();
                let color = if is_current { p.accent } else { p.faint };
                div()
                    .id(SharedString::from(preset.name.clone()))
                    .role(Role::Button)
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(PRESET_ROW))
                    .px(px(18.0))
                    .cursor_pointer()
                    .when(is_current, |row| {
                        row.bg(p.soft_accent).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!is_current, |row| {
                        row.text_color(p.muted).hover(|row| row.bg(p.panel))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio
                            .update(cx, |studio, cx| studio.apply_preset(&name, cx));
                    }))
                    .child(
                        div()
                            .w(px(16.0))
                            .when(is_current, |mark| mark.child(icon("check", 16.0, p.accent))),
                    )
                    .child(div().flex_1().truncate().child(preset.name.clone()))
                    .child(div().w(px(64.0)).h(px(24.0)).child(thumbnail(
                        preset.eq.bands.clone(),
                        color,
                        1.6,
                    )))
            })
            .collect::<Vec<_>>();
        div()
            .id("presets")
            .border_t_1()
            .border_color(p.line)
            .py(px(6.0))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let is_down = event.delta.pixel_delta(px(20.0)).y < px(0.0);
                let last = count.saturating_sub(SHOWN_PRESETS);
                this.first_preset = if is_down {
                    (this.first_preset + 1).min(last)
                } else {
                    this.first_preset.saturating_sub(1)
                };
                cx.notify();
            }))
            .children(rows)
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let chain = studio.chain();
        let is_microphone = studio
            .selected()
            .is_some_and(|it| it.flow == Flow::Recording);
        let virtual_mic = actions::virtual_mic_name(studio);
        let load = self.monitor.read(cx).load();
        let row = || {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(ROW))
                .px(px(18.0))
                .border_t_1()
                .border_color(p.line)
        };
        let curve_color = if chain.enabled && chain.eq.enabled {
            p.accent
        } else {
            p.faint
        };
        let curve = div()
            .relative()
            .h(px(CURVE - 12.0))
            .mx(px(18.0))
            .mb(px(12.0))
            .overflow_hidden()
            .child(div().absolute().inset_0().child(self.spectrum.clone()))
            .child(div().absolute().inset_0().child(thumbnail(
                chain.eq.bands.clone(),
                curve_color,
                2.4,
            )));
        let noise = row()
            .child(div().w(px(118.0)).child("Noise suppression"))
            .child(div().flex_1().h(px(24.0)).child(self.strength.clone()))
            .child(toggle(
                "noise on",
                "Noise suppression",
                chain.noise.enabled,
                cx,
                cx.processor(|this, is_on, _, cx| {
                    this.studio.update(cx, |studio, cx| {
                        studio.edit(cx, |chain| chain.noise.enabled = is_on);
                    });
                }),
            ));
        let virtual_mic_row = is_microphone.then(|| {
            let hint = virtual_mic.unwrap_or_else(|| "Needs a virtual cable".to_owned());
            row()
                .child(div().flex_none().child("Virtual mic"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_align(TextAlign::Right)
                        .text_size(px(12.0))
                        .text_color(p.faint)
                        .child(hint),
                )
                .child(toggle(
                    "virtual mic",
                    "Virtual microphone",
                    chain.route.to_virtual_mic,
                    cx,
                    cx.processor(|this, is_on, _, cx| {
                        if !actions::use_virtual_mic(&this.studio, is_on, cx) {
                            let _ = this.events.unbounded_send(AppEvent::ShowWindow);
                        }
                    }),
                ))
        });
        let foot = row()
            .h(px(HEAD))
            .child(
                button("open editor", Look::Accent, cx)
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.events.unbounded_send(AppEvent::ShowWindow);
                    }))
                    .child("Open editor"),
            )
            .child(div().flex_1())
            .children(load.map(|load| {
                div()
                    .text_size(px(12.0))
                    .text_color(p.faint)
                    .child(format!("{:.1}% of the audio time", load * 100.0))
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(FONT)
            .text_size(px(13.0))
            .line_height(relative(1.35))
            .text_color(p.text)
            .bg(p.background)
            .border_1()
            .border_color(p.strong_line)
            .child(self.head(window, cx))
            .child(curve)
            .child(self.presets(cx))
            .child(noise)
            .children(virtual_mic_row)
            .child(foot)
    }
}
