//! Decides what has to change on an audio device so that Windows sends its sound through our
//! audio part, and what puts everything back.

use link::APO_CLASS;
use windows::Win32::Media::KernelStreaming::{
    AUDIO_SIGNALPROCESSINGMODE_COMMUNICATIONS, AUDIO_SIGNALPROCESSINGMODE_DEFAULT,
    AUDIO_SIGNALPROCESSINGMODE_SPEECH,
};
use windows::core::GUID;

use crate::registry::{Value, Values};

/// The places for effects. 1 and 2 are from before Windows 8.1, 5 to 12 hold one effect each, and
/// 13 to 20 are the same ones again for several effects. A single effect hides the list.
const PLACES: [u32; 18] = [
    1, 2, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
];
const NEW_PLACES: [u32; 6] = [5, 6, 7, 13, 14, 15];

const ARE_EFFECTS_OFF: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
const TITLE: &str = "{b725f130-47ef-101a-a5f1-02608c9eebac},10";
/// Which of several sets of effects somebody picked in Windows' settings.
const CHOSEN_PACK: &str = "{c876062a-a276-4ed6-b15b-3962e69007f8},2";
/// The set that is made of the places above.
const PACK_OF_PLACES: &str = "{00d5b26c-4d0f-4a83-bb69-c2f12dc5fb10}";
/// Windows merges the two sides of a Bluetooth headset into one device.
const IS_MERGED_BLUETOOTH: &str = "{b3f8fa53-0004-438e-9003-51a46e139bfc},41";

const EQUALIZER_APO_PRE_MIX: &str = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}";
const EQUALIZER_APO_POST_MIX: &str = "{EC1CC9CE-FAED-4822-828A-82A81A6F018F}";
const NOBODY: &str = "{00000000-0000-0000-0000-000000000000}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Playback,
    Recording,
}

/// Where in Windows' chain of effects the sound passes through us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    /// Behind the mix of everything that plays.
    Endpoint,
    /// Between the device and the apps that use it in the same way, such as for calls.
    Mode,
    /// The only shared place of drivers from before Windows 8.1.
    Old,
}

/// Which of a device's two keys a value is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    Effects,
    Properties,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub store: Store,
    pub name: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// The effects Equalizer APO stands in for. It runs them itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replaced {
    pub pre_mix: Option<String>,
    pub post_mix: Option<String>,
}

/// What the registry says about a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub flow: Flow,
    pub effects: Values,
    pub properties: Values,
    pub replaced: Replaced,
}

/// The id of a class as it is written in the registry.
pub fn braced(id: &GUID) -> String {
    format!("{{{id:?}}}")
}

/// Whether Windows can start this effect.
pub type IsRegistered<'a> = &'a dyn Fn(&str) -> bool;

fn place(number: u32) -> String {
    format!("{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},{number}")
}

/// Holds the kinds of streams an effect is for.
fn modes(number: u32) -> String {
    format!("{{d3993a3f-99c2-4402-b5ec-a92a0367664b}},{number}")
}

fn is_same(class: &str, other: &str) -> bool {
    class.eq_ignore_ascii_case(other)
}

fn is_on(value: Option<&Value>) -> bool {
    value.and_then(Value::as_number).is_some_and(|n| n != 0)
}

/// The numbers of a position's single effect and its list. Its modes have the former, too.
fn places_of(position: Position) -> (u32, Option<u32>) {
    match position {
        Position::Endpoint => (7, Some(15)),
        Position::Mode => (6, Some(14)),
        Position::Old => (2, None),
    }
}

