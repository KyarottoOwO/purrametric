//! Writes presets to files for other people and other programs.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use chain::filter::Slope;
use chain::{Band, Eq, FilterKind, Preset, Side, store};

/// What files of ours end in. They hold the same as the ones in the presets folder.
pub const EXTENSION: &str = "purrametric";

/// The curve hardly depends on it, so the most common one does.
const ANY_SAMPLE_RATE: f64 = 48_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Keeps everything.
    Purrametric,
    /// Read by Equalizer APO, Peace and many others.
    EqualizerApo,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Purrametric => EXTENSION,
            Format::EqualizerApo => "txt",
        }
    }
}

pub fn write(path: &Path, preset: &Preset, format: Format) -> io::Result<()> {
    match format {
        Format::Purrametric => store::write_json(path, preset),
        Format::EqualizerApo => std::fs::write(path, apo_text(&preset.eq)),
    }
}

/// The lines have the form AutoEq uses, because that is what most programs were tried with.
fn apo_text(eq: &Eq) -> String {
    let mut text = String::new();
    let mut line = |line: std::fmt::Arguments| writeln!(text, "{line}\r").expect("a string grows");
    if !eq.enabled {
        return text;
    }
    line(format_args!(
        "Preamp: {:.2} dB",
        eq.effective_preamp(ANY_SAMPLE_RATE)
    ));
    let mut number = 0;
    let mut side = Side::Both;
    for band in &eq.bands {
        if band.side != side {
            side = band.side;
            line(format_args!("Channel: {}", channels(side)));
        }
        for filter in filters(&band.sanitized()) {
            number += 1;
            let state = if band.enabled { "ON" } else { "OFF" };
            line(format_args!("Filter {number}: {state} {filter}"));
        }
    }
    text
}

fn channels(side: Side) -> &'static str {
    match side {
        Side::Both => "all",
        Side::Left => "L",
        Side::Right => "R",
    }
}

/// Steep cuts become several filters, since the others only have gentle ones.
fn filters(band: &Band) -> Vec<String> {
    let Band { freq, gain, q, .. } = *band;
    let with_gain = |name| vec![format!("{name} Fc {freq:.1} Hz Gain {gain:.2} dB Q {q:.4}")];
    let without_gain = |name| vec![format!("{name} Fc {freq:.1} Hz Q {q:.4}")];
    let cut = |name| {
        if band.slope == Slope::Db12 {
            return without_gain(name);
        }
        (band.sections(ANY_SAMPLE_RATE).iter())
            .map(|section| format!("{name} Fc {freq:.1} Hz Q {:.4}", 1.0 / section.k))
            .collect()
    };
    match band.kind {
        FilterKind::Bell => with_gain("PK"),
        FilterKind::LowShelf => with_gain("LSC"),
        FilterKind::HighShelf => with_gain("HSC"),
        FilterKind::Notch => without_gain("NO"),
        FilterKind::BandPass => without_gain("BP"),
        FilterKind::LowCut => cut("HPQ"),
        FilterKind::HighCut => cut("LPQ"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use chain::filter::Response;
    use chain::{Noise, Pitch};

    use super::*;

    fn preset() -> Preset {
        let mut bands: Vec<Band> = (FilterKind::ALL.into_iter().enumerate())
            .map(|(i, kind)| Band::new(kind, 40.0 * 2.4f32.powi(i as i32), 4.0 - i as f32, 0.9))
            .collect();
        bands[0].slope = Slope::Db48;
        bands[4].slope = Slope::Db24;
        bands[5].enabled = false;
        bands[6].kind = FilterKind::Bell;
        bands[6].side = Side::Right;
        Preset {
            name: "Mine / 2".into(),
            eq: Eq {
                bands,
                ..Eq::default()
            },
            noise: Some(Noise::default()),
            pitch: Some(Pitch {
                enabled: true,
                semitones: 3.5,
            }),
        }
    }

    fn there_and_back(format: Format) -> Preset {
        let folder =
            std::env::temp_dir().join(format!("purrametric-export-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Mine").with_extension(format.extension());
        write(&path, &preset(), format).unwrap();
        let imported = crate::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(imported.left_out, Vec::<String>::new());
        let [preset] = <[Preset; 1]>::try_from(imported.presets).unwrap();
        preset
    }

    #[test]
    fn our_files_keep_everything() {
        assert_eq!(there_and_back(Format::Purrametric), preset());
    }

    #[test]
    fn files_for_equalizer_apo_sound_the_same() {
        let (before, after) = (preset().eq, there_and_back(Format::EqualizerApo).eq);
        for channel in 0..2 {
            let on_channel = |eq: &Eq| {
                let bands: Vec<Band> = (eq.bands.iter())
                    .filter(|band| band.side.includes(channel))
                    .copied()
                    .collect();
                Response::new(&bands, 48_000.0)
            };
            let (before, after) = (on_channel(&before), on_channel(&after));
            for freq in [20.0, 60.0, 110.0, 300.0, 900.0, 2500.0, 8000.0, 15_000.0] {
                let off = (before.db_at(freq) - after.db_at(freq)).abs();
                assert!(off < 0.02, "{off} dB at {freq} Hz");
            }
        }
        let preamps = [before, after].map(|eq| eq.effective_preamp(48_000.0));
        assert!((preamps[0] - preamps[1]).abs() < 0.02, "{preamps:?}");
    }
}
