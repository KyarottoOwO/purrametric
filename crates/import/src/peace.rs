//! Reads the presets of Peace. It keeps sliders in a file like Windows' old .ini files and turns
//! them into lines for Equalizer APO, so this does the same.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::f64::consts::PI;
use std::path::Path;

use crate::apo::Config;
use crate::left_out;
use crate::text::leading_number;

/// Peace has had at most 31 for years, but presets with 93 are around.
const MAX_SLIDERS: usize = 99;
const DEFAULT_SPEAKERS: [&str; 9] = ["all", "L", "R", "C", "SUB", "RL", "RR", "SL", "SR"];
const DEFAULT_Q: f64 = 1.41;
const STEEPEST_ORDER: f64 = 64.0;

pub fn is_peace(path: &Path, text: &str) -> bool {
    let has_ending = (path.extension()).is_some_and(|ending| ending.eq_ignore_ascii_case("peace"));
    has_ending || (text.lines()).any(|line| line.trim().eq_ignore_ascii_case("[Frequencies]"))
}

/// Whether `text` turned out to be a preset.
pub fn run(config: &mut Config, path: &Path, text: &str) -> Result<bool, String> {
    let file = Sections::of(text);
    if !["frequencies", "general", "speakers", "commands"]
        .iter()
        .any(|name| file.0.contains_key(*name))
    {
        return Ok(false);
    }
    let mut lines = commands(&file, "0");
    if let Some(device) = file.text("general", "device") {
        lines += &format!("Device: {device}\n");
    }
    lines += &commands(&file, "2");
    report_effects(config, &file);
    lines += &effects(&file);
    for speaker in 0..=MAX_SLIDERS {
        let Some(targets) = targets_of(&file, speaker) else {
            break;
        };
        lines += &speaker_lines(&file, speaker, &targets);
    }
    lines += &commands(&file, "1");
    config.run(path, &lines)?;
    Ok(true)
}

/// The values of an .ini file by section and key, both in lowercase. The first of several equal
/// ones counts, as it does for Windows.
struct Sections(HashMap<String, HashMap<String, String>>);

impl Sections {
    fn of(text: &str) -> Sections {
        let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut current = None;
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[') {
                let name = name.split(']').next().unwrap_or(name).trim().to_lowercase();
                current = match sections.entry(name) {
                    Entry::Occupied(_) => None,
                    Entry::Vacant(place) => Some(place.insert_entry(HashMap::new()).into_mut()),
                };
            } else if let (Some(section), Some((key, value))) = (&mut current, line.split_once('='))
            {
                let key = key.trim().to_lowercase();
                (section.entry(key)).or_insert_with(|| without_quotes(value.trim()).to_owned());
            }
        }
        Sections(sections)
    }

    fn text(&self, section: &str, key: &str) -> Option<&str> {
        let value = self.0.get(section)?.get(key)?;
        (!value.is_empty()).then_some(value)
    }

    fn number(&self, section: &str, key: &str) -> Option<f64> {
        leading_number(self.text(section, key)?).map(|(value, _)| value)
    }

    fn general(&self, key: &str) -> f64 {
        self.number("general", key).unwrap_or(0.0)
    }
}

fn without_quotes(value: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(value)
}

/// What the user wrote for Equalizer APO themselves. Peace keeps tabs in place of line ends.
fn commands(file: &Sections, key: &str) -> String {
    match file.text("commands", key) {
        Some(lines) => lines.replace('\t', "\n") + "\n",
        None => String::new(),
    }
}

/// The channels a set of sliders is for, or `None` when there are no more sets.
fn targets_of(file: &Sections, speaker: usize) -> Option<String> {
    if file.number("speakers", "speakerid0").is_none() {
        return DEFAULT_SPEAKERS.get(speaker).map(|name| name.to_string());
    }
    file.number("speakers", &format!("speakerid{speaker}"))?;
    let targets = file.text("speakers", &format!("speakertargets{speaker}"));
    Some(targets.unwrap_or("all").to_owned())
}

