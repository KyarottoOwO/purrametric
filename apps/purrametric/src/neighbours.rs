//! Other programs that change the sound of the same devices.

use std::mem::size_of_val;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PWSTR};

/// The class ids of the audio parts of programs people have to turn off themselves. The ones of
/// Equalizer APO are from its RegistryHelper.h.
const KNOWN: [(&str, &str); 2] = [
    ("{EACD2258-FCAC-4FF4-B36D-419E924A6D79}", "Equalizer APO"),
    ("{EC1CC9CE-FAED-4822-828A-82A81A6F018F}", "Equalizer APO"),
];
const MAX_VALUES: u32 = 500;

/// The name of a program whose effects are set up on this device too.
pub fn on_device(device_id: &str) -> Option<&'static str> {
    let effects = Key::open(&effects_key(device_id)?)?;
    let name_of = |value: String| {
        let value = value.to_uppercase();
        (KNOWN.iter()).find_map(|(class, name)| value.contains(class).then_some(*name))
    };
    (0..MAX_VALUES)
        .map_while(|index| effects.value(index))
        .find_map(name_of)
}

/// Ids look like "{0.0.1.00000000}.{…}". The third number is 1 for recording devices.
fn effects_key(device_id: &str) -> Option<String> {
    let (kind, id) = device_id.split_once("}.")?;
    let flow = match kind {
        kind if kind.starts_with("{0.0.0.") => "Render",
        kind if kind.starts_with("{0.0.1.") => "Capture",
        _ => return None,
    };
    let audio = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
    Some(format!(r"{audio}\{flow}\{id}\FxProperties"))
}

struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Option<Key> {
        let mut key = HKEY::default();
        // SAFETY: the path is a valid string and the key is closed when this is dropped.
        let result = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(path),
                None,
                KEY_READ | KEY_WOW64_64KEY,
                &mut key,
            )
        };
        (result == ERROR_SUCCESS).then_some(Key(key))
    }

    /// The text of a value, empty when it is too long to be a class id or a few. `None` after
    /// the last one.
    fn value(&self, index: u32) -> Option<String> {
        const LONGEST_NAME: usize = 256;
        const LONGEST_TEXT: usize = 1024;
        let mut name = [0u16; LONGEST_NAME];
        let mut text = [0u16; LONGEST_TEXT];
        let mut name_length = LONGEST_NAME as u32;
        let mut size = size_of_val(&text) as u32;
        // SAFETY: both buffers are as long as their lengths say.
        let result = unsafe {
            RegEnumValueW(
                self.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_length,
                None,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        match result {
            ERROR_SUCCESS => {
                let used = (size as usize / 2).min(LONGEST_TEXT);
                Some(String::from_utf16_lossy(&text[..used]))
            }
            windows::Win32::Foundation::ERROR_MORE_DATA => Some(String::new()),
            _ => None,
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is open and ours.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::effects_key;

    #[test]
    fn effects_are_looked_up_where_windows_keeps_them() {
        let key = effects_key("{0.0.1.00000000}.{aa}").unwrap();
        assert!(key.ends_with(r"MMDevices\Audio\Capture\{aa}\FxProperties"));
        assert!(
            effects_key("{0.0.0.00000000}.{aa}")
                .unwrap()
                .contains("Render")
        );
        assert_eq!(effects_key("something else"), None);
    }
}
