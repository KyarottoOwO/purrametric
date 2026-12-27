//! Where the sound goes in the end, and what the window has to say.

use chain::Flow;
use chain::message::Routing;
use gpui::{prelude::*, *};

use super::{Menu, Rack, SIDE};
use crate::actions;
use crate::theme::palette;
use crate::ui::part::kept;
use crate::ui::widgets::*;
use crate::ui::wire::{GUTTER, Wire};

const OUTPUT: f32 = 56.0;
const METER_LEFT: f32 = 64.0;
const VIRTUAL_CABLE_SITE: &str = "https://vb-audio.com/Cable/";

impl Rack {
    pub(super) fn output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_microphone = self.is_microphone(cx);
        div()
            .relative()
            .flex_none()
            .child(kept(&self.parts.output, OUTPUT))
            .child(
                div()
                    .absolute()
                    .left(px(GUTTER + METER_LEFT))
                    .top(px(12.0))
                    .h(px(32.0))
                    .w(px(120.0))
                    .flex()
                    .items_center()
                    .child(self.output_meter.clone()),
            )
            .when(is_microphone, |output| {
                output.child(self.microphone_row(cx))
            })
    }

    fn is_microphone(&self, cx: &App) -> bool {
        (self.studio.read(cx).selected()).is_some_and(|device| device.flow == Flow::Recording)
    }

    pub(super) fn output_module(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let chain = self.studio.read(cx).chain();
        let is_microphone = self.is_microphone(cx);
        let is_auto = chain.eq.auto_preamp;
        let is_virtual = chain.route.to_virtual_mic;
        let volume = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                button("auto volume", Look::Plain, cx)
                    .role(Role::Switch)
                    .aria_label("Automatic volume")
                    .aria_toggled(is_auto.into())
                    .tooltip(tip(
                        "Turns the sound down by as much as the EQ turns it up, so it can't distort",
                    ))
                    .px(px(8.0))
                    .when(is_auto, |chip| chip.bg(p.soft_accent).text_color(p.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit(cx, |chain| {
                            chain.eq.preamp = chain.eq.effective_preamp(48_000.0);
                            chain.eq.auto_preamp = !chain.eq.auto_preamp;
                        });
                    }))
                    .child("Auto"),
            )
            .child(div().w(px(80.0)).child(self.volume.clone()));
        let help = self.popover_of(Menu::VirtualMic, Hang::Right, window, cx, |this, _, cx| {
            this.virtual_mic_help(cx).into_any_element()
        });
        let content = self
            .header()
            .child(self.title("Output"))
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
                                cx.processor(|this, is_on, window, cx| {
                                    if !actions::use_virtual_mic(&this.studio, is_on, cx) {
                                        this.open(Menu::VirtualMic, window, cx);
                                    }
                                }),
                            ))
                            .children(help),
                    )
            });
        let path = Wire {
            is_through: true,
            is_first: false,
            is_last: true,
            is_live: self.is_live(cx),
        };
        self.module("output module", path, content, cx)
            .into_any_element()
    }

    /// Where the processed microphone can be heard.
    fn microphone_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let device = studio.settings.selected.clone().unwrap_or_default();
        let is_monitored = studio.hosts.is_monitored(&device);
        let is_virtual = studio.chain().route.to_virtual_mic;
        let is_on = studio.is_on(&device);
        let routing = (studio.hosts.routing(&device)).filter(|_| is_monitored || is_virtual);
        let (text, color) = match (routing, is_virtual && is_on) {
            (Some(Routing::Failed { reason }), _) => (reason.clone(), p.bad),
            (_, false) if is_monitored => (
                "You hear this microphone now. Wear headphones, or it hears itself and howls."
                    .to_owned(),
                p.muted,
            ),
            (_, false) if is_on => (
                "Every app gets this sound from your normal microphone.".to_owned(),
                p.muted,
            ),
            (_, false) => (String::new(), p.muted),
            (_, true) => match actions::virtual_mic_name(studio) {
                Some(name) => (
                    format!("In Discord, OBS and so on, pick “{name}” as the microphone."),
                    p.muted,
                ),
                None => (
                    "The virtual cable this went to is gone. Turn the virtual mic off and on to \
                     pick another one."
                        .to_owned(),
                    p.bad,
                ),
            },
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .pl(px(GUTTER))
            .pr(px(SIDE))
            .pb(px(12.0))
            .text_color(p.muted)
            .child(div().flex_1().min_w_0().text_color(color).child(text))
            .child(div().flex_none().child("Hear yourself"))
            .child(toggle(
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

    /// What went wrong. Stays until it is put away.
    pub(super) fn problems(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let problems = self.studio.read(cx).problems.clone();
        let rows = problems.into_iter().enumerate().map(|(index, text)| {
            div()
                .id(index)
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex()
                .items_center()
                .gap(px(10.0))
                .pl(px(15.0))
                .pr(px(10.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(p.line)
                .bg(p.panel)
                .child(icon("warning", 16.0, p.warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_h(px(72.0))
                        .overflow_hidden()
                        .child(text),
                )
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

    /// What just happened, with a way back.
    pub(super) fn remark(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = palette(cx);
        let remark = self.studio.read(cx).remark.clone()?;
        let has_undo = remark.undo.is_some();
        let card = div()
            .id("remark")
            .role(Role::Status)
            .aria_label(remark.text.clone())
            .occlude()
            .flex()
            .items_center()
            .gap(px(6.0))
            .max_w(px(460.0))
            .min_h(px(38.0))
            .py(px(4.0))
            .pl(px(14.0))
            .pr(px(if has_undo { 4.0 } else { 14.0 }))
            .rounded(px(9.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.strong_line)
            .shadow_lg()
            .child(div().min_w_0().child(remark.text))
            .when(has_undo, |card| {
                card.child(
                    button("undo", Look::Plain, cx)
                        .h(px(28.0))
                        .text_color(p.accent)
                        .font_weight(FontWeight::SEMIBOLD)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.studio
                                .update(cx, |studio, cx| studio.undo_remarked(cx));
                        }))
                        .child("Undo"),
                )
            });
        Some(
            div()
                .absolute()
                .bottom(px(66.0))
                .left_0()
                .right_0()
                .px(px(16.0))
                .flex()
                .justify_center()
                .child(card),
        )
    }
}
