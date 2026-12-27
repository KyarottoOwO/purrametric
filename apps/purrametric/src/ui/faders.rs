use chain::{Band, FilterKind};
use gpui::{prelude::*, *};

use crate::studio::Studio;
use crate::theme::{Palette, palette};
use crate::ui::drag::{Drag, DragPhase, DragTarget, track};
use crate::ui::graph::{Graph, label};
use crate::ui::keyboard::Reachable;

const HEADER: f32 = 26.0;
const FOOTER: f32 = 28.0;
const NARROWEST: f32 = 34.0;
const NORMAL_RANGE: f32 = 15.0;
const WIDE_RANGE: f32 = 30.0;
/// Where the sliders of a classic graphic equalizer sit.
const CLASSIC_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
];

/// The EQ as a slider for each band. Bands without a gain show as their shape.
pub struct Faders {
    studio: Entity<Studio>,
    graph: Entity<Graph>,
    dragged: Option<usize>,
    range: f32,
    _changed: [Subscription; 2],
}

impl Faders {
    pub fn new(studio: Entity<Studio>, graph: Entity<Graph>, cx: &mut Context<Self>) -> Faders {
        Faders {
            _changed: [
                cx.observe(&studio, |_, _, cx| cx.notify()),
                cx.observe(&graph, |_, _, cx| cx.notify()),
            ],
            studio,
            graph,
            dragged: None,
            range: NORMAL_RANGE,
        }
    }

    /// Gives an EQ without any sliders the ten classic ones. At 0 dB they do nothing yet.
    pub fn fill_if_empty(&mut self, cx: &mut Context<Self>) {
        self.studio.update(cx, |studio, cx| {
            if !studio.eq().bands.iter().any(|band| band.kind.has_gain()) {
                let octave_wide = std::f32::consts::SQRT_2;
                let new = CLASSIC_HZ.map(|hz| Band::new(FilterKind::Bell, hz, 0.0, octave_wide));
                studio.edit(cx, |chain| chain.eq.bands.extend(new));
            }
        });
    }

    fn set_gain(&mut self, index: usize, gain: f32, cx: &mut Context<Self>) {
        self.graph.update(cx, |graph, cx| {
            graph.select(index, cx);
            graph.edit_selected(cx, |band| band.gain = (gain * 10.0).round() / 10.0);
        });
    }
}

/// Bands from low to high, as they stand next to each other.
fn left_to_right(bands: &[Band]) -> Vec<usize> {
    let mut order = (0..bands.len()).collect::<Vec<_>>();
    order.sort_by(|a, b| bands[*a].freq.total_cmp(&bands[*b].freq));
    order
}

/// Where each slider is.
#[derive(Clone, Copy)]
struct Bank {
    bounds: Bounds<Pixels>,
    count: usize,
    range: f32,
}

impl Bank {
    fn width(&self) -> Pixels {
        self.bounds.size.width / self.count.max(1) as f32
    }

    fn middle(&self, place: usize) -> Pixels {
        self.bounds.left() + self.width() * (place as f32 + 0.5)
    }

    fn place(&self, x: Pixels) -> Option<usize> {
        let place = ((x - self.bounds.left()) / self.width()).floor();
        (place >= 0.0 && (place as usize) < self.count).then_some(place as usize)
    }

    fn slot(&self) -> (Pixels, Pixels) {
        let top = self.bounds.top() + px(HEADER + 8.0);
        (top, self.bounds.bottom() - px(FOOTER + 8.0))
    }

    fn y(&self, gain: f32) -> Pixels {
        let (top, bottom) = self.slot();
        let part = 0.5 - gain.clamp(-self.range, self.range) / (2.0 * self.range);
        top + (bottom - top) * part
    }

    fn gain(&self, y: Pixels) -> f32 {
        let (top, bottom) = self.slot();
        let part = ((y - top) / (bottom - top)).clamp(0.0, 1.0);
        (0.5 - part) * 2.0 * self.range
    }
}

impl DragTarget for Faders {
    fn is_dragging(&self) -> bool {
        self.dragged.is_some()
    }

    fn drag(&mut self, drag: Drag, _: &mut Window, cx: &mut Context<Self>) {
        let bands = self.studio.read(cx).eq().bands;
        let bank = Bank {
            bounds: drag.bounds,
            count: bands.len(),
            range: self.range,
        };
        match (drag.phase, self.dragged) {
            (DragPhase::Start, _) => {
                let Some(place) = bank.place(drag.position.x) else {
                    return;
                };
                let index = left_to_right(&bands)[place];
                self.graph.update(cx, |graph, cx| graph.select(index, cx));
                if !bands[index].kind.has_gain() {
                    return;
                }
                if drag.clicks == 2 {
                    self.set_gain(index, 0.0, cx);
                } else {
                    self.dragged = Some(index);
                    self.set_gain(index, bank.gain(drag.position.y), cx);
                }
            }
            (DragPhase::Move, Some(index)) => {
                self.set_gain(index, bank.gain(drag.position.y), cx);
            }
            (DragPhase::End, _) => self.dragged = None,
            _ => {}
        }
        cx.notify();
    }
}

