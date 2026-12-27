//! VST3 plugins. NOTICE.md has the licence of the interfaces.

mod objects;
mod parameters;
mod process;
mod state;
mod stream;
mod view;

use std::ffi::{c_char, c_void};
use std::ops::Range;
use std::path::Path;
use std::ptr;
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use chain::PluginFormat;
use chain::message::FoundPlugin;
use vst3::Steinberg::Vst::BusDirections_::{kInput, kOutput};
use vst3::Steinberg::Vst::MediaTypes_::kAudio;
use vst3::Steinberg::Vst::ProcessModes_::kRealtime;
use vst3::Steinberg::Vst::SpeakerArr::{kMono, kStereo};
use vst3::Steinberg::Vst::SymbolicSampleSizes_::kSample32;
use vst3::Steinberg::Vst::{
    BusDirection, IAudioProcessor, IAudioProcessorTrait, IComponent, IComponent_iid,
    IComponentHandler, IComponentTrait, IConnectionPoint, IConnectionPointTrait, IEditController,
    IEditController_iid, IEditControllerTrait, IHostApplication, ProcessSetup, SpeakerArrangement,
};
use vst3::Steinberg::{
    FUnknown, IPluginBaseTrait, IPluginFactory, IPluginFactory2, IPluginFactory2Trait,
    IPluginFactory3, IPluginFactory3Trait, IPluginFactoryTrait, PClassInfo, PClassInfo2,
    PFactoryInfo, TBool, TUID, kResultOk, kResultTrue, tresult,
};
use vst3::{ComPtr, ComWrapper, Interface};

use self::objects::{Handler, HostApplication};
use self::parameters::Mailbox;
use self::process::{Buses, Vst3Call};
use self::state::{Parts, class_id_text};
use self::stream::Stream;
use self::view::Vst3View;
use crate::MAX_CHANNELS;
use crate::audio::Started;
use crate::editor::View;
use crate::library::{Function, Library};
use crate::plugin::{Format, name_or_file};
use crate::signals::Signals;

const EFFECT_CATEGORY: &str = "Audio Module Class";

type GetPluginFactory = unsafe extern "system" fn() -> *mut IPluginFactory;
type InitOrExit = unsafe extern "system" fn() -> bool;

/// A loaded file, with the object that makes its plugins.
struct Module {
    /// `None` only while the module is dropped.
    factory: Option<ComPtr<IPluginFactory>>,
    library: Library,
}

impl Module {
    fn load(path: &Path) -> Result<Module> {
        let library = Library::load(path, PluginFormat::Vst3)?;
        let get_factory = (library.find(c"GetPluginFactory")).context("This isn't a plugin.")?;
        if let Some(init) = library.find(c"InitDll") {
            // SAFETY: this export has this type.
            let is_ready = unsafe { std::mem::transmute::<Function, InitOrExit>(init)() };
            ensure!(is_ready, "This plugin didn't start.");
        }
        // SAFETY: this export has this type, and gives away a reference or null.
        let factory = unsafe {
            let get_factory = std::mem::transmute::<Function, GetPluginFactory>(get_factory);
            ComPtr::from_raw(get_factory())
        };
        let module = Module { factory, library };
        ensure!(module.factory.is_some(), "This plugin didn't start.");
        Ok(module)
    }

    fn factory(&self) -> &ComPtr<IPluginFactory> {
        self.factory.as_ref().expect("only gone while dropping")
    }

    fn create<I: Interface>(&self, class_id: &TUID, interface_id: &TUID) -> Option<ComPtr<I>> {
        let mut object: *mut c_void = ptr::null_mut();
        let (class_id, interface_id) = (class_id.as_ptr(), interface_id.as_ptr());
        // SAFETY: valid ids, and a place for the object. A success gives us a reference to it.
        unsafe {
            let result = (self.factory()).createInstance(class_id, interface_id, &mut object);
            (result == kResultOk).then(|| ComPtr::from_raw(object.cast()))?
        }
    }

