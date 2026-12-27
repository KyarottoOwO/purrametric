//! Everything the windows show and change: devices, their chains, presets and the state of the
//! parts that make the sound.

use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use chain::message::{Report, Request};
use chain::{Chain, DeviceSettings, Eq, Flow, Plugin, Preset, Settings, Theme, presets, store};
use devices::{Cable, Device};
use dsp::Sound;
use futures::channel::mpsc::UnboundedSender;
use gpui::{prelude::*, *};
use link::SettingsFile;
use setup::State;

use crate::app::AppEvent;
use crate::hosts::{Hosts, PluginState};
use crate::theme;

const SAVE_AFTER: Duration = Duration::from_millis(400);
/// Changes closer together than this are one step to undo, such as a whole drag.
const SAME_GESTURE: Duration = Duration::from_millis(700);
const MAX_UNDO: usize = 100;
const MAX_NOTICES: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: SharedString,
    pub is_problem: bool,
}

struct Step {
    device: String,
    chain: Chain,
}

/// What this PC has, which takes a moment to find out.
#[derive(Default)]
pub struct Hardware {
    pub devices: Vec<Device>,
    pub cables: Vec<Cable>,
    /// The devices whose sound goes through the audio engine's part of Purrametric.
    pub attached: HashMap<String, State>,
}

pub struct Studio {
    pub settings: Settings,
    pub own_presets: Vec<Preset>,
    pub built_in_presets: Vec<Preset>,
    pub devices: Vec<Device>,
    pub cables: Vec<Cable>,
    attached: HashMap<String, State>,
    pub notices: Vec<Notice>,
    pub hosts: Hosts,
    events: UnboundedSender<AppEvent>,
    files: HashMap<String, SettingsFile>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    last_edit: Option<Instant>,
    saving: Option<Task<()>>,
}

impl Studio {
    pub fn new(hosts: Hosts, events: UnboundedSender<AppEvent>, cx: &mut Context<Self>) -> Studio {
        let (settings, problem) = store::load_settings();
        #[cfg(feature = "demo")]
        let settings = crate::demo::settings();
        theme::set(settings.theme, cx);
        let mut studio = Studio {
            settings,
            own_presets: store::load_presets(),
            built_in_presets: presets::built_in(),
            devices: Vec::new(),
            cables: Vec::new(),
            attached: HashMap::new(),
            notices: Vec::new(),
            hosts,
            events,
            files: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            saving: None,
        };
        if let Some(problem) = problem {
            studio.warn(format!(
                "Your settings couldn't be read, so this starts fresh. {problem}"
            ));
        }
        studio
    }

    pub fn warn(&mut self, text: impl Into<SharedString>) {
        self.notify_user(text, true);
    }

    pub fn tell(&mut self, text: impl Into<SharedString>) {
        self.notify_user(text, false);
    }

    fn notify_user(&mut self, text: impl Into<SharedString>, is_problem: bool) {
        let text = text.into();
        self.notices.retain(|notice| notice.text != text);
        self.notices.push(Notice { text, is_problem });
        let extra = self.notices.len().saturating_sub(MAX_NOTICES);
        self.notices.drain(..extra);
    }

    pub fn dismiss(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.notices.len() {
            self.notices.remove(index);
            cx.notify();
        }
    }

    // Devices

    /// Looks at the devices again, after changing something about them.
    pub fn look_again(&self) {
        let _ = self.events.unbounded_send(AppEvent::DevicesChanged);
    }

    pub fn set_hardware(&mut self, hardware: Hardware, cx: &mut Context<Self>) {
        let is_first_time = self.devices.is_empty();
        self.devices = hardware.devices;
        self.cables = hardware.cables;
        self.attached = hardware.attached;
        let is_known = |id: &String| self.devices.iter().any(|device| device.id == *id);
        if !self.settings.selected.as_ref().is_some_and(is_known) {
            let choice = self.first_choice();
            self.settings.selected = choice;
        }
        for device in &self.devices {
            if let Some(settings) = self.settings.devices.get_mut(&device.id) {
                settings.name.clone_from(&device.name);
            }
        }
        if is_first_time {
            for id in self.settings.devices.keys().cloned().collect::<Vec<_>>() {
                self.publish(&id);
            }
        } else {
            self.sync_hosts();
        }
        cx.notify();
    }