impl Render for Faders {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let eq = studio.eq();
        let is_on = eq.enabled && studio.is_selected(Studio::is_working);
        let bands = eq.bands;
        let selected = self.graph.read(cx).selected();
        if self.dragged.is_none() {
            let is_high = |band: &Band| band.kind.has_gain() && band.gain.abs() > NORMAL_RANGE;
            self.range = if bands.iter().any(is_high) {
                WIDE_RANGE
            } else {
                NORMAL_RANGE
            };
        }
        let range = self.range;
        div()
            .id("faders")
            .role(Role::Group)
            .aria_label("Equalizer sliders")
            .track_focus(&self.graph.focus_handle(cx))
            .reachable(cx)
            .rounded(px(4.0))
            .size_full()
            .overflow_x_scroll()
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    {
                        let bands = bands.clone();
                        move |bounds, hitbox, window, cx| {
                            let bank = Bank {
                                bounds,
                                count: bands.len(),
                                range,
                            };
                            for (place, index) in left_to_right(&bands).into_iter().enumerate() {
                                let band = &bands[index];
                                let is_selected = index == selected;
                                let is_on = is_on && band.enabled;
                                paint(&bank, place, band, (is_selected, is_on), &p, window, cx);
                            }
                            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                            track(&view, &hitbox, window);
                        }
                    },
                )
                .h_full()
                .w_full()
                .min_w(px(NARROWEST * bands.len() as f32)),
            )
    }
}

fn paint(
    bank: &Bank,
    place: usize,
    band: &Band,
    (is_selected, is_on): (bool, bool),
    p: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let x = bank.middle(place);
    let (top, bottom) = bank.slot();
    let bar = |from: Pixels, to: Pixels, color: Hsla| {
        let area = Bounds::from_corners(point(x - px(2.0), from), point(x + px(2.0), to));
        fill(area, color).corner_radii(px(2.0))
    };
    if is_selected {
        let column = Bounds::new(
            point(x - bank.width() / 2.0 + px(1.0), bank.bounds.top()),
            size(bank.width() - px(2.0), bank.bounds.size.height),
        );
        window.paint_quad(fill(column, p.soft_accent.opacity(0.5)).corner_radii(px(6.0)));
    }
    let head = point(x, bank.bounds.top() + px(HEADER / 2.0));
    let foot = point(x, bank.bounds.bottom() - px(FOOTER / 2.0));
    let muted = (12.0, FontWeight::NORMAL, p.muted);
    label(
        short_hz(band.freq),
        foot,
        TextAlign::Center,
        muted,
        window,
        cx,
    );
    if !band.kind.has_gain() {
        let faint = (11.0, FontWeight::NORMAL, p.faint);
        let name = match band.kind {
            FilterKind::LowCut | FilterKind::HighCut => "cut",
            FilterKind::Notch => "notch",
            _ => "band",
        };
        label(name, head, TextAlign::Center, faint, window, cx);
        window.paint_quad(bar(top, bottom, p.line));
        return;
    }
    let color = if is_on { p.accent } else { p.faint };
    let is_flat = band.gain == 0.0;
    let gain = match band.gain {
        gain if gain > 0.0 => format!("+{gain:.1}"),
        gain if gain < 0.0 => format!("\u{2212}{:.1}", -gain),
        _ => "0.0".into(),
    };
    let gain_style = (
        12.0,
        FontWeight::NORMAL,
        if is_flat { p.faint } else { p.text },
    );
    label(gain, head, TextAlign::Center, gain_style, window, cx);
    let (y, zero) = (bank.y(band.gain), bank.y(0.0));
    window.paint_quad(bar(top, bottom, p.strong_line));
    window.paint_quad(bar(y.min(zero), y.max(zero), color));
    let around = Bounds::centered_at(point(x, y), size(px(36.0), px(22.0)));
    let handle = Bounds::centered_at(point(x, y), size(px(30.0), px(16.0)));
    let groove = Bounds::centered_at(point(x, y), size(px(16.0), px(2.0)));
    window.paint_quad(fill(around, p.background).corner_radii(px(7.0)));
    window.paint_quad(fill(handle, if is_on { p.text } else { p.muted }).corner_radii(px(5.0)));
    window.paint_quad(fill(groove, p.background).corner_radii(px(1.0)));
}

/// "63", "1k" and "2.5k".
pub fn short_hz(hz: f32) -> String {
    if hz < 1000.0 {
        return format!("{hz:.0}");
    }
    let thousands = (hz / 100.0).round() / 10.0;
    if thousands.fract() == 0.0 {
        format!("{thousands:.0}k")
    } else {
        format!("{thousands:.1}k")
    }
}

#[cfg(test)]
mod tests {
    use super::short_hz;

    #[test]
    fn frequencies_are_short() {
        assert_eq!(short_hz(62.5), "62");
        assert_eq!(short_hz(1000.0), "1k");
        assert_eq!(short_hz(2540.0), "2.5k");
        assert_eq!(short_hz(16_000.0), "16k");
    }
}
