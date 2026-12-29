//! Sounds that play into the microphone when their button is pressed.

use chain::{Flow, SoundButton};
use gpui::{prelude::*, *};

use super::{Menu, Rack};
use crate::actions;
use crate::shortcuts;
use crate::theme::palette;
use crate::ui::pickers::{self, Choice};
use crate::ui::widgets::*;
use crate::ui::wire::Wire;

const HEAD: f32 = 56.0;
const COLUMNS: usize = 3;
const BUTTON: f32 = 32.0;
const BUTTON_PADDING: f32 = 11.0;
const GAP: f32 = 6.0;
const FOOT: f32 = 46.0;

/// Kept pieces have to know how high they are.
pub(super) fn height(sounds: usize) -> f32 {
    if sounds == 0 {
        return HEAD;
    }
    let rows = sounds.div_ceil(COLUMNS) as f32;
    HEAD + rows * (BUTTON + GAP) + FOOT
}

impl Rack {
    pub(super) fn soundboard_module(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let board = studio.chain().soundboard;
        let is_playing = board
            .sounds
            .iter()
            .any(|it| studio.is_sound_playing(&it.id));
        let is_empty = board.sounds.is_empty();
        let menu = match self.menu {
            Some(Menu::Sound(at, index)) => (board.sounds.get(index))
                .map(|sound| self.sound_menu(sound, index, board.sounds.len(), at, window, cx)),
            _ => None,
        };
        let header = self
            .header()
            .child(self.title("Soundboard"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.faint)
                    .when(is_empty, |text| {
                        text.child("Plays sounds into your microphone")
                    }),
            )
            .when(is_playing, |header| {
                header.child(
                    button("stop sounds", Look::Plain, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.studio.update(cx, |studio, _| studio.stop_sounds());
                        }))
                        .child(icon("stop", 15.0, p.muted))
                        .child("Stop"),
                )
            })
            .child(
                button("add sounds", Look::Plain, cx)
                    .tooltip(tip(
                        "MP3, M4A, WAV, OGG, MP4 and more. You can also drop files here",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| actions::add_sounds(&this.studio, cx)))
                    .child(icon("plus", 15.0, p.muted))
                    .child("Add sounds"),
            )
            .when(!is_empty, |header| {
                header.child(toggle(
                    "soundboard on",
                    "Soundboard",
                    board.enabled,
                    cx,
                    cx.processor(|this, is_on, _, cx| {
                        this.edit(cx, |chain| chain.soundboard.enabled = is_on);
                    }),
                ))
            });
        let rows = (board.sounds.chunks(COLUMNS).enumerate()).map(|(row, sounds)| {
            let buttons = (sounds.iter().enumerate()).map(|(column, sound)| {
                self.sound_button(sound, row * COLUMNS + column, board.enabled, cx)
            });
            // The last row keeps the places of the buttons it lacks, with the same padding, or the
            // others would get more room than those above.
            let missing = (sounds.len()..COLUMNS)
                .map(|_| div().flex_1().px(px(BUTTON_PADDING)).into_any_element());
            div()
                .flex()
                .gap(px(GAP))
                .h(px(BUTTON))
                .mb(px(GAP))
                .children(buttons)
                .children(missing)
        });
        let rows = rows.collect::<Vec<_>>();
        let content = div()
            .child(div().h(px(HEAD - 12.0)).child(header))
            .children(rows)
            .when(!is_empty, |content| {
                content.child(self.soundboard_foot(board.volume, board.listen, cx))
            });
        let path = Wire {
            is_through: board.is_on(),
            is_first: false,
            is_last: false,
            is_live: self.is_live(cx),
        };
        self.module("soundboard module", path, content, cx)
            .drag_over::<ExternalPaths>(move |module, _, _, _| module.bg(p.soft_accent))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                (this.studio).update(cx, |studio, cx| studio.add_sounds(files.paths(), cx));
            }))
            .children(menu)
            .into_any_element()
    }

    fn sound_button(
        &self,
        sound: &SoundButton,
        index: usize,
        is_on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let is_playing = studio.is_sound_playing(&sound.id);
        let has_key = studio.settings.sound_shortcuts && index < shortcuts::SOUNDS;
        let name = SharedString::from(sound.name.clone());
        let key = has_key.then(|| format!("Ctrl+Shift+{}", index + 1));
        let about = match &key {
            Some(key) => format!("{name} ({key})"),
            None => name.to_string(),
        };
        let symbol = if is_playing { "stop" } else { "play" };
        let color = if is_playing { p.accent } else { p.muted };
        let (pressed, removed) = (sound.id.clone(), sound.id.clone());
        button(SharedString::from(sound.id.clone()), Look::Raised, cx)
            .aria_label(about.clone())
            .aria_toggled(is_playing.into())
            .flex_1()
            .min_w_0()
            .h(px(BUTTON))
            .px(px(BUTTON_PADDING))
            .when(!is_on, |button| button.text_color(p.muted))
            .when(is_playing, |button| button.bg(p.soft_accent))
            .when(self.menu.is_none(), |button| button.tooltip(tip(about)))
            .on_click(cx.listener(move |this, _, _, cx| {
                (this.studio).update(cx, |studio, cx| studio.press_sound(&pressed, cx));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open(Menu::Sound(event.position, index), window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "delete" {
                    (this.studio).update(cx, |studio, cx| studio.remove_sound(&removed, cx));
                    cx.stop_propagation();
                }
            }))
            .child(icon(symbol, 13.0, color))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(has_key, |button| {
                button.child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(p.faint)
                        .child((index + 1).to_string()),
                )
            })
            .into_any_element()
    }

    fn soundboard_foot(&self, volume: f32, listen: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let has_shortcuts = self.studio.read(cx).settings.sound_shortcuts;
        let switch = |text: &'static str, about: &'static str, switch: Stateful<Div>| {
            div()
                .id(text)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .tooltip(tip(about))
                .child(text)
                .child(switch)
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(30.0))
            .text_color(p.muted)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.0))
                    .child("Volume")
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(150.0))
                            .h(px(24.0))
                            .child(self.sound_volume.clone()),
                    )
                    .child(div().w(px(36.0)).child(format!("{:.0}%", volume * 100.0))),
            )
            .child(switch(
                "Shortcuts",
                "Ctrl+Shift+1 to 9 play the first nine sounds, also while you're in a game. \
                 Ctrl+Shift+0 stops them all",
                toggle(
                    "sound shortcuts",
                    "Shortcuts for sounds",
                    has_shortcuts,
                    cx,
                    cx.processor(|this, is_on, _, cx| {
                        this.studio
                            .update(cx, |studio, cx| studio.set_sound_shortcuts(is_on, cx));
                    }),
                ),
            ))
            .child(switch(
                "Hear sounds",
                "Also plays the sounds on your speakers or headphones",
                toggle(
                    "hear sounds",
                    "Hear sounds",
                    listen,
                    cx,
                    cx.processor(|this, is_on, _, cx| {
                        this.edit(cx, |chain| chain.soundboard.listen = is_on);
                    }),
                ),
            ))
    }

    /// The menu of a right-clicked sound.
    fn sound_menu(
        &self,
        sound: &SoundButton,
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
        let id = sound.id.clone();
        let pick = self.pick(cx, move |this, what, window, cx| {
            this.studio.update(cx, |studio, cx| match what {
                Do::MoveTo(place) => studio.move_sound(&id, place, cx),
                Do::Remove => studio.remove_sound(&id, cx),
            });
            this.close_menu(window, cx);
        });
        let mut options = Vec::new();
        if index > 0 {
            options.push(Choice::plain(Do::MoveTo(index - 1), "Move back"));
        }
        if index + 1 < count {
            options.push(Choice::plain(Do::MoveTo(index + 1), "Move forward"));
        }
        options.push(Choice {
            icon: Some("trash"),
            ..Choice::plain(Do::Remove, "Remove")
        });
        let list = pickers::choices(150.0, options, &self.walk, pick, window, cx);
        self.menu_at(at, list, window, cx)
    }

    /// Only a microphone has somebody at the other end.
    pub(super) fn has_soundboard(&self, cx: &App) -> bool {
        (self.studio.read(cx).selected()).is_some_and(|device| device.flow == Flow::Recording)
    }
}
