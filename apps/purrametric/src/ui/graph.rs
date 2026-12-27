use chain::filter::{MAX_FREQ, MAX_Q, MIN_FREQ, MIN_Q, Response};
use chain::{Band, FilterKind, MAX_BANDS};
use gpui::{prelude::*, *};

use crate::monitor::{COLUMNS, Monitor};
use crate::studio::Studio;
use crate::theme::{Palette, palette};
use crate::ui::drag::{Drag, DragPhase, DragTarget, track};
use crate::ui::keyboard::Reachable;

const LOWEST_HZ: f32 = 20.0;
const HIGHEST_HZ: f32 = 20_000.0;
const SAMPLE_RATE: f64 = 48_000.0;
const FOOTER: f32 = 22.0;
const GRAB_RADIUS: f32 = 16.0;
const NODE_RADIUS: f32 = 9.5;
const NORMAL_RANGE: f32 = 15.0;
const WIDE_RANGE: f32 = 30.0;
const GRID_HZ: [(f32, &str); 10] = [
    (20.0, "20"),
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1000.0, "1k"),
    (2000.0, "2k"),
    (5000.0, "5k"),
    (10_000.0, "10k"),
    (20_000.0, "20k"),
];

pub enum GraphEvent {
    /// The selection moved.
    Selected,
    /// Somebody wants the menu of the selected band.
    Menu(Point<Pixels>),
}

/// Turns Hz and dB into places on the screen and back.
#[derive(Clone, Copy)]
pub struct Plot {
    pub bounds: Bounds<Pixels>,
    /// dB from the middle to an edge.
    pub range: f32,
}

impl Plot {
    pub fn x(&self, hz: f32) -> Pixels {
        let part = (hz / LOWEST_HZ).ln() / (HIGHEST_HZ / LOWEST_HZ).ln();
        self.bounds.left() + self.bounds.size.width * part
    }

    pub fn y(&self, db: f32) -> Pixels {
        self.bounds.center().y - self.bounds.size.height * (db / (2.0 * self.range))
    }

    fn hz(&self, x: Pixels) -> f32 {
        let part = ((x - self.bounds.left()) / self.bounds.size.width).clamp(0.0, 1.0);
        LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(part)
    }

    fn db(&self, y: Pixels) -> f32 {
        let part = (self.bounds.center().y - y) / self.bounds.size.height;
        (part * 2.0 * self.range).clamp(-self.range, self.range)
    }

    fn node(&self, band: &Band) -> Point<Pixels> {
        let gain = if band.kind.has_gain() { band.gain } else { 0.0 };
        let y = self.y(gain.clamp(-self.range, self.range));
        point(self.x(band.freq.clamp(LOWEST_HZ, HIGHEST_HZ)), y)
    }

    /// The response of `bands` as points from left to right.
    pub fn curve<'a>(&self, bands: impl IntoIterator<Item = &'a Band>) -> Vec<Point<Pixels>> {
        const STEP: f32 = 2.0;
        let response = Response::new(bands, SAMPLE_RATE);
        let width = self.bounds.size.width.as_f32();
        let steps = (width / STEP).ceil().max(1.0) as usize;
        (0..=steps)
            .map(|step| {
                let x = self.bounds.left() + px((step as f32 * STEP).min(width));
                let db = response.db_at(self.hz(x) as f64) as f32;
                // A little past the edge, so the line leaves the plot instead of following it.
                point(x, self.y(db.clamp(-self.range * 1.2, self.range * 1.2)))
            })
            .collect()
    }
}

