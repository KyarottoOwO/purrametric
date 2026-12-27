//! The plugins in the chain, and finding more.

use chain::Plugin;
use chain::message::FoundPlugin;
use gpui::{prelude::*, *};

use super::{Menu, Rack};
use crate::actions;
use crate::hosts::PluginState;
use crate::theme::{FONT, palette};
use crate::ui::keyboard::ring;
use crate::ui::pickers::{self, Choice};
use crate::ui::widgets::*;
use crate::ui::wire::{GUTTER, Wire, bar};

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

impl Rack {
    pub(super) fn plugin_module(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plugins = self.studio.read(cx).chain().plugins;
        let Some(plugin) = plugins.get(index) else {
            return div().into_any_element();
        };
        let p = palette(cx);
        let menu = match self.menu {
            Some(Menu::Plugin(at, open)) if open == index => {
                Some(self.one_plugin_menu(plugin, index, plugins.len(), at, window, cx))
            }
            _ => None,
        };
        let state = self.studio.read(cx).plugin_state(&plugin.id);
        let format = plugin.format.name();
        let (status, color) = match state {
            _ if !plugin.enabled => (format!("{format}, off"), p.faint),
            Some(PluginState::Loading) => (format!("{format}, loading"), p.faint),
            Some(PluginState::Failed(reason)) => (reason.clone(), p.bad),
            Some(PluginState::Ready { latency_frames, .. }) if *latency_frames > 0 => {
                let delay = *latency_frames as f32 / 48.0;
                (format!("{format}, {delay:.0} ms delay"), p.faint)
            }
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
        let details = SharedString::from(format!("{name}: {status}"));
        let content = self
            .header()
            .child(
                div()
                    .id("what it is")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .when(self.menu.is_none() && is_cut_off(&details, 40), |text| {
                        text.tooltip(tip(details))
                    })
                    .child(
                        self.title(name.clone())
                            .max_w(relative(0.75))
                            .flex_none()
                            .text_color(name_color)
                            .truncate(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pt(px(1.0))
                            .text_color(color)
                            .truncate()
                            .child(status),
                    ),
            )
            .child(
                icon_button("remove plugin", "trash", "Remove plugin", cx)
                    .opacity(0.0)
                    .group_hover("plugin", |button| button.opacity(1.0))
                    .focus_visible(|button| button.opacity(1.0).shadow(ring(cx)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        (this.studio).update(cx, |studio, cx| {
                            studio.remove_plugin(&remove_id, cx);
                        });
                    })),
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
                cx.processor(move |this, _, _, cx| {
                    this.studio
                        .update(cx, |studio, cx| studio.switch_plugin(&toggle_id, cx));
                }),
            ));
        let path = Wire {
            is_through: plugin.enabled,
            is_first: false,
            is_last: false,
            is_live: self.is_live(cx),
        };
        div()
            .id(SharedString::from(plugin.id.clone()))
            .size_full()
            .group("plugin")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open(Menu::Plugin(event.position, index), window, cx);
                }),
            )
            .on_drag(dragged, |(_, name), _, _, cx| {
                cx.new(|_| DraggedPlugin { name: name.clone() })
            })
            .drag_over::<(String, SharedString)>(move |row, _, _, _| row.bg(p.soft_accent))
            .on_drop(
                cx.listener(move |this, (id, _): &(String, SharedString), _, cx| {
                    (this.studio).update(cx, |studio, cx| studio.move_plugin(id, index, cx));
                }),
            )
            .child(self.module("plugin module", path, content, cx))
            .children(menu)
            .into_any_element()
    }

    /// The menu of a right-clicked plugin.
    fn one_plugin_menu(
        &self,
        plugin: &Plugin,
        index: usize,
        count: usize,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Clone, Copy)]
        enum Do {
            MoveTo(usize),
            Remove,
        }
        let id = plugin.id.clone();
        let pick = self.pick(cx, move |this, what, window, cx| {
            this.studio.update(cx, |studio, cx| match what {
                Do::MoveTo(place) => studio.move_plugin(&id, place, cx),
                Do::Remove => studio.remove_plugin(&id, cx),
            });
            this.close_menu(window, cx);
        });
        let mut options = Vec::new();
        if index > 0 {
            options.push(Choice::plain(Do::MoveTo(index - 1), "Move up"));
        }
        if index + 1 < count {
            options.push(Choice::plain(Do::MoveTo(index + 1), "Move down"));
        }
        options.push(Choice {
            icon: Some("trash"),
            ..Choice::plain(Do::Remove, "Remove")
        });
        let list = pickers::choices(150.0, options, &self.walk, pick, window, cx);
        self.menu_at(at, list, window, cx)
    }

    pub(super) fn add_plugin_module(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let menu = self.popover_of(Menu::Plugins, Hang::Left, window, cx, |this, window, cx| {
            this.plugin_menu(window, cx).into_any_element()
        });
        let content = div().relative().w(px(130.0)).child(
            button("add plugin", Look::Plain, cx)
                .ml(px(-10.0))
                .px(px(10.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.library
                        .update(cx, |library, cx| library.refresh(false, cx));
                    (this.plugin_search).update(cx, |input, cx| input.set_text("", cx));
                    this.open(Menu::Plugins, window, cx);
                    window.focus(&this.plugin_search.focus_handle(cx), cx);
                }))
                .child(icon("plus", 15.0, p.muted))
                .child("Add plugin"),
        );
        div()
            .relative()
            .size_full()
            .border_t_1()
            .border_color(p.line)
            .pl(px(GUTTER))
            .pt(px(6.0))
            .child(bar(self.is_live(cx), cx))
            .child(content.children(menu))
            .into_any_element()
    }

    /// Enter in the search adds the plugin if there is no doubt which one is meant.
    pub(super) fn add_only_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.plugin_search.read(cx).text().to_owned();
        let mut matches = pickers::matching(&self.library.read(cx).plugins, &search);
        let first = matches.next().cloned();
        let is_only = matches.next().is_none();
        drop(matches);
        if let Some(found) = first.filter(|_| is_only) {
            self.close_menu(window, cx);
            actions::add_plugin(&self.studio, found, cx);
        }
    }

    fn plugin_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let library = self.library.read(cx);
        let search = self.plugin_search.read(cx).text().to_owned();
        let pick = self.pick(cx, |this, found: FoundPlugin, window, cx| {
            this.close_menu(window, cx);
            actions::add_plugin(&this.studio, found, cx);
        });
        let rows = pickers::plugin_rows(&library.plugins, &search, &self.walk, pick, window, cx);
        let is_empty = rows.is_empty();
        let nothing = match (library.is_searching, library.plugins.is_empty()) {
            (true, _) => "Looking for plugins…",
            (false, true) => {
                "No VST plugins in the usual folders. If yours are somewhere else, add that folder."
            }
            (false, false) => "No plugin has that name.",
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
                    .track_scroll(&self.walk.scroll)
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
}
