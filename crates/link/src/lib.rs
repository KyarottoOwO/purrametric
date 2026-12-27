//! Memory shared between the window, the plugin host and the APO inside Windows' audio engine.
//!
//! Two pieces per device:
//! - [`SettingsFile`]: what to do with the sound. A small mapped file, so the audio engine finds
//!   it again after a restart, before anyone signs in and without the app running.
//! - [`Live`]: the sound passing through, for the spectrum and for plugins. Only in memory.
//!
//! Everything shared is an atomic, so no process can make another one read a torn or invalid
//! value, and nobody ever waits for anybody.

mod live;
mod memory;
mod settings_file;

pub use live::{HOST_CHANNELS, Live, LiveShape, PluginReceive, PluginSend, Scope, TAP_FRAMES, Tap};
pub use memory::{Event, Wait};
pub use settings_file::SettingsFile;

/// The COM class of the APO. The DLL answers to it, and setup writes it into the registry.
pub const APO_CLASS: windows::core::GUID =
    windows::core::GUID::from_u128(0xc3fb6114_9357_4c13_9a2a_a0bcb48e25db);

/// The part of a device id that names its files and shared memory: the GUID at its end, or the
/// whole id with only safe characters when it has none.
pub fn device_key(device_id: &str) -> String {
    let last = device_id.rsplit("}.{").next().unwrap_or(device_id);
    last.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Names the settings of a microphone's sound on its way to a virtual one. The ones under
/// [`device_key`] are for the audio engine, which has to leave the sound alone then.
pub fn virtual_key(device_id: &str) -> String {
    device_key(device_id) + "-virtual"
}

#[cfg(test)]
mod tests {
    use super::device_key;

    #[test]
    fn device_keys_are_the_guid() {
        let id = "{0.0.1.00000000}.{AEC77DE5-1234-4f0e-9d3e-0123456789ab}";
        assert_eq!(device_key(id), "aec77de5-1234-4f0e-9d3e-0123456789ab");
        assert_eq!(
            device_key("{AEC77DE5-1234-4f0e-9d3e-0123456789ab}"),
            "aec77de5-1234-4f0e-9d3e-0123456789ab"
        );
        assert_eq!(device_key("..\\..\\evil"), "evil");
    }
}
