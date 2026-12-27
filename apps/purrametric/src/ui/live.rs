//! The moving parts next to the spectrum. Views of their own, so only they are redrawn.

use gpui::{prelude::*, *};

use crate::monitor::Monitor;
use crate::studio::Studio;
use crate::theme::palette;
use crate::ui::widgets::{icon, meter};

/// The last moments of sound, as they came in and as they went out.
pub struct Waves {
    studio: Entity<Studio>,
    monitor: Entity<Monitor>,
    _moved: Subscription,
}

impl Waves {
    pub fn new(studio: Entity<Studio>, monitor: Entity<Monitor>, cx: &mut Context<Self>) -> Waves {
        Waves {
            studio,
            _moved: cx.observe(&monitor, |_, _, cx| cx.notify()),
            monitor,
        }
    }
}

impl Render for Waves {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let monitor = self.monitor.read(cx);
        let before = wave(monitor.before.bars.iter().copied().collect(), p.faint);
        let is_live = self.studio.read(cx).is_selected(Studio::is_working);
        let color = if is_live { p.accent } else { p.faint };
        let after = wave(monitor.after.bars.iter().copied().collect(), color);
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(before)
            .child(icon("right", 15.0, p.faint))
            .child(after)
    }
}

fn wave(bars: Vec<f32>, color: Hsla) -> impl IntoElement {
    const SPACING: f32 = 4.0;
    const HEIGHT: f32 = 38.0;
    let width = bars.len() as f32 * SPACING;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for (index, level) in bars.iter().enumerate() {
                let half = (level.powf(1.6) * (HEIGHT / 2.0)).max(1.0);
                let x = bounds.left() + px(index as f32 * SPACING);
                let bar = Bounds::new(
                    point(x, bounds.center().y - px(half)),
                    size(px(2.0), px(half * 2.0)),
                );
                window.paint_quad(fill(bar, color).corner_radii(px(1.0)));
            }
        },
    )
    .w(px(width))
    .h(px(HEIGHT))
}

/// The level that comes out in the end.
pub struct OutputMeter {
    monitor: Entity<Monitor>,
    _moved: Subscription,
}

impl OutputMeter {
    pub fn new(monitor: Entity<Monitor>, cx: &mut Context<Self>) -> OutputMeter {
        OutputMeter {
            _moved: cx.observe(&monitor, |_, _, cx| cx.notify()),
            monitor,
        }
    }
}

impl Render for OutputMeter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        meter(self.monitor.read(cx).after.level, cx)
    }
}