pub fn stroke(points: &[Point<Pixels>], width: f32, color: Hsla, window: &mut Window) {
    let mut line = PathBuilder::stroke(px(width));
    if let Some((first, rest)) = points.split_first() {
        line.move_to(*first);
        rest.iter().for_each(|point| line.line_to(*point));
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

/// Fills between a line and a height.
fn area(points: &[Point<Pixels>], base: Pixels, color: Hsla, window: &mut Window) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let mut shape = PathBuilder::fill();
    shape.move_to(point(first.x, base));
    points.iter().for_each(|point| shape.line_to(*point));
    shape.line_to(point(last.x, base));
    shape.close();
    if let Ok(path) = shape.build() {
        window.paint_path(path, color);
    }
}

pub fn label(
    text: impl Into<SharedString>,
    at: Point<Pixels>,
    align: TextAlign,
    (size, weight, color): (f32, FontWeight, Hsla),
    window: &mut Window,
    cx: &mut App,
) {
    let text = text.into();
    let run = TextRun {
        len: text.len(),
        font: Font {
            weight,
            ..font(crate::theme::FONT)
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, px(size), &[run], None);
    let x = match align {
        TextAlign::Left => at.x,
        TextAlign::Center => at.x - line.width() / 2.0,
        TextAlign::Right => at.x - line.width(),
    };
    let height = px(size * 1.4);
    let origin = point(x, at.y - height / 2.0);
    let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
}

/// The EQ curve with a node for each band. Drag nodes, scroll for their width, double-click to
/// add one.
pub struct Graph {
    studio: Entity<Studio>,
    selected: usize,
    range: f32,
    dragged: Option<Grab>,
    focus: FocusHandle,
    /// Where the graph was last drawn.
    drawn_in: Option<Bounds<Pixels>>,
    _studio_changed: Subscription,
}

/// Where a drag started, so nodes don't jump to the mouse.
#[derive(Clone, Copy)]
struct Grab {
    mouse: Point<Pixels>,
    node: Point<Pixels>,
}

impl EventEmitter<GraphEvent> for Graph {}

impl Focusable for Graph {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Graph {
    pub fn new(studio: Entity<Studio>, cx: &mut Context<Self>) -> Graph {
        let changed = cx.observe(&studio, |this: &mut Graph, studio, cx| {
            let bands = studio.read(cx).chain().eq.bands;
            this.selected = this.selected.min(bands.len().saturating_sub(1));
            this.fit(&bands);
            cx.notify();
        });
        let mut graph = Graph {
            studio,
            selected: 0,
            range: NORMAL_RANGE,
            dragged: None,
            focus: cx.focus_handle().tab_stop(true),
            drawn_in: None,
            _studio_changed: changed,
        };
        let bands = graph.bands(cx);
        graph.fit(&bands);
        graph
    }

    fn bands(&self, cx: &App) -> Vec<Band> {
        self.studio.read(cx).chain().eq.bands
    }

    /// Changing the scale under the mouse would tear the node away from it.
    fn fit(&mut self, bands: &[Band]) {
        if self.dragged.is_none() {
            let is_high = |band: &Band| band.kind.has_gain() && band.gain.abs() > NORMAL_RANGE;
            self.range = if bands.iter().any(is_high) {
                WIDE_RANGE
            } else {
                NORMAL_RANGE
            };
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        cx.emit(GraphEvent::Selected);
        cx.notify();
    }

    pub fn selected_band(&self, cx: &App) -> Option<Band> {
        self.bands(cx).get(self.selected).copied()
    }

    pub fn edit_selected(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Band)) {
        let selected = self.selected;
        self.studio.update(cx, |studio, cx| {
            studio.edit(cx, |chain| {
                if let Some(band) = chain.eq.bands.get_mut(selected) {
                    change(band);
                    *band = band.sanitized();
                }
            });
        });
    }

    pub fn add_band(&mut self, band: Band, cx: &mut Context<Self>) {
        let count = self.bands(cx).len();
        if count >= MAX_BANDS {
            return;
        }
        self.studio.update(cx, |studio, cx| {
            studio.edit_once(cx, |chain| {
                chain.eq.enabled = true;
                chain.eq.bands.push(band);
            });
        });
        self.select(count, cx);
    }

    /// Adds a bell where there is the most room.
    pub fn add_somewhere(&mut self, cx: &mut Context<Self>) {
        let mut places: Vec<f32> = self.bands(cx).iter().map(|band| band.freq.ln()).collect();
        places.extend([LOWEST_HZ.ln(), HIGHEST_HZ.ln()]);
        places.sort_by(f32::total_cmp);
        let widest = (places.windows(2)).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
        let freq = widest.map_or(1000.0, |gap| ((gap[0] + gap[1]) / 2.0).exp());
        self.add_band(Band::new(FilterKind::Bell, freq.round(), 0.0, 1.0), cx);
    }

    pub fn remove_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected;
        (self.studio).update(cx, |studio, cx| studio.remove_band(selected, cx));
        self.select(selected.saturating_sub(1), cx);
    }

    fn band_at(&self, position: Point<Pixels>, plot: &Plot, cx: &App) -> Option<usize> {
        let distance = |band: &Band| {
            let node = plot.node(band);
            (node.x - position.x)
                .as_f32()
                .hypot((node.y - position.y).as_f32())
        };
        (self.bands(cx).iter().map(distance).enumerate())
            .filter(|(_, distance)| *distance <= GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    fn plot(&self, bounds: Bounds<Pixels>) -> Plot {
        let mut bounds = bounds;
        bounds.size.height -= px(FOOTER);
        Plot {
            bounds,
            range: self.range,
        }
    }

    /// Selects the next band to the right or left.
    fn select_beside(&mut self, is_right: bool, cx: &mut Context<Self>) {
        let bands = self.bands(cx);
        let mut order: Vec<usize> = (0..bands.len()).collect();
        order.sort_by(|a, b| bands[*a].freq.total_cmp(&bands[*b].freq));
        let Some(place) = order.iter().position(|index| *index == self.selected) else {
            return;
        };
        let next = if is_right {
            order.get(place + 1)
        } else {
            place.checked_sub(1).and_then(|place| order.get(place))
        };
        if let Some(next) = next {
            self.select(*next, cx);
        }
    }

    fn open_menu(&self, cx: &mut Context<Self>) {
        if let (Some(band), Some(bounds)) = (self.selected_band(cx), self.drawn_in) {
            cx.emit(GraphEvent::Menu(self.plot(bounds).node(&band)));
        }
    }

    pub fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let modifiers = event.keystroke.modifiers;
        let fine = if modifiers.shift { 0.2 } else { 1.0 };
        match event.keystroke.key.as_str() {
            "delete" | "backspace" => self.remove_selected(cx),
            "insert" => self.add_somewhere(cx),
            "menu" => self.open_menu(cx),
            "f10" if modifiers.shift => self.open_menu(cx),
            "right" if modifiers.control => self.select_beside(true, cx),
            "left" if modifiers.control => self.select_beside(false, cx),
            "up" if modifiers.control => self.edit_selected(cx, |band| band.q *= 1.0 + 0.1 * fine),
            "down" if modifiers.control => {
                self.edit_selected(cx, |band| band.q /= 1.0 + 0.1 * fine);
            }
            "up" => self.edit_selected(cx, |band| band.gain += 0.5 * fine),
            "down" => self.edit_selected(cx, |band| band.gain -= 0.5 * fine),
            "right" => self.edit_selected(cx, |band| band.freq *= 1.0 + 0.03 * fine),
            "left" => self.edit_selected(cx, |band| band.freq /= 1.0 + 0.03 * fine),
            _ => return false,
        }
        true
    }

    fn scrolled(&mut self, event: &ScrollEvent, plot: &Plot, cx: &mut Context<Self>) {
        let lines = event.delta.pixel_delta(px(20.0)).y.as_f32() / 20.0;
        if let Some(index) = self.band_at(event.position, plot, cx) {
            self.selected = index;
        }
        self.edit_selected(cx, |band| {
            band.q = (band.q * 1.12f32.powf(lines)).clamp(MIN_Q, MAX_Q);
        });
        cx.emit(GraphEvent::Selected);
    }
}

impl DragTarget for Graph {
    fn is_dragging(&self) -> bool {
        self.dragged.is_some()
    }

    fn drag(&mut self, drag: Drag, _: &mut Window, cx: &mut Context<Self>) {
        let plot = self.plot(drag.bounds);
        match (drag.phase, self.dragged) {
            (DragPhase::Start, _) => {
                let found = self.band_at(drag.position, &plot, cx);
                match found {
                    Some(index) if drag.clicks == 2 => {
                        self.select(index, cx);
                        self.edit_selected(cx, |band| band.gain = 0.0);
                        return;
                    }
                    Some(index) => self.select(index, cx),
                    None if drag.clicks == 2 && plot.bounds.contains(&drag.position) => {
                        let (hz, db) = (plot.hz(drag.position.x), plot.db(drag.position.y));
                        self.add_band(Band::new(FilterKind::Bell, hz, db, 1.0), cx);
                    }
                    None => return,
                }
                if let Some(band) = self.selected_band(cx) {
                    self.dragged = Some(Grab {
                        mouse: drag.position,
                        node: plot.node(&band),
                    });
                }
            }
            (DragPhase::Move, Some(grab)) => {
                let fine = if drag.modifiers.shift { 0.15 } else { 1.0 };
                let moved = drag.position - grab.mouse;
                let node = grab.node + point(moved.x * fine, moved.y * fine);
                self.edit_selected(cx, |band| {
                    band.freq = plot.hz(node.x).clamp(MIN_FREQ, MAX_FREQ);
                    if band.kind.has_gain() {
                        band.gain = (plot.db(node.y) * 10.0).round() / 10.0;
                    }
                });
                cx.emit(GraphEvent::Selected);
            }
            (DragPhase::End, _) => {
                self.dragged = None;
                let bands = self.bands(cx);
                self.fit(&bands);
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Graph {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let eq = studio.eq();
        let is_on = eq.enabled && studio.is_selected(Studio::is_working);
        let bands = eq.bands;
        let selected = self.selected;
        let plot = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                view.update(cx, |view, _| view.drawn_in = Some(bounds));
                let plot = view.read(cx).plot(bounds);
                paint_grid(&plot, bounds, &p, window, cx);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: plot.bounds,
                    }),
                    |window| {
                        if let Some(band) = bands.get(selected).filter(|it| it.kind.has_gain()) {
                            let zero = plot.y(0.0);
                            area(&plot.curve([band]), zero, p.soft_accent, window);
                        }
                        let audible = bands.iter().filter(|band| band.enabled);
                        let color = if is_on { p.accent } else { p.faint };
                        stroke(&plot.curve(audible), 2.4, color, window);
                    },
                );
                paint_nodes(&bands, selected, is_on, &plot, &p, window, cx);
                track(&view, &hitbox, window);
                listen(&view, &hitbox, plot, window);
            },
        )
        .size_full();
        div()
            .id("graph")
            .role(Role::Group)
            .aria_label("Equalizer curve")
            .track_focus(&self.focus)
            .reachable(cx)
            .rounded(px(4.0))
            .size_full()
            .child(plot)
    }
}

/// Everything but the left button: scrolling, right-clicks and the shape of the mouse pointer.
fn listen(view: &Entity<Graph>, hitbox: &Hitbox, plot: Plot, window: &mut Window) {
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &ScrollEvent, phase, window, cx| {
            if phase.bubble() && hitbox.should_handle_scroll(window) {
                cx.stop_propagation();
                view.update(cx, |view, cx| view.scrolled(event, &plot, cx));
            }
        }
    });
    window.on_mouse_event({
        let (view, hitbox) = (view.clone(), hitbox.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            let is_right = event.button == MouseButton::Right;
            if phase.bubble() && is_right && hitbox.is_hovered(window) {
                view.update(cx, |view, cx| {
                    if let Some(index) = view.band_at(event.position, &plot, cx) {
                        view.select(index, cx);
                        cx.emit(GraphEvent::Menu(event.position));
                    }
                });
            }
        }
    });
}

