//! An audio device in the registry, and what we changed about it.

use windows::core::Result;

use crate::log::note;
use crate::register;
use crate::registry::{self, Key, Value, Values};
use crate::slots::{self, Change, Flow, Found, Replaced, Store};

const DEVICES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
const EQUALIZER_APO: &str = r"SOFTWARE\EqualizerAPO\Child APOs";
pub const OWN_KEY: &str = r"SOFTWARE\Purrametric";

/// Stays the same when an update of Windows or a driver gives a device a new id.
const LASTING_ID: &str = "{9637b4b9-11ee-4c35-b43c-7b2452c993cc},1";
/// Changes whenever the device starts to work, which is when Windows reads its effects.
const ACTIVE_SINCE: &str = "{194ef948-7cdb-403e-9f47-19418f7b24fd},1";
/// Counts of failures of effects, and the mark for having turned them all off for that.
const FAILURES: &str = "{b3f8fa53-0004-438e-9003-51a46e139bfc}";
const HAS_GIVEN_UP: u32 = 32;
const FAILURE_COUNTS: [u32; 6] = [8, 9, 31, 33, 34, 35];

/// Windows' id of an audio device, such as `{0.0.1.00000000}.{…}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceId {
    pub flow: Flow,
    /// With its braces.
    pub guid: String,
}

impl DeviceId {
    /// Accepts nothing else, since the parts become names of keys.
    pub fn parse(id: &str) -> Option<DeviceId> {
        let (flow, guid) = match (
            id.strip_prefix(Flow::Playback.prefix()),
            id.strip_prefix(Flow::Recording.prefix()),
        ) {
            (Some(guid), _) => (Flow::Playback, guid),
            (_, Some(guid)) => (Flow::Recording, guid),
            _ => return None,
        };
        is_guid(guid).then(|| DeviceId {
            flow,
            guid: guid.to_owned(),
        })
    }

    pub fn full(&self) -> String {
        format!("{}{}", self.flow.prefix(), self.guid)
    }

    fn key(&self) -> String {
        format!(r"{DEVICES}\{}\{}", self.flow.key(), self.guid)
    }

    fn record_key(&self) -> String {
        format!(r"{OWN_KEY}\Devices\{}", self.guid)
    }

    /// All devices Windows ever knew, also those that aren't plugged in.
    pub fn all() -> Result<Vec<DeviceId>> {
        let mut all = Vec::new();
        for flow in [Flow::Playback, Flow::Recording] {
            let Some(key) = Key::open(&format!(r"{DEVICES}\{}", flow.key()))? else {
                continue;
            };
            let guids = key.subkeys()?.into_iter().filter(|name| is_guid(name));
            all.extend(guids.map(|guid| DeviceId { flow, guid }));
        }
        Ok(all)
    }
}

impl Flow {
    fn prefix(self) -> &'static str {
        match self {
            Flow::Playback => "{0.0.0.00000000}.",
            Flow::Recording => "{0.0.1.00000000}.",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Flow::Playback => "Render",
            Flow::Recording => "Capture",
        }
    }
}

fn is_guid(text: &str) -> bool {
    const SHAPE: &[u8] = b"{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}";
    text.len() == SHAPE.len()
        && (text.bytes().zip(SHAPE)).all(|(byte, shape)| match shape {
            b'x' => byte.is_ascii_hexdigit(),
            other => byte == *other,
        })
}

pub struct Endpoint {
    pub id: DeviceId,
    pub found: Found,
    has_effects_key: bool,
}

impl Endpoint {
    /// `None` when Windows doesn't know the device.
    pub fn load(id: &DeviceId) -> Result<Option<Endpoint>> {
        let path = id.key();
        if Key::open(&path)?.is_none() {
            return Ok(None);
        }
        let effects_key = Key::open(&(path.clone() + r"\FxProperties"))?;
        let effects = effects_key.as_ref().map(Key::values).transpose()?;
        let found = Found {
            flow: id.flow,
            effects: effects.unwrap_or_default(),
            properties: values_of(&(path + r"\Properties"))?,
            replaced: replaced_by_equalizer_apo(&id.guid)?,
        };
        Ok(Some(Endpoint {
            id: id.clone(),
            found,
            has_effects_key: effects_key.is_some(),
        }))
    }