    /// A device that already has settings, else the default microphone, else whatever there is.
    fn first_choice(&self) -> Option<String> {
        let is_set_up = |device: &&Device| {
            (self.settings.devices.get(&device.id)).is_some_and(|it| it.chain.enabled)
        };
        let is_default_of =
            |flow: Flow| move |device: &&Device| device.flow == flow && device.is_default;
        (self.devices.iter().find(is_set_up))
            .or_else(|| self.devices.iter().find(is_default_of(Flow::Recording)))
            .or_else(|| self.devices.iter().find(is_default_of(Flow::Playback)))
            .or(self.devices.first())
            .map(|device| device.id.clone())
    }

    pub fn setup_state(&self, device: &str) -> State {
        self.attached
            .get(device)
            .copied()
            .unwrap_or(State::Detached)
    }

    /// The virtual cable a microphone's sound goes into, or would go into.
    pub fn cable_for(&self, device: &str) -> Option<&Cable> {
        let wanted = self.chain_of(device).and_then(|it| it.route.cable.as_ref());
        // A cable's own microphone can't feed it: the sound would go round and round.
        let mut usable = (self.cables.iter()).filter(|cable| cable.recording != device);
        match wanted {
            Some(id) => usable.find(|cable| cable.playback == *id),
            None => usable.next(),
        }
    }

    pub fn selected(&self) -> Option<&Device> {
        let id = self.settings.selected.as_ref()?;
        self.devices.iter().find(|device| device.id == *id)
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings.selected = Some(id.to_owned());
        self.save_soon(cx);
        cx.notify();
    }

    // The selected device's chain

    pub fn chain_of(&self, device: &str) -> Option<&Chain> {
        Some(&self.settings.devices.get(device)?.chain)
    }

    pub fn chain(&self) -> Chain {
        let selected = self.settings.selected.as_deref();
        (selected.and_then(|id| self.chain_of(id)))
            .cloned()
            .unwrap_or_default()
    }