    /// The effects in this file. Instruments are left out: they make sound of their own.
    fn effects(&self) -> Vec<Effect> {
        let factory = self.factory();
        let detailed = factory.cast::<IPluginFactory2>();
        let mut maker = String::new();
        // SAFETY: plain data, for which zeros are fine, filled in by a live factory.
        unsafe {
            let mut info = std::mem::zeroed::<PFactoryInfo>();
            if factory.getFactoryInfo(&mut info) == kResultOk {
                maker = text(&info.vendor);
            }
        }
        // SAFETY: a call to a live factory.
        let count = unsafe { factory.countClasses() };
        let mut effects = Vec::new();
        for index in 0..count {
            // SAFETY: plain data, for which zeros are fine, filled in by a live factory.
            let (basic, details) = unsafe {
                let mut basic = std::mem::zeroed::<PClassInfo>();
                let mut details = std::mem::zeroed::<PClassInfo2>();
                if factory.getClassInfo(index, &mut basic) != kResultOk {
                    continue;
                }
                if let Some(factory) = &detailed {
                    factory.getClassInfo2(index, &mut details);
                }
                (basic, details)
            };
            let kinds = text(&details.subCategories);
            let has_kind = |wanted: &str| kinds.split('|').any(|kind| kind == wanted);
            let is_instrument = has_kind("Instrument") && !has_kind("Fx");
            if text(&basic.category) != EFFECT_CATEGORY || is_instrument {
                continue;
            }
            let vendor = text(&details.vendor);
            effects.push(Effect {
                class_id: basic.cid,
                name: text(&basic.name),
                vendor: if vendor.is_empty() {
                    maker.clone()
                } else {
                    vendor
                },
            });
        }
        effects
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        self.factory = None;
        if let Some(exit) = self.library.find(c"ExitDll") {
            // SAFETY: this export has this type, and nothing of the plugin is left.
            unsafe { std::mem::transmute::<Function, InitOrExit>(exit)() };
        }
    }
}

struct Effect {
    class_id: TUID,
    name: String,
    vendor: String,
}

pub fn list(path: &Path) -> Result<Vec<FoundPlugin>> {
    let effects = Module::load(path)?.effects();
    Ok((effects.into_iter())
        .map(|effect| FoundPlugin {
            name: name_or_file(effect.name, path),
            vendor: effect.vendor,
            format: PluginFormat::Vst3,
            path: path.to_owned(),
            class_id: class_id_text(&effect.class_id),
        })
        .collect())
}

/// The sound half. It was initialized, and is terminated when dropped.
struct Component {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
}

impl Component {
    fn create(module: &Module, class_id: &TUID, host: &ComPtr<FUnknown>) -> Result<Component> {
        let component: ComPtr<IComponent> =
            (module.create(class_id, &IComponent_iid)).context("This plugin didn't start.")?;
        let processor = component
            .cast()
            .context("This plugin can't process sound.")?;
        // SAFETY: called once on a new object, with a host that outlives it.
        let result = unsafe { component.initialize(host.as_ptr()) };
        ensure!(result == kResultOk, "This plugin didn't start.");
        Ok(Component {
            component,
            processor,
        })
    }
}

impl Drop for Component {
    fn drop(&mut self) {
        // SAFETY: initialized in `create`, terminated once.
        unsafe { self.component.terminate() };
    }
}

/// The half with the parameters and the window.
struct Controller {
    controller: ComPtr<IEditController>,
    /// Small plugins are both halves in one object, which must not be terminated twice.
    is_component: bool,
    /// The two halves' ends of the line between them.
    line: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
}

impl Controller {
    /// `None` for plugins that have nothing to set.
    fn create(
        module: &Module,
        component: &ComPtr<IComponent>,
        host: &ComPtr<FUnknown>,
        handler: &ComWrapper<Handler>,
    ) -> Option<Controller> {
        let mut found = match component.cast::<IEditController>() {
            Some(controller) => Controller {
                controller,
                is_component: true,
                line: None,
            },
            None => {
                let mut class_id: TUID = [0; 16];
                // SAFETY: a live component, and a place for the id.
                let result = unsafe { component.getControllerClassId(&mut class_id) };
                let controller: ComPtr<IEditController> = (result == kResultOk)
                    .then(|| module.create(&class_id, &IEditController_iid))??;
                // SAFETY: called once on a new object, with a host that outlives it.
                let result = unsafe { controller.initialize(host.as_ptr()) };
                (result == kResultOk).then_some(Controller {
                    controller,
                    is_component: false,
                    line: None,
                })?
            }
        };
        let handler = handler.as_com_ref::<IComponentHandler>();
        let handler = handler.expect("a handler is an IComponentHandler");
        // SAFETY: the plugin takes its own reference to the handler.
        unsafe { found.controller.setComponentHandler(handler.as_ptr()) };
        if !found.is_component {
            found.connect(component);
        }
        Some(found)
    }

