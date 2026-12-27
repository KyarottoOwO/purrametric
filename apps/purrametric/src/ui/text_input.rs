use std::ops::Range;

use gpui::{prelude::*, *};

use crate::theme::palette;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Accept,
        Cancel,
    ]
);

const CONTEXT: &str = "TextInput";

pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("enter", Accept, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

pub enum TextEvent {
    Changed,
    Accepted,
    Cancelled,
}

/// One line of text, with a selection and input methods.
pub struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    selected: Range<usize>,
    is_reversed: bool,
    /// What an input method is still composing.
    marked: Option<Range<usize>>,
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl EventEmitter<TextEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> TextInput {
        TextInput {
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            placeholder: placeholder.into(),
            selected: 0..0,
            is_reversed: false,
            marked: None,
            line: None,
            bounds: None,
            is_selecting: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Shows a text, all of it selected.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.selected = 0..self.text.len();
        self.is_reversed = false;
        self.marked = None;
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.is_reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.is_reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.is_reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.is_reversed = !self.is_reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    fn before(&self, offset: usize) -> usize {
        let characters = self.text[..offset].char_indices();
        characters.last().map_or(0, |(index, _)| index)
    }

    fn after(&self, offset: usize) -> usize {
        let next = self.text[offset..].chars().next();
        offset + next.map_or(0, char::len_utf8)
    }

    fn at(&self, position: Point<Pixels>) -> usize {
        match (&self.bounds, &self.line) {
            (Some(bounds), Some(line)) if !self.text.is_empty() => {
                line.closest_index_for_x(position.x - bounds.left())
            }
            _ => 0,
        }
    }

    fn replace(&mut self, range: Range<usize>, with: &str, cx: &mut Context<Self>) {
        self.text.replace_range(range.clone(), with);
        let end = range.start + with.len();
        self.selected = end..end;
        self.is_reversed = false;
        self.marked = None;
        cx.emit(TextEvent::Changed);
        cx.notify();
    }

    fn erase(&mut self, otherwise_to: usize, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(otherwise_to, cx);
        }
        self.replace(self.selected.clone(), "", cx);
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let line = text.replace(['\r', '\n'], " ");
            self.replace(self.selected.clone(), &line, cx);
        }
    }

    fn byte_offset(&self, offset: usize) -> usize {
        let mut units = 0;
        let mut characters = self.text.char_indices();
        characters
            .find(|(_, character)| {
                let is_there = units >= offset;
                units += character.len_utf16();
                is_there
            })
            .map_or(self.text.len(), |(index, _)| index)
    }

    fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_offset(range.start)..self.byte_offset(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected),
            reversed: self.is_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = (range.map(|range| self.range_from_utf16(&range)))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = (range.map(|range| self.range_from_utf16(&range)))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let start = range.start;
        self.replace(range, text, cx);
        if !text.is_empty() {
            self.marked = Some(start..start + text.len());
        }
        if let Some(selected) = selected {
            let start = self.to_utf16(start);
            self.selected = self.range_from_utf16(&(start + selected.start..start + selected.end));
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.range_from_utf16(&range);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(self.at(point)))
    }
}

struct Painted {
    line: ShapedLine,
    cursor: PaintQuad,
    selection: Option<PaintQuad>,
}

