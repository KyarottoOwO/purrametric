//! Attaches to devices in a made-up registry and checks what is left afterwards.

use std::collections::BTreeMap;
use std::path::PathBuf;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, REG_OPTION_NON_VOLATILE,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOverridePredefKey,
};
use windows::core::{HSTRING, PCWSTR};

use super::*;
use crate::registry::{Key, Value, Values};

const DEVICES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
const EFFECTS: &str = r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects";
const MAKER: &str = "{11111111-0000-0000-0000-000000000001}";
const NEW_MAKER: &str = "{11111111-0000-0000-0000-000000000002}";
const MODE_EFFECT: &str = "{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6";
const ENDPOINT_EFFECT: &str = "{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},7";
const MODES: &str = "{D3993A3F-99C2-4402-B5EC-A92A0367664B},6";
const DEFAULT_MODE: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
const LASTING_ID: &str = "{9637B4B9-11EE-4C35-B43C-7B2452C993CC},1";
const EFFECTS_OFF: &str = "{1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E},5";
const HAS_GIVEN_UP: &str = "{B3F8FA53-0004-438E-9003-51A46E139BFC},32";

/// Stands in for the part of the registry that all users share, for this process alone.
struct MadeUpRegistry {
    path: HSTRING,
    root: HKEY,
    dll: PathBuf,
}

impl MadeUpRegistry {
    fn new() -> MadeUpRegistry {
        let name = format!("purrametric-setup-{}", std::process::id());
        let dll = std::env::temp_dir().join(name.clone() + ".dll");
        std::fs::write(&dll, "").unwrap();
        let path = HSTRING::from(format!(r"SOFTWARE\{name}"));
        let mut root = HKEY::default();
        // SAFETY: valid pointers; the key stays open for as long as it stands in.
        unsafe {
            let options = REG_OPTION_NON_VOLATILE;
            let class = PCWSTR::null();
            let result = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &path,
                None,
                class,
                options,
                KEY_ALL_ACCESS,
                None,
                &mut root,
                None,
            );
            result.ok().unwrap();
            RegOverridePredefKey(HKEY_LOCAL_MACHINE, Some(root))
                .ok()
                .unwrap();
        }
        Key::create(r"SOFTWARE\Classes\CLSID").unwrap();
        Key::create(&format!(r"{EFFECTS}\{MAKER}")).unwrap();
        MadeUpRegistry { path, root, dll }
    }
}

impl Drop for MadeUpRegistry {
    fn drop(&mut self) {
        // SAFETY: undoes what `new` did, once.
        unsafe {
            let _ = RegOverridePredefKey(HKEY_LOCAL_MACHINE, None);
            let _ = RegCloseKey(self.root);
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &self.path);
        }
        let _ = std::fs::remove_file(&self.dll);
    }
}

/// Everything below a key, under lower-case names.
fn contents(path: &str) -> BTreeMap<String, Vec<(String, Value)>> {
    let mut all = BTreeMap::new();
    let mut waiting = vec![path.to_owned()];
    while let Some(path) = waiting.pop() {
        let key = Key::open(&path).unwrap().unwrap();
        waiting.extend((key.subkeys().unwrap().iter()).map(|name| format!(r"{path}\{name}")));
        let values = key.values().unwrap();
        let values = values
            .iter()
            .map(|(name, value)| (name.to_lowercase(), value.clone()));
        let mut values: Vec<_> = values.collect();
        values.sort_by(|a, b| a.0.cmp(&b.0));
        all.insert(path, values);
    }
    all
}

struct Device {
    path: String,
    id: String,
}

fn add_device(flow: &str, number: u8, effects: &[(&str, Value)]) -> Device {
    let guid = format!("{{aaaaaaaa-0000-0000-0000-0000000000{number:02}}}");
    let path = format!(r"{DEVICES}\{flow}\{guid}");
    let properties = Key::create(&format!(r"{path}\Properties")).unwrap();
    let lasting_id = format!("{{bbbbbbbb-0000-0000-0000-0000000000{number:02}}}");
    properties
        .set(LASTING_ID, &Value::text(&lasting_id))
        .unwrap();
    if !effects.is_empty() {
        let key = Key::create(&format!(r"{path}\FxProperties")).unwrap();
        for (name, value) in effects {
            key.set(name, value).unwrap();
        }
    }
    let kind = if flow == "Render" { 0 } else { 1 };
    Device {
        path,
        id: format!("{{0.0.{kind}.00000000}}.{guid}"),
    }
}