    /// Changes the selected device's chain and makes it heard at once.
    pub fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Chain)) {
        if let Some(device) = self.selected() {
            let (id, name, flow) = (device.id.clone(), device.name.clone(), device.flow);
            self.edit_device(&id, &name, flow, cx, change);
        }
    }

    fn edit_device(
        &mut self,
        id: &str,
        name: &str,
        flow: Flow,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Chain),
    ) {
        let settings =
            (self.settings.devices.entry(id.to_owned())).or_insert_with(|| DeviceSettings {
                name: name.to_owned(),
                flow,
                chain: Chain::default(),
                preset: None,
            });
        let before = settings.chain.clone();
        change(&mut settings.chain);
        if settings.chain == before {
            return;
        }
        let is_same_gesture = self.last_edit.is_some_and(|at| at.elapsed() < SAME_GESTURE)
            && self.undo.last().is_some_and(|step| step.device == id);
        if !is_same_gesture {
            self.undo.push(Step {
                device: id.to_owned(),
                chain: before,
            });
            let extra = self.undo.len().saturating_sub(MAX_UNDO);
            self.undo.drain(..extra);
        }
        self.redo.clear();
        self.last_edit = Some(Instant::now());
        self.publish(id);
        self.save_soon(cx);
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.undo.pop() {
            let undone = self.restore(step, cx);
            self.redo.extend(undone);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.redo.pop() {
            let redone = self.restore(step, cx);
            self.undo.extend(redone);
        }
    }

    /// Puts a chain back and returns the step that reverts that.
    fn restore(&mut self, step: Step, cx: &mut Context<Self>) -> Option<Step> {
        let settings = self.settings.devices.get_mut(&step.device)?;
        let replaced = std::mem::replace(&mut settings.chain, step.chain);
        self.settings.selected = Some(step.device.clone());
        self.last_edit = None;
        self.publish(&step.device);
        self.save_soon(cx);
        cx.notify();
        Some(Step {
            device: step.device,
            chain: replaced,
        })
    }

    // Presets

    pub fn presets(&self) -> impl Iterator<Item = (&Preset, bool)> {
        let own = self.own_presets.iter().map(|preset| (preset, true));
        let hidden = |preset: &&Preset| !self.own_presets.iter().any(|own| own.name == preset.name);
        let built_in = self.built_in_presets.iter().filter(hidden);
        own.chain(built_in.map(|preset| (preset, false)))
    }

    /// The name of the preset in use, and whether it was changed since it was picked.
    pub fn current_preset(&self) -> Option<(&str, bool)> {
        let device = (self.settings.devices).get(self.settings.selected.as_ref()?)?;
        let name = device.preset.as_deref()?;
        let (preset, _) = self.presets().find(|(preset, _)| preset.name == name)?;
        let is_changed = preset.eq != device.chain.eq
            || (preset.noise).is_some_and(|noise| noise != device.chain.noise);
        Some((name, is_changed))
    }

    pub fn apply_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(preset) = (self.presets())
            .find(|(preset, _)| preset.name == name)
            .map(|(preset, _)| preset.clone())
        else {
            return;
        };
        self.last_edit = None;
        self.edit(cx, |chain| {
            chain.eq = preset.eq.clone();
            chain.noise = preset.noise.unwrap_or(chain.noise);
        });
        self.last_edit = None;
        self.remember_preset(Some(preset.name));
        self.save_soon(cx);
        cx.notify();
    }

    fn remember_preset(&mut self, name: Option<String>) {
        let selected = self.settings.selected.as_ref();
        if let Some(device) = selected.and_then(|id| self.settings.devices.get_mut(id)) {
            device.preset = name;
        }
    }

    /// Saves the selected device's EQ as a preset. An own preset with this name is replaced.
    pub fn save_as_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let preset = Preset {
            name: name.to_owned(),
            eq: self.chain().eq,
            noise: None,
        };
        self.add_preset(preset, cx);
        self.edit(cx, |_| ());
        self.remember_preset(Some(name.to_owned()));
        self.save_soon(cx);
    }

    pub fn add_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        if let Err(error) = store::save_preset(&preset) {
            self.warn(format!("“{}” couldn't be saved: {error}", preset.name));
        }
        self.own_presets.retain(|own| own.name != preset.name);
        let place = (self.own_presets)
            .partition_point(|own| own.name.to_lowercase() < preset.name.to_lowercase());
        self.own_presets.insert(place, preset);
        cx.notify();
    }

    pub fn delete_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        match store::delete_preset(name) {
            Ok(()) => self.own_presets.retain(|own| own.name != name),
            Err(error) => self.warn(format!("“{name}” couldn't be deleted: {error}")),
        }
        cx.notify();
    }

    // Plugins

    pub fn plugin_state(&self, plugin: &str) -> Option<&PluginState> {
        #[cfg(feature = "demo")]
        return Some(&crate::demo::PLUGINS_WORK);
        #[cfg(not(feature = "demo"))]
        self.hosts
            .plugin_state(self.settings.selected.as_ref()?, plugin)
    }

    pub fn add_plugin(&mut self, plugin: Plugin, cx: &mut Context<Self>) {
        self.last_edit = None;
        self.edit(cx, |chain| chain.plugins.push(plugin));
    }

    pub fn remove_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        self.last_edit = None;
        self.edit(cx, |chain| chain.plugins.retain(|plugin| plugin.id != id));
    }

    /// Moves a plugin so it ends up at `to`.
    pub fn move_plugin(&mut self, id: &str, to: usize, cx: &mut Context<Self>) {
        self.last_edit = None;
        self.edit(cx, |chain| {
            if let Some(from) = chain.plugins.iter().position(|plugin| plugin.id == id) {
                let plugin = chain.plugins.remove(from);
                let to = to.min(chain.plugins.len());
                chain.plugins.insert(to, plugin);
            }
        });
    }

    pub fn open_editor(&mut self, plugin: &str) {
        if let Some(device) = &self.settings.selected {
            let plugin = plugin.to_owned();
            self.hosts.send(device, &Request::OpenEditor { plugin });
        }
    }

    pub fn host_reported(
        &mut self,
        device: &str,
        generation: u64,
        report: Report,
        cx: &mut Context<Self>,
    ) {
        self.hosts.reported(device, generation, report);
        cx.notify();
    }

    pub fn host_ended(&mut self, device: &str, generation: u64, cx: &mut Context<Self>) {
        let Some(culprit) = self.hosts.ended(device, generation) else {
            return;
        };
        match culprit {
            Some(plugin) => {
                let name = self.turn_off_plugin(device, &plugin);
                self.warn(format!(
                    "{name} crashed, so it was turned off. The rest of the sound goes on."
                ));
                self.save_soon(cx);
            }
            None if self.hosts.may_restart(device) => {}
            None => {
                self.warn("Plugins keep crashing, so they stay off until you change one.");
                cx.notify();
                return;
            }
        }
        self.sync_hosts();
        cx.notify();
    }

    fn turn_off_plugin(&mut self, device: &str, id: &str) -> String {
        let chain = self.settings.devices.get_mut(device).map(|d| &mut d.chain);
        let plugins = chain.into_iter().flat_map(|chain| &mut chain.plugins);
        let mut name = String::from("A plugin");
        for plugin in plugins.filter(|plugin| plugin.id == id) {
            plugin.enabled = false;
            name.clone_from(&plugin.name);
        }
        name
    }

    // Making it heard, and keeping it

    /// Hands a device's chain to whoever processes its sound.
    fn publish(&mut self, id: &str) {
        let Some(device) = self.settings.devices.get(id) else {
            return;
        };
        let sound = Sound::of(&device.chain);
        // With a virtual microphone the host does it all, and the real one stays as it is.
        let written = if device.chain.route.to_virtual_mic && device.flow == Flow::Recording {
            self.write_sound(link::device_key(id), &Sound::default())
                .and_then(|()| self.write_sound(link::virtual_key(id), &sound))
        } else {
            self.write_sound(link::device_key(id), &sound)
        };
        if let Err(error) = written {
            self.warn(format!(
                "The sound settings couldn't be handed over: {error}"
            ));
        }
        self.sync_hosts();
    }

    fn write_sound(&mut self, key: String, sound: &Sound) -> io::Result<()> {
        let file = match self.files.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let file = SettingsFile::open_or_create(entry.key())?;
                entry.insert(file)
            }
        };
        file.write(sound);
        Ok(())
    }

    fn sync_hosts(&mut self) {
        let is_there = |id: &str| self.devices.iter().any(|device| device.id == id);
        let wanted = (self.settings.devices.iter()).filter(|(id, _)| is_there(id));
        if let Err(error) = self.hosts.sync(wanted) {
            self.warn(format!("The plugin host couldn't start: {error}"));
        }
    }

    pub fn set_monitoring(&mut self, is_on: bool, cx: &mut Context<Self>) {
        if let Some(device) = self.settings.selected.clone() {
            self.hosts.set_monitored(is_on.then_some(device));
            self.sync_hosts();
            cx.notify();
        }
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.change_settings(cx, |settings| settings.theme = theme);
        theme::set(theme, cx);
    }

    pub fn change_settings(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.save_soon(cx);
        cx.notify();
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                this.save_now();
                cx.notify();
            });
        }));
    }

    pub fn save_now(&mut self) {
        self.saving = None;
        if let Err(error) = store::save_settings(&self.settings) {
            self.warn(format!("Your settings couldn't be saved: {error}"));
        }
        for file in self.files.values() {
            let _ = file.save();
        }
    }

    pub fn eq(&self) -> Eq {
        self.chain().eq
    }
}