/// Those that can work, the best one first.
pub fn candidates(device: &Found) -> Vec<Position> {
    let effects = device.effects_without_equalizer_apo();
    let has = |numbers: &[u32]| numbers.iter().any(|n| effects.get(&place(*n)).is_some());
    let does_driver_mix = has(&[7]) && effects.get(&modes(7)).is_none();
    let is_merged = device.properties.get(IS_MERGED_BLUETOOTH).is_some();

    let new_ones: &[Position] = match device.flow {
        // Behind everything, noise suppression would also reach apps that asked for raw sound.
        Flow::Recording => &[Position::Mode],
        Flow::Playback if does_driver_mix => &[Position::Mode],
        Flow::Playback if is_merged => &[Position::Mode, Position::Endpoint],
        Flow::Playback => &[Position::Endpoint, Position::Mode],
    };
    // Windows ignores the old places as soon as one of the new ones is used.
    let is_old = has(&[1, 2]) && !has(&NEW_PLACES);
    let old_one = is_old.then_some(Position::Old);
    old_one
        .into_iter()
        .chain(new_ones.iter().copied())
        .collect()
}

/// What to write to have the sound pass through us, behind any effects of the device's maker.
/// Equalizer APO is left out: with both, the sound would be changed twice.
pub fn plan(device: &Found, position: Position, is_registered: IsRegistered) -> Vec<Change> {
    let us = braced(&APO_CLASS);
    let mut effects = device.effects_without_equalizer_apo();
    if is_on(effects.get(ARE_EFFECTS_OFF)) {
        // Somebody didn't want the maker's effects, so only ours come back.
        for number in PLACES {
            effects.remove(&place(number));
        }
        effects.set(ARE_EFFECTS_OFF, Value::number(0));
    }

    let (single, list) = places_of(position);
    let others = others_at(&effects, single, list, is_registered);
    match list {
        Some(list) if !others.is_empty() => {
            // From the apps to the device, so the maker's effects have to be on the device's side
            // of ours for recording, and on the apps' side for playback.
            let chain = match device.flow {
                Flow::Playback => [others, vec![us]].concat(),
                Flow::Recording => [vec![us], others].concat(),
            };
            effects.set(&place(list), Value::list(&chain));
            effects.remove(&place(single));
        }
        Some(_) => {
            effects.set(&modes(single), Value::list(&modes_for(device.flow)));
            effects.set(&place(single), Value::text(&us));
        }
        None => effects.set(&place(single), Value::text(&us)),
    }
    if device.effects.is_empty() {
        effects.set(TITLE, Value::text("Purrametric"));
    }

    let mut properties = device.properties.clone();
    if is_other_pack_chosen(&properties) {
        properties.set(CHOSEN_PACK, Value::text(PACK_OF_PLACES));
    }
    changes_to(device, &effects, &properties)
}

/// The effects that run at a position. One that Windows can't start would take the whole list
/// down with it, so those are left out.
fn others_at(
    effects: &Values,
    single: u32,
    list: Option<u32>,
    is_registered: IsRegistered,
) -> Vec<String> {
    if effects.get(&modes(single)).is_none() {
        return Vec::new();
    }
    let listed = || effects.get(&place(list?))?.as_list();
    let mut others = match effects.get(&place(single)) {
        Some(value) => value.as_text().into_iter().collect(),
        None => listed().unwrap_or_default(),
    };
    others.retain(|class| !is_same(class, NOBODY) && is_registered(class));
    others
}

fn modes_for(flow: Flow) -> Vec<String> {
    let modes: &[GUID] = match flow {
        Flow::Playback => &[AUDIO_SIGNALPROCESSINGMODE_DEFAULT],
        Flow::Recording => &[
            AUDIO_SIGNALPROCESSINGMODE_DEFAULT,
            AUDIO_SIGNALPROCESSINGMODE_COMMUNICATIONS,
            AUDIO_SIGNALPROCESSINGMODE_SPEECH,
        ],
    };
    modes.iter().map(braced).collect()
}

fn is_other_pack_chosen(properties: &Values) -> bool {
    let chosen = properties.get(CHOSEN_PACK).and_then(Value::as_text);
    chosen.is_some_and(|pack| {
        !pack.is_empty() && !is_same(&pack, NOBODY) && !is_same(&pack, PACK_OF_PLACES)
    })
}