fn effects_of(device: &Device) -> Values {
    let key = Key::open(&(device.path.clone() + r"\FxProperties")).unwrap();
    key.map(|key| key.values().unwrap()).unwrap_or_default()
}

#[test]
fn attaches_repairs_and_leaves_without_a_trace() {
    let registry = MadeUpRegistry::new();
    let speakers = add_device("Render", 1, &[]);
    let microphone = add_device(
        "Capture",
        2,
        &[
            (MODE_EFFECT, Value::text(MAKER)),
            (MODES, Value::list(&[DEFAULT_MODE])),
        ],
    );
    let silenced = add_device(
        "Render",
        3,
        &[
            (ENDPOINT_EFFECT, Value::text(MAKER)),
            (EFFECTS_OFF, Value::number(1)),
        ],
    );
    let before = contents("SOFTWARE");
    let devices = [&speakers, &microphone, &silenced];
    let ids = devices.map(|device| device.id.clone());
    let states = || ids.each_ref().map(|id| state(id));

    assert_eq!(attach(&ids), Err(Failure::NotInstalled));
    assert_eq!(contents("SOFTWARE"), before);

    install(&registry.dll).unwrap();
    assert_eq!(states(), [State::Detached; 3]);
    attach(&ids).unwrap();
    assert_eq!(states(), [State::Attached; 3]);
    let attached = contents(DEVICES);
    attach(&ids).unwrap();
    repair().unwrap();
    assert_eq!(
        contents(DEVICES),
        attached,
        "doing it again changes nothing"
    );

    detach(&ids[..1]).unwrap();
    assert_eq!(states()[0], State::Detached);
    assert!(effects_of(&speakers).is_empty());
    attach(&ids[..1]).unwrap();

    uninstall().unwrap();
    assert_eq!(contents("SOFTWARE"), before);
    assert_eq!(states(), [State::Detached; 3]);
    drop(registry);

    a_new_driver_or_a_new_id_can_be_repaired();
}

/// Not a test of its own, because there is one registry per process.
fn a_new_driver_or_a_new_id_can_be_repaired() {
    let registry = MadeUpRegistry::new();
    let microphone = add_device("Capture", 1, &[]);
    let speakers = add_device("Render", 2, &[]);
    install(&registry.dll).unwrap();
    attach(&[microphone.id.clone(), speakers.id.clone()]).unwrap();

    Key::create(&format!(r"{EFFECTS}\{NEW_MAKER}")).unwrap();
    let key = Key::open_for_values(&(microphone.path.clone() + r"\FxProperties")).unwrap();
    key.set(MODE_EFFECT, &Value::text(NEW_MAKER)).unwrap();
    key.set(MODES, &Value::list(&[DEFAULT_MODE])).unwrap();
    let properties = Key::open_for_values(&(microphone.path.clone() + r"\Properties")).unwrap();
    properties.set(HAS_GIVEN_UP, &Value::number(1)).unwrap();
    assert_eq!(state(&microphone.id), State::Damaged);

    registry::delete_tree(&speakers.path).unwrap();
    let renamed = add_device("Render", 3, &[]);
    let lasting_id = Value::text("{bbbbbbbb-0000-0000-0000-000000000002}");
    let properties = Key::open_for_values(&(renamed.path.clone() + r"\Properties")).unwrap();
    properties.set(LASTING_ID, &lasting_id).unwrap();
    assert_eq!(state(&renamed.id), State::Damaged);

    repair().unwrap();
    assert_eq!(state(&microphone.id), State::Attached);
    assert_eq!(state(&renamed.id), State::Attached);
    let properties = contents(&(microphone.path.clone() + r"\Properties"));
    assert_eq!(
        properties.values().next().unwrap().len(),
        1,
        "the failures are forgotten"
    );

    uninstall().unwrap();
    let expected = Some(Value::text(NEW_MAKER));
    assert_eq!(effects_of(&microphone).get(MODE_EFFECT).cloned(), expected);
    assert!(effects_of(&renamed).is_empty());
    let left = format!("{:?}", contents("SOFTWARE"));
    assert!(
        !left
            .to_lowercase()
            .contains(&slots::braced(&link::APO_CLASS).to_lowercase())
    );
}
