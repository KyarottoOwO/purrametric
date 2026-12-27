//! How changed parameters get from the window to the sound and back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;
use std::sync::Mutex;

use vst3::Steinberg::Vst::{
    IParamValueQueue, IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait, ParamID,
    ParamValue,
};
use vst3::Steinberg::{int32, kInvalidArgument, kResultFalse, kResultOk, tresult};
use vst3::{Class, ComPtr, ComWrapper};

use super::stream::write_if_wanted;

/// Changes of a whole preset can be more; the rest follows with the next block.
pub const MOST_CHANGES: usize = 256;

/// The newest value of each changed parameter, waiting for the other thread.
#[derive(Default)]
pub struct Mailbox(Mutex<HashMap<ParamID, ParamValue>>);

impl Mailbox {
    /// Room for [`MOST_CHANGES`], so an audio thread can fill it without allocating.
    pub fn with_room() -> Mailbox {
        Mailbox(Mutex::new(HashMap::with_capacity(2 * MOST_CHANGES)))
    }

    pub fn put(&self, id: ParamID, value: ParamValue) {
        self.lock().insert(id, value);
    }

    pub fn take_all(&self) -> Vec<(ParamID, ParamValue)> {
        self.lock().drain().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ParamID, ParamValue>> {
        self.0.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// Moves what fits into `changes`. Leaves everything for later if the window's thread is at
    /// it right now, so an audio thread can call this.
    pub fn try_move_to(&self, changes: &Changes) {
        if let Ok(mut waiting) = self.0.try_lock() {
            waiting.retain(|id, value| !changes.add(*id, *value));
        }
    }

    /// The other way round. What doesn't fit is lost; these are only values to show.
    pub fn try_fill_from(&self, changes: &Changes) {
        if let Ok(mut waiting) = self.0.try_lock() {
            for (id, value) in changes.last_values() {
                if waiting.len() < MOST_CHANGES || waiting.contains_key(&id) {
                    waiting.insert(id, value);
                }
            }
        }
    }
}

/// The values of one parameter within a block, by frame.
struct Queue {
    parameter: Cell<ParamID>,
    points: RefCell<Vec<(int32, ParamValue)>>,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.parameter.get()
    }

    unsafe fn getPointCount(&self) -> int32 {
        self.points.borrow().len() as int32
    }

    unsafe fn getPoint(&self, index: int32, frame: *mut int32, value: *mut ParamValue) -> tresult {
        let points = self.points.borrow();
        let point = usize::try_from(index).ok().and_then(|at| points.get(at));
        let Some(&(at_frame, normalized)) = point else {
            return kInvalidArgument;
        };
        // SAFETY: null, or places for the results.
        unsafe {
            write_if_wanted(frame, at_frame);
            write_if_wanted(value, normalized);
        }
        kResultOk
    }

    unsafe fn addPoint(&self, frame: int32, value: ParamValue, index: *mut int32) -> tresult {
        let mut points = self.points.borrow_mut();
        let place = points.partition_point(|(at, _)| *at < frame);
        if points.get(place).is_some_and(|(at, _)| *at == frame) {
            points[place].1 = value;
        } else if points.len() < points.capacity() {
            points.insert(place, (frame, value));
        } else {
            return kResultFalse;
        }
        // SAFETY: null, or a place for the result.
        unsafe { write_if_wanted(index, place as int32) };
        kResultOk
    }
}

/// The parameters that change within a block. Made with all the memory it will ever use, because
/// plugins fill it on the audio thread.
pub struct Changes {
    queues: Vec<(ComWrapper<Queue>, ComPtr<IParamValueQueue>)>,
    used: Cell<usize>,
}

impl Changes {
    pub fn new(parameters: usize, points: usize) -> ComWrapper<Changes> {
        let queue = || {
            let queue = ComWrapper::new(Queue {
                parameter: Cell::new(0),
                points: RefCell::new(Vec::with_capacity(points)),
            });
            let pointer = queue.to_com_ptr().expect("it is an IParamValueQueue");
            (queue, pointer)
        };
        ComWrapper::new(Changes {
            queues: std::iter::repeat_with(queue).take(parameters).collect(),
            used: Cell::new(0),
        })
    }

    pub fn clear(&self) {
        for (queue, _) in &self.queues[..self.used.get()] {
            queue.points.borrow_mut().clear();
        }
        self.used.set(0);
    }

    /// For a parameter that isn't in here yet. False when there is no room.
    fn add(&self, id: ParamID, value: ParamValue) -> bool {
        let Some(place) = self.start_queue(id) else {
            return false;
        };
        self.queues[place].0.points.borrow_mut().push((0, value));
        true
    }

    fn start_queue(&self, id: ParamID) -> Option<usize> {
        let place = self.used.get();
        self.queues.get(place)?.0.parameter.set(id);
        self.used.set(place + 1);
        Some(place)
    }

    fn last_values(&self) -> impl Iterator<Item = (ParamID, ParamValue)> {
        (self.queues[..self.used.get()].iter()).filter_map(|(queue, _)| {
            let last = queue.points.borrow().last().copied();
            last.map(|(_, value)| (queue.parameter.get(), value))
        })
    }
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used.get() as int32
    }

    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        let used = &self.queues[..self.used.get()];
        let queue = usize::try_from(index).ok().and_then(|at| used.get(at));
        queue.map_or(ptr::null_mut(), |(_, queue)| queue.as_ptr())
    }

    unsafe fn addParameterData(
        &self,
        id: *const ParamID,
        index: *mut int32,
    ) -> *mut IParamValueQueue {
        // SAFETY: null, or an id.
        let Some(&id) = (unsafe { id.as_ref() }) else {
            return ptr::null_mut();
        };
        let known = (self.queues[..self.used.get()].iter())
            .position(|(queue, _)| queue.parameter.get() == id);
        let Some(place) = known.or_else(|| self.start_queue(id)) else {
            return ptr::null_mut();
        };
        // SAFETY: null, or a place for the result.
        unsafe { write_if_wanted(index, place as int32) };
        self.queues[place].1.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_preset_takes_several_blocks_and_loses_nothing() {
        let mailbox = Mailbox::default();
        for id in 0..600 {
            mailbox.put(id, 0.1);
            mailbox.put(id, f64::from(id) / 600.0);
        }
        let changes = Changes::new(MOST_CHANGES, 1);
        let mut seen = HashMap::new();
        for _ in 0..3 {
            changes.clear();
            mailbox.try_move_to(&changes);
            seen.extend(changes.last_values());
        }
        assert_eq!(seen.len(), 600);
        assert_eq!(seen[&300], 0.5);
        assert!(mailbox.take_all().is_empty());
    }
}