    pub fn lasting_id(&self) -> Option<String> {
        self.found.properties.get(LASTING_ID)?.as_text()
    }

    pub fn is_registered(&self, class: &str) -> bool {
        register::is_effect_registered(class, &self.found.effects)
    }

    /// Makes the changes, after writing down how to undo them.
    pub fn change(&mut self, changes: Vec<Change>) -> Result<()> {
        let record = Record {
            lasting_id: self.lasting_id(),
            had_effects_key: self.has_effects_key,
            replaced: self.found.replaced.clone(),
            changes,
        };
        record.save(&self.id)?;
        self.apply(&record.changes)
    }

    /// Puts everything back as it was before us. False when there was nothing to do.
    pub fn restore(&mut self) -> Result<bool> {
        let record = Record::load(&self.id)?;
        let is_known = record.is_some();
        if !is_known && !slots::mentions_us(&self.found.effects) {
            return Ok(false);
        }
        let record = record.unwrap_or_default();
        let device = Found {
            replaced: record.replaced.clone(),
            ..self.found.clone()
        };
        let changes = slots::undo(&device, &record.changes, &|class| self.is_registered(class));
        self.apply(&changes)?;
        if is_known && !record.had_effects_key && self.found.effects.is_empty() {
            registry::delete_key(&(self.id.key() + r"\FxProperties"))?;
            self.has_effects_key = false;
        }
        registry::delete_tree(&self.id.record_key())?;
        Ok(true)
    }

    fn apply(&mut self, changes: &[Change]) -> Result<()> {
        for store in [Store::Effects, Store::Properties] {
            let mut changes = (changes.iter())
                .filter(|change| change.store == store)
                .peekable();
            if changes.peek().is_none() {
                continue;
            }
            let (name, values) = match store {
                Store::Effects => ("FxProperties", &mut self.found.effects),
                Store::Properties => ("Properties", &mut self.found.properties),
            };
            let key = Key::open_for_values(&format!(r"{}\{name}", self.id.key()))?;
            self.has_effects_key |= store == Store::Effects;
            for change in changes {
                note(&format!(
                    "{}: {name} {} = {:?}",
                    self.id.guid, change.name, change.after
                ));
                match &change.after {
                    Some(value) => {
                        key.set(&change.name, value)?;
                        values.set(&change.name, value.clone());
                    }
                    None => {
                        key.remove(&change.name)?;
                        values.remove(&change.name);
                    }
                }
            }
        }
        Ok(())
    }

    /// Effects that failed before, ours or others, no longer keep Windows from starting new ones.
    pub fn forgive_failures(&mut self) -> Result<()> {
        let name = |number| format!("{FAILURES},{number}");
        let has_given_up = self.found.properties.get(&name(HAS_GIVEN_UP));
        if has_given_up.and_then(Value::as_number).unwrap_or(0) == 0 {
            return Ok(());
        }
        let key = Key::open_for_values(&(self.id.key() + r"\Properties"))?;
        for number in FAILURE_COUNTS.into_iter().chain([HAS_GIVEN_UP]) {
            key.remove(&name(number))?;
            self.found.properties.remove(&name(number));
        }
        Ok(())
    }
}

pub fn active_since(id: &DeviceId) -> Option<Value> {
    let values = values_of(&(id.key() + r"\Properties")).ok()?;
    values.get(ACTIVE_SINCE).cloned()
}

fn values_of(path: &str) -> Result<Values> {
    let values = Key::open(path)?.map(|key| key.values()).transpose()?;
    Ok(values.unwrap_or_default())
}

fn replaced_by_equalizer_apo(guid: &str) -> Result<Replaced> {
    let values = values_of(&format!(r"{EQUALIZER_APO}\{guid}"))?;
    let class = |name| values.get(name)?.as_text().filter(|text| is_guid(text));
    Ok(Replaced {
        pre_mix: class("PreMixChild"),
        post_mix: class("PostMixChild"),
    })
}

/// How a device was before us, kept where only administrators can write.
#[derive(Default)]
pub struct Record {
    pub lasting_id: Option<String>,
    had_effects_key: bool,
    replaced: Replaced,
    changes: Vec<Change>,
}

