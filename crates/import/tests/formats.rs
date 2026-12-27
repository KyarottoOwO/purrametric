//! Whole files, as each program writes them.

use std::fs;
use std::path::{Path, PathBuf};

use chain::filter::Response;
use chain::{Band, Eq, FilterKind, Side, Slope};
use import::{Imported, read};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("purrametric-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn write(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn only_eq(imported: &Imported) -> &Eq {
    assert_eq!(imported.presets.len(), 1);
    &imported.presets[0].eq
}

fn heard(eq: &Eq, side: usize, freq: f64) -> f64 {
    let bands = eq.bands.iter().filter(|band| band.side.includes(side));
    Response::new(bands, 48_000.0).db_at(freq) + f64::from(eq.preamp)
}

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} is not {expected}"
    );
}

const AUTOEQ: &str = "Preamp: -6.2 dB
Filter 1: ON LSC Fc 105 Hz Gain 6.2 dB Q 0.70
Filter 2: ON PK Fc 180 Hz Gain -4.0 dB Q 0.56
Filter 3: ON HSC Fc 10000 Hz Gain 1.2 dB Q 0.70";

#[test]
fn autoeq_files_keep_every_number() {
    let folder = Folder::new("autoeq");
    let imported = read(&folder.write("Some phones ParametricEQ.txt", AUTOEQ)).unwrap();
    assert_eq!(imported.presets[0].name, "Some phones");
    assert_eq!(imported.left_out, Vec::<String>::new());
    let eq = only_eq(&imported);
    assert_eq!((eq.preamp, eq.auto_preamp), (-6.2, false));
    let expected = [
        Band::new(FilterKind::LowShelf, 105.0, 6.2, 0.7),
        Band::new(FilterKind::Bell, 180.0, -4.0, 0.56),
        Band::new(FilterKind::HighShelf, 10_000.0, 1.2, 0.7),
    ];
    assert_eq!(eq.bands, expected);
}

#[test]
fn graphic_curves_are_followed_on_both_sides() {
    let folder = Folder::new("graphic");
    let text = "Channel: L\nGraphicEQ: 25 6,5; 63 3; 160 0; 4000 0; 10000 3\n\
                Channel: 2\nGraphicEQ: 100 -5; 200 -5; 400 -2\n";
    let imported = read(&folder.write("Room GraphicEQ.txt", text)).unwrap();
    assert_eq!(imported.presets[0].name, "Room (graphic)");
    let eq = only_eq(&imported);
    for (side, freq, expected) in [
        (0, 63.0, 3.0),
        (0, 1000.0, 0.0),
        (0, 12_000.0, 3.0),
        (1, 150.0, -5.0),
        (1, 1000.0, -2.0),
        (1, 8000.0, -2.0),
    ] {
        assert_close(heard(eq, side, freq), expected, 0.7);
    }
}

#[test]
fn rew_exports_are_read_with_their_notes_around_them() {
    let folder = Folder::new("rew");
    let text = "Filter Settings file\r\n\r\nRoom EQ V5.20\r\nDated: 01-Jan-2024 17:20:32\r\n\r\n\
                Notes:Example\r\n\r\nEqualiser: Generic\r\nLeft\r\n\
                Filter  1: ON  PK       Fc   63,50 Hz  Gain  -5,00 dB  Q  4,000\r\n\
                Filter  2: ON  Modal    Fc   1.250 Hz  Gain   3,00 dB  Q  5,41  T60 target   100 ms\r\n\
                Filter  3: ON  None\r\n";
    let utf16: Vec<u8> = (std::iter::once(0xFEFF).chain(text.encode_utf16()))
        .flat_map(u16::to_le_bytes)
        .collect();
    let imported = read(&folder.write("Left speaker.txt", utf16)).unwrap();
    assert_eq!(imported.left_out, Vec::<String>::new());
    let expected = [
        Band::new(FilterKind::Bell, 63.5, -5.0, 4.0),
        Band::new(FilterKind::Bell, 1250.0, 3.0, 5.41),
    ];
    assert_eq!(only_eq(&imported).bands, expected);
}

#[test]
fn configurations_are_run_like_programs() {
    let folder = Folder::new("config");
    folder.write("left.txt", "Channel: L\nPreamp: -4 dB\nInclude: main.txt\n");
    let text = "# Filter 9: ON PK Fc 50 Hz Gain 9 dB Q 1
Preamp: -3 dB
  Preamp : -1,5 dB
Include: left.txt
Filter: ON HPQ Fc 40 Hz Q 0.541196
Filter: ON HPQ Fc 40 Hz Q 1.306563
Channel: R
Filter 1: ON PK Fc 900 Hz Gain 3 dB Q 1
Channel: C SUB
Filter 1: ON PK Fc 900 Hz Gain 3 dB Q 1
Channel: all
If: sampleRate == 44100
  If: 1
    Preamp: -20 dB
  EndIf:
Else:
  Preamp: -30 dB
EndIf:
If: 0
Preamp: -20 dB
ElseIf: 1
Filter 1: ON PK Fc 5000 Hz Gain 1 dB Q 1
EndIf:
Delay: 5 ms
Delay: 6 ms
VSTPlugin: Library some.dll
Filter: ON PK Fc 100 Hz Gain `gain` dB Q 1";
    let imported = read(&folder.write("main.txt", text)).unwrap();
    let eq = only_eq(&imported);
    assert_eq!(eq.preamp, -4.5);
    let kinds: Vec<_> = eq.bands.iter().map(|b| (b.kind, b.side, b.slope)).collect();
    let expected = [
        (FilterKind::LowCut, Side::Both, Slope::Db24),
        (FilterKind::Bell, Side::Right, Slope::Db12),
        (FilterKind::Bell, Side::Both, Slope::Db12),
        (FilterKind::HighShelf, Side::Left, Slope::Db12),
    ];
    assert_eq!(kinds, expected);
    assert_close(heard(eq, 0, 300.0), -8.5, 0.05);
    let left_out = [
        "another file it needs that couldn't be opened",
        "filters for surround speakers",
        "parts that depend on a condition",
        "delays",
        "VST plugins",
        "values that are calculated",
    ];
    assert_eq!(imported.left_out, left_out);
}

