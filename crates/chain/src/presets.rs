//! The presets that come with the app.

use std::f32::consts::FRAC_1_SQRT_2;

use crate::filter::{Band, FilterKind::*, Slope};
use crate::model::{Eq, Preset};

pub fn built_in() -> Vec<Preset> {
    let low_cut = |freq| Band::new(LowCut, freq, 0.0, FRAC_1_SQRT_2).with_slope(Slope::Db24);
    let shelf = |kind, freq, gain| Band::new(kind, freq, gain, FRAC_1_SQRT_2);
    let bell = |freq, gain, q| Band::new(Bell, freq, gain, q);
    let preset = |name: &str, bands: Vec<Band>| Preset {
        name: name.into(),
        eq: Eq {
            bands,
            ..Eq::default()
        },
        noise: None,
        pitch: None,
    };
    vec![
        preset("Flat", Vec::new()),
        preset(
            "Clear voice",
            vec![
                low_cut(80.0),
                shelf(LowShelf, 150.0, 2.0),
                bell(340.0, -4.5, 1.4),
                bell(2900.0, 4.0, 0.9),
                bell(6600.0, -3.0, 3.2),
                shelf(HighShelf, 11_000.0, 3.5),
            ],
        ),
        preset(
            "Deep voice",
            vec![
                low_cut(55.0),
                shelf(LowShelf, 180.0, 6.0),
                bell(450.0, -4.0, 1.0),
                bell(3200.0, 2.5, 1.0),
                shelf(HighShelf, 8000.0, -2.0),
            ],
        ),
        preset(
            "Broadcast",
            vec![
                low_cut(70.0),
                bell(130.0, 4.5, 1.1),
                bell(400.0, -4.0, 0.9),
                bell(4600.0, 4.5, 0.8),
                shelf(HighShelf, 12_000.0, 2.5),
            ],
        ),
        preset(
            "Phone call",
            vec![
                Band::new(LowCut, 300.0, 0.0, FRAC_1_SQRT_2).with_slope(Slope::Db48),
                bell(1700.0, 4.0, 0.8),
                Band::new(HighCut, 3400.0, 0.0, FRAC_1_SQRT_2).with_slope(Slope::Db48),
            ],
        ),
        preset(
            "Bass boost",
            vec![shelf(LowShelf, 110.0, 7.0), bell(300.0, -1.5, 1.0)],
        ),
        preset(
            "Late night",
            vec![
                shelf(LowShelf, 200.0, -6.0),
                bell(2300.0, 3.0, 0.7),
                shelf(HighShelf, 9000.0, -4.0),
            ],
        ),
        preset(
            "Footsteps",
            vec![
                shelf(LowShelf, 140.0, -5.0),
                bell(2600.0, 5.5, 0.8),
                shelf(HighShelf, 9000.0, 1.5),
            ],
        ),
        preset(
            "10 sliders",
            [
                31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
            ]
            .map(|freq| bell(freq, 0.0, 1.41))
            .to_vec(),
        ),
    ]
}