fn report_effects(config: &mut Config, file: &Sections) {
    let is_on = |key: &&str| file.general(key) != 0.0;
    let mixes = [
        "stereo balance",
        "spatial balance",
        "reverse",
        "upmix",
        "downmix 5.1",
        "downmix 7.1",
        "stereo widening",
        "fake stereo",
        "crossfeed simulation",
        "swap speakers",
    ];
    let has_crossfeed = file.number("general", "crossfeed").is_some_and(|n| n < 1.0);
    let has_routing = file.text("general", "routing").is_some();
    let has_mid_side = file.0.contains_key("midside");
    let has_upmix = file.number("upmix", "upmix on").is_some_and(|n| n != 0.0);
    if mixes.iter().any(is_on) || has_crossfeed || has_routing || has_mid_side || has_upmix {
        config.leave_out(left_out::MIXING);
    }
    let delays = [
        "channels delay",
        "stereo shift",
        "spatial shift",
        "stereo expanding",
    ];
    if delays.iter().any(is_on) {
        config.leave_out(left_out::DELAYS);
    }
    if is_on(&"echo count") {
        config.leave_out(left_out::ECHO);
    }
    if file
        .number("surround", "surround on")
        .is_some_and(|n| n != 0.0)
    {
        config.leave_out(left_out::SURROUND);
    }
}

/// The effects that are only filters and levels.
fn effects(file: &Sections) -> String {
    // Peace turns the sound down by these shares of a boost.
    const BASS_ROOM: f64 = -0.4;
    const TREBLE_ROOM: f64 = -0.2;
    let mut lines = String::new();
    let is_muting = file.general("muting type") == 0.0;
    let muted = file.text("general", "muting").filter(|_| is_muting);
    for channel in muted.unwrap_or_default().split_whitespace() {
        lines += &format!("Copy: {channel}=0\n");
    }
    for (key, channel) in [("dampen left", "L"), ("dampen right", "R")] {
        if let Some(factor) = file.number("general", key).filter(|factor| *factor < 1.0) {
            lines += &format!("Copy: {channel}={factor}*{channel}\n");
        }
    }
    let mut shelf = |kind: &str, name: &str, channels: &str, default_freq: f64, room: f64| {
        let gain = file.general(&format!("{name} gain"));
        if gain != 0.0 {
            let freq = file.number("general", &format!("{name} frequency"));
            let freq = freq.unwrap_or(default_freq);
            lines += &format!("Channel: {channels}\nPreamp: {} dB\n", room * gain);
            lines += &format!("Filter: ON {kind} Fc {freq:.4} Hz Gain {gain} dB\n");
        }
    };
    let is_for_all = file.general("bass target") == 0.0;
    let bass_channels = if is_for_all { "all" } else { "SUB" };
    shelf("LS", "bass", bass_channels, 100.0, BASS_ROOM);
    shelf("HS", "treble", "all", 6000.0, TREBLE_ROOM);
    lines
}

fn speaker_lines(file: &Sections, speaker: usize, targets: &str) -> String {
    let suffix = match speaker {
        0 => String::new(),
        _ => speaker.to_string(),
    };
    let general = |key: &str| file.general(&format!("{key}{suffix}"));
    if general("off") != 0.0 {
        return String::new();
    }
    let mut lines = match targets.split_once('=') {
        Some((virtual_channel, _)) => format!("Copy: {targets}\nChannel: {virtual_channel}\n"),
        None => format!("Channel: {targets}\n"),
    };
    if general("delay") > 0.0 {
        lines += "Delay: 1 ms\n";
    }
    lines += &format!("Preamp: {} dB\n", general("preamp"));

    let sliders = (1..=MAX_SLIDERS).filter_map(|slider| Slider::read(file, &suffix, slider));
    if general("graphiceq") != 0.0 {
        let points: Vec<String> = sliders
            .map(|slider| format!("{} {}", slider.freq, slider.gain))
            .collect();
        if !points.is_empty() {
            lines += &format!("GraphicEQ: {};\n", points.join("; "));
        }
    } else {
        for slider in sliders {
            slider.write(&mut lines);
        }
    }
    lines
}