#[test]
fn every_device_gets_its_own_preset() {
    let folder = Folder::new("devices");
    let text = "Preamp: -2 dB
Device: Speakers {0.0.0.00000000}
Preamp: -3 dB
Device: Headphones
Filter: ON PK Fc 900 Hz Gain 3 dB Q 1
Device: all
Preamp: -1 dB";
    let imported = read(&folder.write("Both.txt", text)).unwrap();
    let found: Vec<_> = (imported.presets.iter())
        .map(|preset| {
            (
                preset.name.as_str(),
                preset.eq.preamp,
                preset.eq.bands.len(),
            )
        })
        .collect();
    let expected = [
        ("Both", -3.0, 0),
        ("Both, Speakers", -6.0, 0),
        ("Both, Headphones", -3.0, 1),
    ];
    assert_eq!(found, expected);
}

#[test]
fn peace_presets_sound_as_they_did() {
    let folder = Folder::new("peace");
    let text = "[General]\r\nPreAmp=-6\r\nPreAmp2=-2\r\nEcho Count=2\r\nBass Gain=5\r\n\
        [Speakers]\r\nSpeakerId0=0\r\nSpeakerTargets0=all\r\nSpeakerId1=1\r\nSpeakerTargets1=L\r\n\
        SpeakerId2=2\r\nSpeakerTargets2=R\r\n\
        [Frequencies]\r\nFrequency1=31.255\r\nFrequency2=80\r\nFrequency3=9000\r\nFrequency4=500\r\n\
        [Gains]\r\nGain1=4\r\nGain3=-3\r\n\
        [Qualities]\r\nQuality1=1.41\r\nQuality2=4\r\nQuality3=6\r\n\
        [Filters]\r\nFilter2=11\r\nFilter3=9\r\n\
        [Frequencies1]\r\nFrequency1=1000\r\n[Gains1]\r\nGain1=2.5\r\n[Disabled1]\r\nDisabled1=1\r\n";
    let imported = read(&folder.write("My sound.peace", text)).unwrap();
    assert_eq!(imported.presets[0].name, "My sound");
    assert_eq!(imported.left_out, ["echo"]);
    let eq = only_eq(&imported);
    assert_eq!(eq.preamp, -8.0);
    let found: Vec<_> = (eq.bands.iter())
        .map(|band| (band.kind, band.freq, band.gain, band.slope, band.enabled))
        .collect();
    let expected = [
        (FilterKind::LowShelf, 100.0, 5.0, Slope::Db12, true),
        (FilterKind::Bell, 31.255, 4.0, Slope::Db12, true),
        (FilterKind::LowCut, 80.0, 0.0, Slope::Db24, true),
        (FilterKind::HighShelf, 9000.0, -3.0, Slope::Db12, true),
        (FilterKind::Bell, 1000.0, 2.5, Slope::Db12, false),
        (FilterKind::HighShelf, 10.0, -2.0, Slope::Db12, true),
    ];
    assert_eq!(found, expected);
}

#[test]
fn nothing_breaks_on_garbage() {
    let folder = Folder::new("garbage");
    let mut noise = 7u32;
    let random: Vec<u8> = std::iter::repeat_with(|| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (noise >> 24) as u8
    })
    .take(50_000)
    .collect();
    let refused = |name: &str, content: &[u8]| read(&folder.write(name, content)).unwrap_err();
    assert_eq!(
        refused("random.txt", &random),
        "There are no equalizer settings in it."
    );
    refused("random.peace", &random);
    refused("empty.txt", b"");
    refused("huge.txt", &vec![b' '; 2 << 20]);
    refused(
        "many.txt",
        "Filter: ON PK Fc 50 Hz Gain 1 dB Q 1\n"
            .repeat(20_000)
            .as_bytes(),
    );
    refused("only delays.txt", b"Delay: 5 ms");
    refused("deep.txt", "If: x\n".repeat(100_000).as_bytes());
    assert!(read(Path::new(r"\\.\pipe\none")).is_err());
    assert!(read(&folder.0).is_err());

    // Every cut through valid files, so that lines end in all possible places.
    let whole =
        format!("{AUTOEQ}\nGraphicEQ: 20 -1; 30 2\nCopy: L=0.5*L R=-3dB*R\nDevice: a\nIf: 1\n");
    let peace = "[Frequencies]\nFrequency1=5e9\nFrequency2=80\n[Qualities]\nQuality2=1e9\n[Filters]\nFilter2=13\n[General]\nMuting=L\n";
    for (name, text) in [("cut.txt", whole.as_str()), ("cut.peace", peace)] {
        for end in 0..text.len() {
            let _ = read(&folder.write(name, &text[..end]));
        }
    }
}