/// Whether the sound passes through us, going by the registry alone.
pub fn is_in_place(device: &Found) -> bool {
    let us = braced(&APO_CLASS);
    let default_mode = braced(&AUDIO_SIGNALPROCESSINGMODE_DEFAULT);
    let effects = &device.effects;
    let includes = |value: Option<&Value>, wanted: &str| {
        let list = value.and_then(Value::as_list).unwrap_or_default();
        list.iter().any(|item| is_same(item, wanted))
    };
    let is_at = |position| {
        let (single, list) = places_of(position);
        let is_there = match (effects.get(&place(single)), list) {
            (Some(value), _) => value.as_text().is_some_and(|class| is_same(&class, &us)),
            (None, Some(list)) => includes(effects.get(&place(list)), &us),
            (None, None) => false,
        };
        is_there && (list.is_none() || includes(effects.get(&modes(single)), &default_mode))
    };
    let has_new = NEW_PLACES.iter().any(|n| effects.get(&place(*n)).is_some());
    let is_there = match (has_new, device.flow) {
        (false, _) => is_at(Position::Old),
        (true, Flow::Playback) => is_at(Position::Endpoint) || is_at(Position::Mode),
        (true, Flow::Recording) => is_at(Position::Mode),
    };
    is_there && !is_on(effects.get(ARE_EFFECTS_OFF)) && !is_other_pack_chosen(&device.properties)
}

/// Whether anything points to us, working or not.
pub fn mentions_us(effects: &Values) -> bool {
    let mut without = effects.clone();
    replace(&mut without, &braced(&APO_CLASS), None);
    without != *effects
}

/// What to write to have everything as before `made` was done. Values that somebody changed in
/// the meantime, such as a new driver, stay, except that they no longer mention us.
pub fn undo(device: &Found, made: &[Change], is_registered: IsRegistered) -> Vec<Change> {
    let (mut effects, mut properties) = (device.effects.clone(), device.properties.clone());
    for change in made {
        let values = match change.store {
            Store::Effects => &mut effects,
            Store::Properties => &mut properties,
        };
        if values.get(&change.name) == change.after.as_ref() {
            match &change.before {
                Some(value) => values.set(&change.name, value.clone()),
                None => values.remove(&change.name),
            }
        }
    }
    replace(&mut effects, &braced(&APO_CLASS), None);
    if !is_registered(EQUALIZER_APO_POST_MIX) {
        // It was removed from the PC without knowing that this device had it.
        effects = without_equalizer_apo(&effects, &device.replaced);
    }
    changes_to(device, &effects, &properties)
}

impl Found {
    fn effects_without_equalizer_apo(&self) -> Values {
        without_equalizer_apo(&self.effects, &self.replaced)
    }
}

fn without_equalizer_apo(effects: &Values, replaced: &Replaced) -> Values {
    let mut effects = effects.clone();
    replace(
        &mut effects,
        EQUALIZER_APO_PRE_MIX,
        replaced.pre_mix.as_deref(),
    );
    replace(
        &mut effects,
        EQUALIZER_APO_POST_MIX,
        replaced.post_mix.as_deref(),
    );
    effects
}

/// Puts another effect in the place of one, or nothing.
fn replace(effects: &mut Values, class: &str, by: Option<&str>) {
    for name in PLACES.map(place) {
        let Some(value) = effects.get(&name) else {
            continue;
        };
        if value.as_text().is_some_and(|text| is_same(&text, class)) {
            match by {
                Some(by) => effects.set(&name, Value::text(by)),
                None => effects.remove(&name),
            }
        } else if let Some(list) = value.as_list()
            && list.iter().any(|item| is_same(item, class))
        {
            let rest = list.iter().map(String::as_str);
            let rest: Vec<&str> = (rest)
                .filter_map(|item| if is_same(item, class) { by } else { Some(item) })
                .collect();
            if rest.is_empty() {
                effects.remove(&name);
            } else {
                effects.set(&name, Value::list(&rest));
            }
        }
    }
}