    fn connect(&mut self, component: &ComPtr<IComponent>) {
        let ends = (component.cast(), self.controller.cast());
        let (Some(component), Some(controller)): (
            Option<ComPtr<IConnectionPoint>>,
            Option<ComPtr<IConnectionPoint>>,
        ) = ends
        else {
            return;
        };
        // SAFETY: both ends are alive, and are disconnected before either goes.
        unsafe {
            component.connect(controller.as_ptr());
            controller.connect(component.as_ptr());
        }
        self.line = Some((component, controller));
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // SAFETY: undoes `create` in the order the SDK's own host does.
        unsafe {
            if let Some((component, controller)) = self.line.take() {
                component.disconnect(controller.as_ptr());
                controller.disconnect(component.as_ptr());
            }
            self.controller.setComponentHandler(ptr::null_mut());
            if !self.is_component {
                self.controller.terminate();
            }
        }
    }
}

/// Fields are dropped from top to bottom: everything of the plugin goes before its module.
pub struct Vst3 {
    controller: Option<Controller>,
    component: Component,
    handler: ComWrapper<Handler>,
    /// Values the sound half wants to show in the window.
    shown: Arc<Mailbox>,
    is_active: bool,
    class_id: String,
    _host: ComPtr<FUnknown>,
    module: Module,
}

impl Vst3 {
    pub fn load(path: &Path, class_id: &str, signals: &Arc<Signals>) -> Result<Vst3> {
        let module = Module::load(path)?;
        let host = (ComWrapper::new(HostApplication).to_com_ptr::<IHostApplication>())
            .expect("it is an IHostApplication")
            .upcast::<FUnknown>();
        if let Some(factory) = module.factory().cast::<IPluginFactory3>() {
            // SAFETY: the host outlives the factory.
            unsafe { factory.setHostContext(host.as_ptr()) };
        }
        let mut effects = module.effects().into_iter();
        let effect = if class_id.is_empty() {
            effects.next().context("There is no effect in this file.")?
        } else {
            (effects.find(|effect| class_id_text(&effect.class_id) == class_id)).context(
                "This file doesn't have this plugin any more. Remove it and add it again.",
            )?
        };
        let handler = ComWrapper::new(Handler {
            edits: Arc::default(),
            signals: signals.clone(),
        });
        let component = Component::create(&module, &effect.class_id, &host)?;
        let controller = Controller::create(&module, &component.component, &host, &handler);
        let plugin = Vst3 {
            controller,
            component,
            handler,
            shown: Arc::new(Mailbox::with_room()),
            is_active: false,
            class_id: class_id_text(&effect.class_id),
            _host: host,
            module,
        };
        plugin.show_component_state();
        Ok(plugin)
    }

    /// Tells the window's half what the sound half is set to.
    fn show_component_state(&self) {
        let Some(controller) = &self.controller else {
            return;
        };
        let stream = Stream::new(Vec::new());
        let pointer = stream::pointer(&stream);
        // SAFETY: both halves and the stream are alive.
        unsafe {
            if self.component.component.getState(pointer.as_ptr()) == kResultOk {
                stream.rewind();
                (controller.controller).setComponentState(pointer.as_ptr());
            }
        }
    }

    fn bus_count(&self, direction: BusDirection) -> i32 {
        // SAFETY: a call to a live component.
        unsafe { self.component.component.getBusCount(kAudio, direction) }
    }

    fn arrangements(&self, direction: BusDirection) -> Vec<SpeakerArrangement> {
        let arrangement = |index| {
            let mut arrangement = 0;
            // SAFETY: a live processor, and a place for the answer.
            unsafe {
                (self.component.processor).getBusArrangement(direction, index, &mut arrangement)
            };
            arrangement
        };
        (0..self.bus_count(direction)).map(arrangement).collect()
    }

    /// Asks for stereo, or mono from plugins that have nothing else. Buses after the first are
    /// for side chains and stay as they are.
    fn agree_on_channels(&self) -> Result<Buses> {
        for (main_input, main_output) in [(kStereo, kStereo), (kMono, kMono), (kMono, kStereo)] {
            let mut inputs = self.arrangements(kInput);
            let mut outputs = self.arrangements(kOutput);
            let (Some(input), Some(output)) = (inputs.first_mut(), outputs.first_mut()) else {
                bail!("This plugin makes sound of its own, so it can't be used here.");
            };
            (*input, *output) = (main_input, main_output);
            // SAFETY: a processor that isn't active, and arrays as long as said.
            let result = unsafe {
                self.component.processor.setBusArrangements(
                    inputs.as_mut_ptr(),
                    inputs.len() as i32,
                    outputs.as_mut_ptr(),
                    outputs.len() as i32,
                )
            };
            if result == kResultTrue {
                break;
            }
        }
        let counts = |direction| -> Vec<usize> {
            let channels = |arrangement: u64| arrangement.count_ones() as usize;
            self.arrangements(direction)
                .into_iter()
                .map(channels)
                .collect()
        };
        let buses = Buses {
            inputs: counts(kInput),
            outputs: counts(kOutput),
        };
        let has_sound = buses.inputs[0] > 0 && buses.outputs[0] > 0;
        ensure!(has_sound, "This plugin has no way in or out for sound.");
        let total: usize = buses.inputs.iter().chain(&buses.outputs).sum();
        ensure!(total <= MAX_CHANNELS, "This plugin has too many channels.");
        Ok(buses)
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.is_active) {
            // SAFETY: a live plugin, which no other thread is using by the contract of `Format`.
            unsafe {
                self.component.processor.setProcessing(0);
                self.component.component.setActive(0);
            }
        }
    }
}

