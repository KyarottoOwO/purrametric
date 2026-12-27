use std::sync::Arc;

use vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::{
    kContTimeValid, kPlaying, kProjectTimeMusicValid, kTempoValid, kTimeSigValid,
};
use vst3::Steinberg::Vst::ProcessModes_::kRealtime;
use vst3::Steinberg::Vst::SymbolicSampleSizes_::kSample32;
use vst3::Steinberg::Vst::{
    AudioBusBuffers, AudioBusBuffers__type0, IAudioProcessor, IAudioProcessorTrait, IEventList,
    IParameterChanges, ProcessContext, ProcessData,
};
use vst3::Steinberg::kResultOk;
use vst3::{ComPtr, ComWrapper};

use super::objects::NoEvents;
use super::parameters::{Changes, MOST_CHANGES, Mailbox};
use crate::audio::{AudioCall, Channels, Started};

/// Levels and the like for the window: few parameters, but maybe many times per block.
const SHOWN_PARAMETERS: usize = 128;
const SHOWN_POINTS: usize = 16;

/// Channels per bus, the main one first.
pub struct Buses {
    pub inputs: Vec<usize>,
    pub outputs: Vec<usize>,
}

pub struct Vst3Call {
    processor: ComPtr<IAudioProcessor>,
    /// From the window to the sound, and back.
    edits: Arc<Mailbox>,
    shown: Arc<Mailbox>,
    edits_in_block: ComWrapper<Changes>,
    shown_in_block: ComWrapper<Changes>,
    edits_pointer: ComPtr<IParameterChanges>,
    shown_pointer: ComPtr<IParameterChanges>,
    events: ComPtr<IEventList>,
    /// These point at the pointers in [`Started`]'s channels, which stay where they are.
    input_buses: Vec<AudioBusBuffers>,
    output_buses: Vec<AudioBusBuffers>,
    context: ProcessContext,
}

impl Vst3Call {
    pub fn start(
        processor: ComPtr<IAudioProcessor>,
        edits: Arc<Mailbox>,
        shown: Arc<Mailbox>,
        buses: &Buses,
        sample_rate: f64,
        max_frames: usize,
        latency_frames: u32,
    ) -> Started {
        let mut inputs = Channels::new(buses.inputs.iter().sum(), max_frames);
        let mut outputs = Channels::new(buses.outputs.iter().sum(), max_frames);
        let edits_in_block = Changes::new(MOST_CHANGES, 1);
        let shown_in_block = Changes::new(SHOWN_PARAMETERS, SHOWN_POINTS);
        // SAFETY: plain numbers, for which zeros are fine.
        let mut context = unsafe { std::mem::zeroed::<ProcessContext>() };
        // Some plugins stand still while the host isn't playing.
        context.state =
            (kPlaying | kContTimeValid | kProjectTimeMusicValid | kTempoValid | kTimeSigValid)
                as u32;
        context.sampleRate = sample_rate;
        context.tempo = 120.0;
        context.timeSigNumerator = 4;
        context.timeSigDenominator = 4;
        let call = Vst3Call {
            processor,
            edits,
            shown,
            edits_pointer: (edits_in_block.to_com_ptr()).expect("it is an IParameterChanges"),
            shown_pointer: (shown_in_block.to_com_ptr()).expect("it is an IParameterChanges"),
            edits_in_block,
            shown_in_block,
            events: (ComWrapper::new(NoEvents).to_com_ptr()).expect("it is an IEventList"),
            input_buses: point_at(&mut inputs, &buses.inputs),
            output_buses: point_at(&mut outputs, &buses.outputs),
            context,
        };
        Started {
            call: Box::new(call),
            inputs,
            outputs,
            used_inputs: buses.inputs[0].min(2),
            used_outputs: buses.outputs[0].min(2),
            latency_frames,
        }
    }
}

impl AudioCall for Vst3Call {
    fn process(&mut self, _: &mut Channels, _: &mut Channels, frames: usize) -> bool {
        self.edits_in_block.clear();
        self.shown_in_block.clear();
        self.edits.try_move_to(&self.edits_in_block);
        for bus in &mut self.output_buses {
            bus.silenceFlags = 0;
        }
        let mut data = ProcessData {
            processMode: kRealtime,
            symbolicSampleSize: kSample32,
            numSamples: frames as i32,
            numInputs: self.input_buses.len() as i32,
            numOutputs: self.output_buses.len() as i32,
            inputs: self.input_buses.as_mut_ptr(),
            outputs: self.output_buses.as_mut_ptr(),
            inputParameterChanges: self.edits_pointer.as_ptr(),
            outputParameterChanges: self.shown_pointer.as_ptr(),
            inputEvents: self.events.as_ptr(),
            outputEvents: self.events.as_ptr(),
            processContext: &mut self.context,
        };
        // SAFETY: an active processor; all buffers are ours and hold at least `frames`.
        let result = unsafe { self.processor.process(&mut data) };
        self.shown.try_fill_from(&self.shown_in_block);

        let context = &mut self.context;
        context.projectTimeSamples += frames as i64;
        context.continousTimeSamples += frames as i64;
        let seconds = context.projectTimeSamples as f64 / context.sampleRate;
        context.projectTimeMusic = seconds * context.tempo / 60.0;
        result == kResultOk
    }
}

fn point_at(channels: &mut Channels, buses: &[usize]) -> Vec<AudioBusBuffers> {
    let mut pointers = channels.pointers();
    (buses.iter())
        .map(|count| {
            let (bus, rest) = std::mem::take(&mut pointers).split_at_mut(*count);
            pointers = rest;
            AudioBusBuffers {
                numChannels: *count as i32,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: bus.as_mut_ptr(),
                },
            }
        })
        .collect()
}