fn paint_grid(plot: &Plot, bounds: Bounds<Pixels>, p: &Palette, window: &mut Window, cx: &mut App) {
    let small = (11.0, FontWeight::NORMAL, p.faint);
    let inside = plot.bounds;
    for (hz, text) in GRID_HZ {
        let x = plot.x(hz).round();
        let align = match hz {
            LOWEST_HZ => TextAlign::Left,
            HIGHEST_HZ => TextAlign::Right,
            _ => TextAlign::Center,
        };
        if align == TextAlign::Center {
            let line = Bounds::new(point(x, inside.top()), size(px(1.0), inside.size.height));
            window.paint_quad(fill(line, p.line));
        }
        let at = point(x, bounds.bottom() - px(FOOTER / 2.0 - 1.0));
        label(text, at, align, small, window, cx);
    }
    let step = plot.range / 2.5;
    for line in -2..=2 {
        let db = line as f32 * step;
        let y = plot.y(db).round();
        let bar = Bounds::new(point(inside.left(), y), size(inside.size.width, px(1.0)));
        let color = if line == 0 { p.strong_line } else { p.line };
        window.paint_quad(fill(bar, color));
        let text = match line {
            1.. => format!("+{db:.0}"),
            0 => "0".into(),
            _ => format!("\u{2212}{:.0}", -db),
        };
        let at = point(inside.right() - px(8.0), y - px(9.0));
        label(text, at, TextAlign::Right, small, window, cx);
    }
}