impl Drop for Vst3 {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Format for Vst3 {
    fn start(&mut self, sample_rate: f64, max_frames: usize) -> Result<Started> {
        self.stop();
        let buses = self.agree_on_channels()?;
        let (component, processor) = (&self.component.component, &self.component.processor);
        let mut setup = ProcessSetup {
            processMode: kRealtime,
            symbolicSampleSize: kSample32,
            maxSamplesPerBlock: max_frames as i32,
            sampleRate: sample_rate,
        };
        // SAFETY: a live plugin that isn't active, in the order the SDK asks for.
        let result = unsafe {
            for direction in [kInput, kOutput] {
                for index in 0..self.bus_count(direction) {
                    component.activateBus(kAudio, direction, index, TBool::from(index == 0));
                }
            }
            processor.setupProcessing(&mut setup)
        };
        ensure!(
            result == kResultOk,
            "This plugin doesn't work at {} Hz.",
            sample_rate
        );
        // SAFETY: as above. Many plugins answer setProcessing with "not implemented", so its
        // result says nothing.
        let latency_frames = unsafe {
            let result = component.setActive(1);
            ensure!(result == kResultOk, "This plugin didn't start.");
            let latency = processor.getLatencySamples();
            processor.setProcessing(1);
            latency
        };
        self.is_active = true;
        Ok(Vst3Call::start(
            processor.clone(),
            self.handler.edits.clone(),
            self.shown.clone(),
            &buses,
            sample_rate,
            max_frames,
            latency_frames,
        ))
    }

    fn save(&self) -> Result<Vec<u8>> {
        let component = Stream::new(Vec::new());
        let controller = Stream::new(Vec::new());
        // SAFETY: live objects.
        let result = unsafe {
            if let Some(it) = &self.controller {
                (it.controller).getState(stream::pointer(&controller).as_ptr());
            }
            (self.component.component).getState(stream::pointer(&component).as_ptr())
        };
        check(result, "This plugin didn't hand over its settings.")?;
        Ok(state::write(
            &self.class_id,
            &Parts {
                component: &component.take_contents(),
                controller: &controller.take_contents(),
            },
        ))
    }

    fn restore(&self, state: &[u8]) -> Result<()> {
        let parts = state::read(state, &self.class_id)?;
        // Edits still on their way to the sound half would change the new state.
        self.handler.edits.take_all();
        let component = Stream::new(parts.component.to_vec());
        let pointer = stream::pointer(&component);
        // SAFETY: live objects.
        let result = unsafe { self.component.component.setState(pointer.as_ptr()) };
        check(result, "This plugin didn't accept its saved settings.")?;
        if let Some(it) = &self.controller {
            component.rewind();
            // SAFETY: live objects.
            unsafe { it.controller.setComponentState(pointer.as_ptr()) };
            if !parts.controller.is_empty() {
                let stream = Stream::new(parts.controller.to_vec());
                // SAFETY: live objects.
                unsafe { (it.controller).setState(stream::pointer(&stream).as_ptr()) };
            }
        }
        Ok(())
    }

    fn has_editor(&self) -> bool {
        self.controller.is_some()
    }

    fn view(&self) -> Result<Box<dyn View>> {
        let controller = (self.controller.as_ref()).context("This plugin has no window.")?;
        let view = Vst3View::new(controller.controller.clone(), self.shown.clone())?;
        Ok(Box::new(view))
    }

    fn addresses(&self) -> Range<usize> {
        self.module.library.addresses()
    }
}

fn check(result: tresult, problem: &'static str) -> Result<()> {
    ensure!(result == kResultOk, problem);
    Ok(())
}

fn text(units: &[c_char]) -> String {
    let bytes: Vec<u8> = (units.iter().map(|unit| *unit as u8))
        .take_while(|byte| *byte != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