impl TextInput {
    fn prepare(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) -> Painted {
        let p = palette(cx);
        let style = window.text_style();
        let (text, color) = if self.text.is_empty() {
            (self.placeholder.clone(), p.faint)
        } else {
            (SharedString::from(self.text.clone()), style.color)
        };
        let run = |len: usize, underline: Option<UnderlineStyle>| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline,
            strikethrough: None,
        };
        let runs = match &self.marked {
            Some(marked) => vec![
                run(marked.start, None),
                run(
                    marked.len(),
                    Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                ),
                run(text.len() - marked.end, None),
            ],
            None => vec![run(text.len(), None)],
        };
        let runs: Vec<TextRun> = runs.into_iter().filter(|run| run.len > 0).collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);
        let x = |index: usize| bounds.left() + line.x_for_index(index);
        let cursor = fill(
            Bounds::new(
                point(x(self.cursor()), bounds.top()),
                size(px(1.5), bounds.size.height),
            ),
            p.accent,
        );
        let selection = (!self.selected.is_empty()).then(|| {
            let from = point(x(self.selected.start), bounds.top());
            let to = point(x(self.selected.end), bounds.bottom());
            fill(Bounds::from_corners(from, to), p.accent.opacity(0.35))
        });
        Painted {
            line,
            cursor,
            selection,
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let view = cx.entity();
        let is_focused = self.focus.is_focused(window);
        div()
            .id("text")
            .role(Role::TextInput)
            .aria_label(self.placeholder.clone())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Backspace, _, cx| {
                this.erase(this.before(this.cursor()), cx);
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| {
                this.erase(this.after(this.cursor()), cx);
            }))
            .on_action(cx.listener(|this, _: &Left, _, cx| {
                let to = if this.selected.is_empty() {
                    this.before(this.cursor())
                } else {
                    this.selected.start
                };
                this.move_to(to, cx);
            }))
            .on_action(cx.listener(|this, _: &Right, _, cx| {
                let to = if this.selected.is_empty() {
                    this.after(this.cursor())
                } else {
                    this.selected.end
                };
                this.move_to(to, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                this.select_to(this.before(this.cursor()), cx);
            }))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                this.select_to(this.after(this.cursor()), cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.move_to(0, cx);
                this.select_to(this.text.len(), cx);
            }))
            .on_action(cx.listener(|this, _: &Home, _, cx| this.move_to(0, cx)))
            .on_action(cx.listener(|this, _: &End, _, cx| this.move_to(this.text.len(), cx)))
            .on_action(cx.listener(|this, _: &SelectHome, _, cx| this.select_to(0, cx)))
            .on_action(cx.listener(|this, _: &SelectEnd, _, cx| {
                this.select_to(this.text.len(), cx);
            }))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                this.copy(cx);
                if !this.selected.is_empty() {
                    this.replace(this.selected.clone(), "", cx);
                }
            }))
            .on_action(cx.listener(|_, _: &Accept, _, cx| cx.emit(TextEvent::Accepted)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(TextEvent::Cancelled)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.is_selecting = true;
                    let offset = this.at(event.position);
                    match (event.click_count, event.modifiers.shift) {
                        (2.., _) => {
                            this.move_to(0, cx);
                            this.select_to(this.text.len(), cx);
                        }
                        (_, true) => this.select_to(offset, cx),
                        _ => this.move_to(offset, cx),
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.is_selecting && event.pressed_button == Some(MouseButton::Left) {
                    this.select_to(this.at(event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.is_selecting = false),
            )
            .cursor_text()
            .flex()
            .flex_1()
            .items_center()
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(if is_focused { p.accent } else { p.raised })
            .child(
                canvas(
                    {
                        let view = view.clone();
                        move |bounds, window, cx| {
                            let height = window.line_height();
                            let top = bounds.center().y - height / 2.0;
                            let line = Bounds::new(
                                point(bounds.left(), top),
                                size(bounds.size.width, height),
                            );
                            let painted = view.read(cx).prepare(line, window, cx);
                            (line, painted)
                        }
                    },
                    move |_, (bounds, painted), window, cx| {
                        let focus = view.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, view.clone()),
                            cx,
                        );
                        if let Some(selection) = painted.selection {
                            window.paint_quad(selection);
                        }
                        let line_height = bounds.size.height;
                        let _ = painted.line.paint(
                            bounds.origin,
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        if focus.is_focused(window) {
                            window.paint_quad(painted.cursor);
                        }
                        view.update(cx, |this, _| {
                            this.line = Some(painted.line);
                            this.bounds = Some(bounds);
                        });
                    },
                )
                .size_full(),
            )
    }
}