fn paint_nodes(
    bands: &[Band],
    selected: usize,
    is_on: bool,
    plot: &Plot,
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let circle = |center: Point<Pixels>, radius: f32, inside: Hsla, border: Hsla| {
        let bounds = Bounds::centered_at(center, size(px(radius * 2.0), px(radius * 2.0)));
        quad(
            bounds,
            px(radius),
            inside,
            px(1.6),
            border,
            BorderStyle::Solid,
        )
    };
    let in_front = bands.get(selected).map(|band| (selected, band));
    let others = (bands.iter().enumerate()).filter(|(index, _)| *index != selected);
    for (index, band) in others.chain(in_front) {
        let center = plot.node(band);
        let color = if is_on && band.enabled {
            p.accent
        } else {
            p.faint
        };
        let text_color = if index == selected {
            window.paint_quad(circle(center, 17.0, p.soft_accent, transparent_black()));
            window.paint_quad(circle(center, NODE_RADIUS + 1.0, color, color));
            p.on_accent
        } else {
            window.paint_quad(circle(center, NODE_RADIUS, p.background, color));
            p.text
        };
        let style = (11.0, FontWeight::BOLD, text_color);
        let number = (index + 1).to_string();
        label(number, center, TextAlign::Center, style, window, cx);
    }
}

