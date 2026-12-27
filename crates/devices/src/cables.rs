use std::collections::HashMap;

use chain::Flow;
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_DeviceDesc, PKEY_DeviceInterface_FriendlyName,
};
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IDeviceTopology, IMMDevice, PKEY_AudioEngine_DeviceFormat, WAVEFORMATEX,
    eCapture, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::Result;

use crate::adapter::{Adapter, adapter_of};
use crate::list::{enumerator, friendly_name, id_of, is_default_output, take_text, text};

/// A virtual cable: what is played into one end can be recorded from the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cable {
    /// The id of the end to play to.
    pub playback: String,
    /// Further ends whose sound comes out at the same recording end.
    pub other_playback: Vec<String>,
    /// The id of the end apps record from.
    pub recording: String,
    /// What apps call that end.
    pub microphone_name: String,
}

impl Cable {
    /// Everything that can be played to so that it comes out at the recording end.
    pub fn playback_ends(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.playback)
            .chain(&self.other_playback)
            .map(String::as_str)
    }

    pub fn takes(&self, playback_id: &str) -> bool {
        self.playback_ends().any(|id| id == playback_id)
    }
}

/// The virtual cables on this PC, the most usable first. Takes a moment, so keep it off the
/// window's thread.
///
/// Only drivers known to pass sound from one end to the other count. Many more look like cables,
/// but give their sound to an app of the vendor.
pub fn cables() -> Result<Vec<Cable>> {
    let enumerator = enumerator()?;
    let mut adapters: HashMap<String, Option<Behaviour>> = HashMap::new();
    let mut ends: HashMap<String, Vec<End>> = HashMap::new();
    for (flow, data_flow) in [(Flow::Playback, eRender), (Flow::Recording, eCapture)] {
        // SAFETY: COM calls on interfaces that live through the loop.
        unsafe {
            let found = enumerator.EnumAudioEndpoints(data_flow, DEVICE_STATE_ACTIVE)?;
            for index in 0..found.GetCount()? {
                let Ok(device) = found.Item(index) else {
                    continue;
                };
                let Some(end) = End::of_cable(&device, flow, &mut adapters) else {
                    continue;
                };
                ends.entry(end.adapter.clone()).or_default().push(end);
            }
        }
    }

    let mut cables = Vec::new();
    for (adapter, ends) in &ends {
        let is_raw = adapters[adapter] == Some(Behaviour::CopiesBytes);
        for (playback, recording) in pairs(ends) {
            if is_raw && !has_same_format(playback, recording) {
                continue;
            }
            let others = (ends.iter())
                .filter(|end| end.flow == Flow::Playback && end.id != playback.id)
                .filter(|end| leads_to(end, recording));
            let cable = Cable {
                playback: playback.id.clone(),
                other_playback: others.map(|end| end.id.clone()).collect(),
                recording: recording.id.clone(),
                microphone_name: recording.friendly_name.clone(),
            };
            // Playing into it would mix with everything else the PC plays.
            let is_default = is_default_output(&cable.playback);
            cables.push((is_default, is_raw, cable));
        }
    }
    cables.sort_by_cached_key(|(is_default, is_raw, cable)| {
        let name = cable.microphone_name.clone();
        (*is_default, *is_raw, name, cable.recording.clone())
    });
    Ok(cables.into_iter().map(|(_, _, cable)| cable).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behaviour {
    Converts,
    /// Whoever records gets the bytes as they were played, so both ends need the same format.
    CopiesBytes,
}

/// Beginnings of hardware ids.
const KNOWN_CABLES: [(&str, Behaviour); 3] = [
    ("VBAudioVACWDM", Behaviour::Converts),
    ("VirtualAudioCable_", Behaviour::Converts),
    (r"ROOT\SteamStreamingMicrophone", Behaviour::CopiesBytes),
];

/// How a cable's driver treats sound, or `None` for anything that isn't a cable.
fn behaviour(adapter: &Adapter, adapter_name: &str) -> Option<Behaviour> {
    if !adapter.is_software() {
        return None;
    }
    let known = KNOWN_CABLES.iter().find(|(prefix, _)| {
        (adapter.hardware_ids.iter()).any(|id| {
            id.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })
    });
    if let Some((_, behaviour)) = known {
        return Some(*behaviour);
    }
    // VB-Audio's other cables have ids of their own, but the name of a driver can't be changed.
    // Their mixers look the same and need their app.
    let name = adapter_name.to_ascii_lowercase();
    let is_mixer = name.contains("voicemeeter") || name.contains("matrix");
    if !adapter.provider.starts_with("VB-Audio") || is_mixer || !name.contains("cable") {
        return None;
    }
    Some(if name.contains("hi-fi") {
        Behaviour::CopiesBytes
    } else {
        Behaviour::Converts
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

/// One end of a cable.
#[derive(Clone, Debug)]
struct End {
    id: String,
    flow: Flow,
    /// As in the sound settings without the driver's name, such as "CABLE Input". People can
    /// change it.
    name: String,
    friendly_name: String,
    format: Option<Format>,
    /// The part of the driver behind this end; its last component tells the lines apart.
    filter: String,
    adapter: String,
}

impl End {
    /// Asks the device tree first, which is cheap, so that only cables cost the rest.
    ///
    /// # Safety
    /// COM must be running on this thread.
    unsafe fn of_cable(
        device: &IMMDevice,
        flow: Flow,
        adapters: &mut HashMap<String, Option<Behaviour>>,
    ) -> Option<End> {
        // SAFETY: COM calls on interfaces that live through them.
        unsafe {
            let id = id_of(device).ok()?;
            let adapter = adapter_of(&id)?;
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let known = adapters.entry(adapter.clone()).or_insert_with(|| {
                let name = text(&store, &PKEY_DeviceInterface_FriendlyName);
                behaviour(&Adapter::open(&adapter)?, &name)
            });
            (*known)?;
            Some(End {
                flow,
                name: text(&store, &PKEY_Device_DeviceDesc),
                friendly_name: friendly_name(&store),
                format: format(&store),
                filter: filter(device).unwrap_or_default(),
                adapter,
                id,
            })
        }
    }

    fn line_number(&self) -> Option<u32> {
        let marker = match self.flow {
            Flow::Playback => "_out",
            Flow::Recording => "_in",
        };
        let name = self.filter.rsplit('\\').next()?;
        let (_, rest) = name.split_once(marker)?;
        let digits = rest.find(|c: char| !c.is_ascii_digit());
        rest[..digits.unwrap_or(rest.len())].parse().ok()
    }
}

/// Pairs the ends of one driver. An end that matches nothing for sure is left out.
fn pairs(ends: &[End]) -> Vec<(&End, &End)> {
    let playing = || ends.iter().filter(|end| end.flow == Flow::Playback);
    let recording = || ends.iter().filter(|end| end.flow == Flow::Recording);
    let has_one_recording_end = recording().count() == 1;
    let mut pairs = Vec::new();
    for output in recording() {
        let rank = |input: &&End| {
            // VB-CABLE has another end for 16 channels, which can't be used at the same time.
            let is_special = input.name.contains("16ch");
            (is_special, input.format != output.format, input.id.clone())
        };
        let input = (playing()
            .filter(|input| leads_to(input, output))
            .min_by_key(rank))
        .or_else(|| playing().filter(|_| has_one_recording_end).min_by_key(rank));
        if let Some(input) = input {
            pairs.push((input, output));
        }
    }
    pairs
}

fn leads_to(input: &End, output: &End) -> bool {
    let has_same_filter = !input.filter.is_empty() && input.filter == output.filter;
    let has_same_number =
        input.line_number().is_some() && input.line_number() == output.line_number();
    has_same_filter || has_same_number || input.name == output.name
}

fn has_same_format(a: &End, b: &End) -> bool {
    a.format.is_some() && a.format == b.format
}

/// # Safety
/// COM must be running on this thread.
unsafe fn filter(device: &IMMDevice) -> Result<String> {
    // SAFETY: COM calls on interfaces that live through them; the text is freed by `take_text`.
    unsafe {
        let topology: IDeviceTopology = device.Activate(CLSCTX_ALL, None)?;
        let connected = topology.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        Ok(take_text(connected))
    }
}

/// # Safety
/// COM must be running on this thread.
unsafe fn format(store: &IPropertyStore) -> Option<Format> {
    // SAFETY: the union holds a blob when its type says so, and the blob belongs to the value,
    // which lives through the read.
    unsafe {
        let value = store.GetValue(&PKEY_AudioEngine_DeviceFormat).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let blob = inner.Anonymous.blob;
        let is_format = inner.vt == VT_BLOB
            && !blob.pBlobData.is_null()
            && blob.cbSize as usize >= size_of::<WAVEFORMATEX>();
        if !is_format {
            return None;
        }
        let format = blob.pBlobData.cast::<WAVEFORMATEX>().read_unaligned();
        Some(Format {
            channels: format.nChannels,
            sample_rate: format.nSamplesPerSec,
            bits: format.wBitsPerSample,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(flow: Flow, name: &str, filter: &str) -> End {
        End {
            id: format!("{flow:?} {name}"),
            flow,
            name: name.into(),
            friendly_name: format!("{name} (Test)"),
            format: Some(Format {
                channels: 2,
                sample_rate: 48_000,
                bits: 24,
            }),
            filter: format!(r"{{2}}.\\?\root#media#0000#{{6994ad04}}\{filter}"),
            adapter: String::new(),
        }
    }

    fn names(ends: &[End]) -> Vec<(&str, &str)> {
        (pairs(ends).iter())
            .map(|(input, output)| (input.name.as_str(), output.name.as_str()))
            .collect()
    }

    fn adapter(bus: &str, hardware_id: &str, provider: &str) -> Adapter {
        Adapter {
            bus: bus.into(),
            hardware_ids: vec![hardware_id.into()],
            provider: provider.into(),
        }
    }

    #[test]
    fn renamed_ends_still_pair_and_the_16_channel_end_comes_last() {
        let ends = [
            end(Flow::Playback, "CABLE In 16ch", "cable_out1_topo_e1"),
            end(Flow::Playback, "Voice bus", "cable_out1_topo_e1"),
            end(Flow::Recording, "Mikrofon", "cable_in1_topo_e2"),
        ];
        assert_eq!(names(&ends), [("Voice bus", "Mikrofon")]);
        assert!(leads_to(&ends[0], &ends[2]));
    }

    #[test]
    fn several_lines_pair_by_name_and_ambiguous_ones_not_at_all() {
        let lines = [
            end(Flow::Playback, "Line 1", "render_a"),
            end(Flow::Playback, "Line 2", "render_b"),
            end(Flow::Recording, "Line 2", "capture_b"),
            end(Flow::Recording, "Line 1", "capture_a"),
        ];
        assert_eq!(names(&lines), [("Line 2", "Line 2"), ("Line 1", "Line 1")]);
        let unclear = [
            end(Flow::Playback, "Bus A", "a"),
            end(Flow::Playback, "Bus B", "b"),
            end(Flow::Recording, "Mic 1", "c"),
            end(Flow::Recording, "Mic 2", "d"),
        ];
        assert!(pairs(&unclear).is_empty());
    }

    #[test]
    fn only_drivers_that_pass_sound_on_are_cables() {
        let vb = |name| behaviour(&adapter("ROOT", "SomeId", "VB-Audio Software"), name);
        assert_eq!(vb("VB-Audio Cable A"), Some(Behaviour::Converts));
        assert_eq!(vb("VB-Audio Hi-Fi Cable"), Some(Behaviour::CopiesBytes));
        assert_eq!(vb("VB-Audio Voicemeeter VAIO"), None);

        let of = |bus, id| behaviour(&adapter(bus, id, "Someone"), "Name with cable");
        assert_eq!(of("ROOT", "vbaudiovacwdm"), Some(Behaviour::Converts));
        assert_eq!(of("ROOT", r"ROOT\VEN_SSGG&DEV_0001"), None);
        assert_eq!(of("USB", "VBAudioVACWDM"), None);
    }
}