const STORES: [(Store, &str); 2] = [
    (Store::Effects, "Effects"),
    (Store::Properties, "Properties"),
];

impl Record {
    fn save(&self, id: &DeviceId) -> Result<()> {
        let path = id.record_key();
        registry::delete_tree(&path)?;
        for (store, name) in STORES {
            let before = Key::create(&format!(r"{path}\Before\{name}"))?;
            let after = Key::create(&format!(r"{path}\After\{name}"))?;
            for change in self.changes.iter().filter(|change| change.store == store) {
                let or_nothing = |value: &Option<Value>| value.clone().unwrap_or(Value::NOTHING);
                before.set(&change.name, &or_nothing(&change.before))?;
                after.set(&change.name, &or_nothing(&change.after))?;
            }
        }
        let key = Key::create(&path)?;
        let texts = [
            ("LastingId", &self.lasting_id),
            ("PreMix", &self.replaced.pre_mix),
            ("PostMix", &self.replaced.post_mix),
        ];
        for (name, text) in texts {
            if let Some(text) = text {
                key.set(name, &Value::text(text))?;
            }
        }
        key.set("Flow", &Value::text(id.flow.key()))?;
        key.set("HadEffects", &Value::number(self.had_effects_key.into()))?;
        // Last, so that a record without it stands for a device that wasn't changed yet.
        key.set("IsComplete", &Value::number(1))
    }

    pub fn load(id: &DeviceId) -> Result<Option<Record>> {
        let path = id.record_key();
        let values = values_of(&path)?;
        if values.get("IsComplete").is_none() {
            return Ok(None);
        }
        let text = |name| values.get(name).and_then(Value::as_text);
        let mut changes = Vec::new();
        for (store, name) in STORES {
            let before = values_of(&format!(r"{path}\Before\{name}"))?;
            let after = values_of(&format!(r"{path}\After\{name}"))?;
            let something = |value: &Value| (*value != Value::NOTHING).then(|| value.clone());
            changes.extend(before.iter().map(|(name, value)| Change {
                store,
                name: name.to_owned(),
                before: something(value),
                after: after.get(name).and_then(something),
            }));
        }
        Ok(Some(Record {
            lasting_id: text("LastingId"),
            had_effects_key: values.get("HadEffects").and_then(Value::as_number) == Some(1),
            replaced: Replaced {
                pre_mix: text("PreMix"),
                post_mix: text("PostMix"),
            },
            changes,
        }))
    }

    /// The devices we changed, whether or not they still exist.
    pub fn devices() -> Result<Vec<DeviceId>> {
        let Some(key) = Key::open(&format!(r"{OWN_KEY}\Devices"))? else {
            return Ok(Vec::new());
        };
        let mut devices = Vec::new();
        for guid in key.subkeys()?.into_iter().filter(|name| is_guid(name)) {
            let values = values_of(&format!(r"{OWN_KEY}\Devices\{guid}"))?;
            let flow = values.get("Flow").and_then(Value::as_text);
            let flow = [Flow::Playback, Flow::Recording]
                .into_iter()
                .find(|known| flow.as_deref() == Some(known.key()));
            devices.extend(flow.map(|flow| DeviceId { flow, guid }));
        }
        Ok(devices)
    }

    pub fn delete(id: &DeviceId) -> Result<()> {
        registry::delete_tree(&id.record_key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_real_ids() {
        let id = "{0.0.1.00000000}.{aec77de5-1234-4F0E-9d3e-0123456789ab}";
        let parsed = DeviceId::parse(id).unwrap();
        assert_eq!(parsed.flow, Flow::Recording);
        assert_eq!(parsed.full(), id);
        for wrong in [
            "",
            "{aec77de5-1234-4f0e-9d3e-0123456789ab}",
            "{0.0.2.00000000}.{aec77de5-1234-4f0e-9d3e-0123456789ab}",
            "{0.0.1.00000000}.{aec77de5-1234-4f0e-9d3e-0123456789ab}\\x",
            "{0.0.1.00000000}.{..\\..\\..34-4f0e-9d3e-0123456789ab}",
        ] {
            assert_eq!(DeviceId::parse(wrong), None, "{wrong}");
        }
    }
}