/// The spectrum behind the curve. A view of its own, so it can move without redrawing the graph.
pub struct Spectrum {
    monitor: Entity<Monitor>,
    footer: f32,
    _moved: Subscription,
}

impl Spectrum {
    pub fn new(monitor: Entity<Monitor>, has_labels: bool, cx: &mut Context<Self>) -> Spectrum {
        Spectrum {
            _moved: cx.observe(&monitor, |_, _, cx| cx.notify()),
            monitor,
            footer: if has_labels { FOOTER } else { 0.0 },
        }
    }
}

impl Render for Spectrum {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (monitor, footer) = (self.monitor.clone(), self.footer);
        canvas(
            |_, _, _| (),
            move |mut bounds, (), window, cx| {
                bounds.size.height -= px(footer);
                let monitor = monitor.read(cx);
                let shapes = [
                    (&monitor.before.spectrum, p.spectrum_before),
                    (&monitor.after.spectrum, p.spectrum_after),
                ];
                for (heights, color) in shapes {
                    if heights.iter().all(|height| *height < 0.002) {
                        continue;
                    }
                    let points = smooth(heights).map(|(part, height)| {
                        point(
                            bounds.left() + bounds.size.width * part,
                            bounds.bottom() - bounds.size.height * height,
                        )
                    });
                    area(&points.collect::<Vec<_>>(), bounds.bottom(), color, window);
                }
            },
        )
        .size_full()
    }
}

/// Every column mixed a little with its neighbours, with its place from 0 to 1.
fn smooth(heights: &[f32; COLUMNS]) -> impl Iterator<Item = (f32, f32)> {
    (0..COLUMNS).map(|column| {
        let before = heights[column.saturating_sub(1)];
        let after = heights[(column + 1).min(COLUMNS - 1)];
        let height = (before + 2.0 * heights[column] + after) / 4.0;
        (column as f32 / (COLUMNS - 1) as f32, height)
    })
}

/// A small picture of an EQ curve, for presets.
pub fn thumbnail(bands: &[Band], color: Hsla, line_width: f32) -> impl IntoElement + use<> {
    let bands = bands.to_vec();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let plot = Plot {
                bounds,
                range: 12.0,
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let audible = bands.iter().filter(|band| band.enabled);
                stroke(&plot.curve(audible), line_width, color, window);
            });
        },
    )
    .size_full()
}