struct Slider {
    freq: f64,
    gain: f64,
    q: f64,
    kind: u32,
    is_on: bool,
}

impl Slider {
    fn read(file: &Sections, suffix: &str, slider: usize) -> Option<Slider> {
        let value = |section: &str, key: &str| {
            file.number(&format!("{section}{suffix}"), &format!("{key}{slider}"))
        };
        Some(Slider {
            freq: value("frequencies", "frequency").filter(|freq| *freq > 0.0)?,
            gain: value("gains", "gain").unwrap_or(0.0),
            q: value("qualities", "quality").unwrap_or(DEFAULT_Q),
            kind: value("filters", "filter").unwrap_or(0.0) as u32,
            is_on: value("disabled", "disabled").unwrap_or(0.0) == 0.0,
        })
    }

    fn write(&self, lines: &mut String) {
        let Slider { freq, gain, q, .. } = *self;
        let state = if self.is_on { "ON" } else { "OFF" };
        let mut write = |kind: &str, values: &str| {
            // Three decimals would be taken for thousands.
            *lines += &format!("Filter: {state} {kind} Fc {freq:.4} Hz {values}\n");
        };
        let has_gain = matches!(self.kind, 0 | 4 | 5 | 8 | 9 | 14..=17);
        if has_gain && gain == 0.0 {
            return;
        }
        let gain_and_q = format!("Gain {gain} dB Q {q}");
        match self.kind {
            0 => write("PK", &gain_and_q),
            1 => write("LPQ", &format!("Q {q}")),
            2 => write("HPQ", &format!("Q {q}")),
            3 => write("BP", &format!("Q {q}")),
            4 => write("LS", &format!("Gain {gain} dB")),
            5 => write("HS", &format!("Gain {gain} dB")),
            6 => write("NO", &format!("Q {q}")),
            7 => write("AP", &format!("Q {q}")),
            8 => write(&format!("LSC {q} dB"), &format!("Gain {gain} dB")),
            9 => write(&format!("HSC {q} dB"), &format!("Gain {gain} dB")),
            10..=13 => {
                let kind = if self.kind.is_multiple_of(2) {
                    "LPQ"
                } else {
                    "HPQ"
                };
                for q in cascade(q, self.kind >= 12) {
                    write(kind, &format!("Q {q}"));
                }
            }
            14 => write("LSC", &gain_and_q),
            15 => write("HSC", &gain_and_q),
            16 => write("LS", &gain_and_q),
            17 => write("HS", &gain_and_q),
            _ => write("unknown", ""),
        }
    }
}

/// The Q of every filter in a Butterworth or Linkwitz-Riley cut. For these Peace's Q is the order.
fn cascade(order: f64, is_linkwitz_riley: bool) -> Vec<f64> {
    let order = order.min(STEEPEST_ORDER);
    let butterworth = |order: f64, count: u32| {
        (1..=count).map(move |k| {
            let angle = PI * (2.0 * f64::from(k) + order - 1.0) / (2.0 * order);
            -0.5 / angle.cos()
        })
    };
    let pairs = (order / 2.0) as u32;
    if !is_linkwitz_riley {
        return butterworth(order, pairs).collect();
    }
    // Two Butterworth cuts of half the order; what is odd in both makes one filter with Q 0.5.
    let odd = (pairs % 2 == 1).then_some(0.5);
    let twice = butterworth(order / 2.0, pairs / 2).flat_map(|q| [q, q]);
    odd.into_iter().chain(twice).collect()
}