fn changes_to(device: &Found, effects: &Values, properties: &Values) -> Vec<Change> {
    let mut changes = difference(Store::Effects, &device.effects, effects);
    changes.extend(difference(
        Store::Properties,
        &device.properties,
        properties,
    ));
    changes
}

/// New values come first. A single effect hides the list, so stopping in between leaves the
/// device as it was.
fn difference(store: Store, before: &Values, after: &Values) -> Vec<Change> {
    let change = |name: &str| Change {
        store,
        name: name.to_owned(),
        before: before.get(name).cloned(),
        after: after.get(name).cloned(),
    };
    let set = (after.iter()).filter(|(name, value)| before.get(name) != Some(value));
    let gone = (before.iter()).filter(|(name, _)| after.get(name).is_none());
    set.chain(gone).map(|(name, _)| change(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAKER: &str = "{11111111-0000-0000-0000-000000000001}";
    const OTHER_MAKER: &str = "{11111111-0000-0000-0000-000000000002}";
    const DEAD: &str = "{DEADDEAD-0000-0000-0000-000000000000}";

    fn is_registered(class: &str) -> bool {
        class != DEAD
    }

    fn device<const N: usize>(flow: Flow, effects: [(String, Value); N]) -> Found {
        let mut values = Values::default();
        for (name, value) in effects {
            values.set(&name, value);
        }
        Found {
            flow,
            effects: values,
            properties: Values::default(),
            replaced: Replaced::default(),
        }
    }

    fn apply(device: &mut Found, changes: &[Change]) {
        for change in changes {
            let values = match change.store {
                Store::Effects => &mut device.effects,
                Store::Properties => &mut device.properties,
            };
            assert_eq!(values.get(&change.name), change.before.as_ref());
            match &change.after {
                Some(value) => values.set(&change.name, value.clone()),
                None => values.remove(&change.name),
            }
        }
    }

    /// Attaches at the best position and checks that undoing it leaves no trace.
    fn attach(device: &Found) -> (Found, Vec<Change>) {
        assert!(!is_in_place(device));
        let changes = plan(device, candidates(device)[0], &is_registered);
        let mut attached = device.clone();
        apply(&mut attached, &changes);
        assert!(is_in_place(&attached) && mentions_us(&attached.effects));
        let mut restored = attached.clone();
        apply(&mut restored, &undo(&attached, &changes, &is_registered));
        for (name, value) in device.effects.iter() {
            assert_eq!(restored.effects.get(name), Some(value));
        }
        assert_eq!(
            restored.effects.iter().count(),
            device.effects.iter().count()
        );
        assert_eq!(restored.properties, device.properties);
        (attached, changes)
    }

    fn default_mode() -> Value {
        Value::list(&modes_for(Flow::Playback))
    }

    #[test]
    fn a_device_without_effects() {
        let (speakers, _) = attach(&device(Flow::Playback, []));
        let ours = Value::text(&braced(&APO_CLASS));
        assert_eq!(speakers.effects.get(&place(7)), Some(&ours));
        let (microphone, _) = attach(&device(Flow::Recording, []));
        assert_eq!(microphone.effects.get(&place(6)), Some(&ours));
        let modes = microphone.effects.get(&modes(6)).unwrap();
        assert_eq!(modes.as_list().unwrap().len(), 3);
    }

    #[test]
    fn the_makers_effects_keep_working_and_come_before_ours() {
        let us = braced(&APO_CLASS);
        let speakers = device(
            Flow::Playback,
            [(place(7), Value::text(MAKER)), (modes(7), default_mode())],
        );
        let (speakers, _) = attach(&speakers);
        assert_eq!(speakers.effects.get(&place(7)), None);
        let list = speakers.effects.get(&place(15)).unwrap();
        assert_eq!(list.as_list().unwrap(), [MAKER, &us]);

        let microphone = device(
            Flow::Recording,
            [
                (place(14), Value::list(&[MAKER, DEAD, OTHER_MAKER])),
                (modes(6), default_mode()),
            ],
        );
        let (microphone, _) = attach(&microphone);
        let list = microphone.effects.get(&place(14)).unwrap();
        assert_eq!(list.as_list().unwrap(), [&us, MAKER, OTHER_MAKER]);
        assert_eq!(microphone.effects.get(&modes(6)), Some(&default_mode()));
    }

    #[test]
    fn effects_that_were_turned_off_stay_off() {
        let speakers = device(
            Flow::Playback,
            [
                (place(5), Value::text(MAKER)),
                (place(7), Value::text(MAKER)),
                (modes(7), default_mode()),
                (ARE_EFFECTS_OFF.to_owned(), Value::number(1)),
            ],
        );
        let (speakers, _) = attach(&speakers);
        assert_eq!(speakers.effects.get(&place(5)), None);
        let ours = Value::text(&braced(&APO_CLASS));
        assert_eq!(speakers.effects.get(&place(7)), Some(&ours));
    }

    #[test]
    fn picks_a_place_windows_uses() {
        let old = device(Flow::Playback, [(place(1), Value::text(MAKER))]);
        assert_eq!(candidates(&old)[0], Position::Old);
        let (old, _) = attach(&old);
        assert_eq!(old.effects.get(&place(1)), Some(&Value::text(MAKER)));

        let mixes_itself = device(Flow::Playback, [(place(7), Value::text(MAKER))]);
        assert_eq!(candidates(&mixes_itself), [Position::Mode]);
        attach(&mixes_itself);

        let mut headset = device(Flow::Playback, []);
        headset
            .properties
            .set(IS_MERGED_BLUETOOTH, Value::number(1));
        assert_eq!(candidates(&headset)[0], Position::Mode);
    }

    #[test]
    fn takes_over_from_another_set_of_effects() {
        let mut microphone = device(Flow::Recording, []);
        (microphone.properties).set(CHOSEN_PACK, Value::text(OTHER_MAKER));
        let (microphone, _) = attach(&microphone);
        let chosen = microphone.properties.get(CHOSEN_PACK).unwrap();
        assert_eq!(chosen.as_text().unwrap(), PACK_OF_PLACES);
    }

    #[test]
    fn takes_over_from_equalizer_apo_and_gives_back() {
        let mut speakers = device(
            Flow::Playback,
            [
                (place(5), Value::text(EQUALIZER_APO_PRE_MIX)),
                (place(7), Value::text(EQUALIZER_APO_POST_MIX)),
                (modes(5), default_mode()),
                (modes(7), default_mode()),
            ],
        );
        speakers.replaced.post_mix = Some(MAKER.to_owned());
        let (mut attached, changes) = attach(&speakers);
        assert_eq!(attached.effects.get(&place(5)), None);
        let list = attached.effects.get(&place(15)).unwrap();
        assert_eq!(list.as_list().unwrap(), [MAKER, &braced(&APO_CLASS)]);

        let only_makers_are_left = |class: &str| class == MAKER;
        let back = undo(&attached, &changes, &only_makers_are_left);
        apply(&mut attached, &back);
        assert_eq!(attached.effects.get(&place(5)), None);
        assert_eq!(attached.effects.get(&place(7)), Some(&Value::text(MAKER)));
        assert_eq!(attached.effects.get(&place(15)), None);
    }

    #[test]
    fn a_new_driver_wins_over_what_was_saved() {
        let speakers = device(
            Flow::Playback,
            [(place(7), Value::text(MAKER)), (modes(7), default_mode())],
        );
        let (mut updated, changes) = attach(&speakers);
        updated.effects.set(&place(7), Value::text(OTHER_MAKER));
        assert!(!is_in_place(&updated) && mentions_us(&updated.effects));

        let back = undo(&updated, &changes, &is_registered);
        apply(&mut updated, &back);
        let expected = Some(&Value::text(OTHER_MAKER));
        assert_eq!(updated.effects.get(&place(7)), expected);
        assert!(!mentions_us(&updated.effects));
        attach(&updated);
    }
}
