//! Playing what another device records. The two never agree on how long a second is.

use devices::stream::{CHANNELS, Playback, SAMPLE_RATE};
use dsp::Stretch;
use link::Event;
use windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED;
use windows::core::Result;

const RATE: f64 = SAMPLE_RATE as f64;
/// Sound kept waiting for the moments this thread wakes up late, in frames. Grows by as much when
/// that turns out to be too little again and again, and shrinks when it was enough for long.
const LEAST_RESERVE: f64 = 0.005 * RATE;
const MOST_RESERVE: f64 = 0.040 * RATE;
const OFTEN_SECONDS: f64 = 600.0;
const LONG_SECONDS: f64 = 3600.0;
/// Time in which a step between two pieces of sound that don't belong together fades out.
const STEP_SECONDS: f64 = 0.003;
const INAUDIBLE: f32 = 1e-6;
/// A device that takes nothing for two seconds has stopped without saying so.
const PATIENCE_FRAMES: usize = 2 * SAMPLE_RATE as usize;

/// Plays sound soon after it was recorded, and keeps that delay the same for as long as it runs.
pub struct Output {
    playback: Playback,
    stretch: Stretch,
    pace: Pace,
    is_started: bool,
    /// Set when the next frame doesn't follow the last one.
    is_cut: bool,
    outgoing: Vec<f32>,
    frames_to_skip: usize,
    last: [f32; CHANNELS],
    step: [f32; CHANNELS],
    step_decay: f32,
    /// Since the device last took any.
    frames_refused: usize,
    gaps: u32,
}

impl Output {
    pub fn open(device_id: &str) -> Result<Output> {
        let playback = Playback::open(device_id)?;
        let period = f64::from(playback.period_frames()?);
        Ok(Output {
            playback,
            stretch: Stretch::new(),
            pace: Pace::new(period),
            is_started: false,
            is_cut: false,
            outgoing: Vec::with_capacity(SAMPLE_RATE as usize / 5 * CHANNELS),
            frames_to_skip: 0,
            last: [0.0; CHANNELS],
            step: [0.0; CHANNELS],
            step_decay: (-1.0 / (STEP_SECONDS * RATE)).exp() as f32,
            frames_refused: 0,
            gaps: 0,
        })
    }

    /// Plays interleaved stereo that was recorded `waited` seconds ago. Returns how long after that
    /// it will be heard, once the device's clock tells.
    pub fn play(&mut self, sound: &[f32], waited: f64) -> Result<Option<f64>> {
        if !self.is_started {
            self.write_silence(self.pace.cushion())?;
            self.write(sound, 1.0)?;
            self.playback.start()?;
            self.is_started = true;
            return Ok(None);
        }
        if self.frames_to_skip > 0 {
            self.write(sound, 1.0)?;
            return Ok(None);
        }
        let queued = self.playback.queued()?;
        let is_dry = queued.in_buffer == 0 && !self.pace.is_starting();
        let advice = match queued.unheard {
            _ if is_dry => self.pace.refill(waited),
            Some(unheard) => self.pace.advice(Moment {
                waited,
                in_buffer: f64::from(queued.in_buffer),
                unheard,
                passed: (sound.len() / CHANNELS) as f64 / RATE,
            }),
            None => Advice::Play { speed: 1.0 },
        };
        if is_dry {
            self.last = [0.0; CHANNELS];
        }
        self.gaps += u32::from(!matches!(advice, Advice::Play { .. }));
        match advice {
            Advice::Play { speed } => self.write(sound, speed)?,
            Advice::Skip { frames } => {
                self.frames_to_skip = frames as usize;
                self.write(sound, 1.0)?;
            }
            Advice::Pause { frames } => {
                self.write_silence(frames)?;
                self.write(sound, 1.0)?;
            }
        }
        Ok(queued.unheard.map(|unheard| waited + unheard / RATE))
    }

    /// Set when [`Output::look`] should be called, while there is something to learn from it.
    pub fn wants_look(&self) -> Option<&Event> {
        (self.is_started && self.pace.is_measuring()).then(|| self.playback.fetched())
    }

    /// Sees how much is on its way right after the device has fetched, which is the most there
    /// ever is.
    pub fn look(&mut self) -> Result<()> {
        let queued = self.playback.queued()?;
        if let Some(unheard) = queued.unheard {
            let on_the_way = unheard - f64::from(queued.in_buffer);
            self.pace.on_the_way.saw(on_the_way, 0.0);
        }
        Ok(())
    }

    /// How often sound was missing or had to be left out.
    #[cfg(test)]
    pub fn gaps(&self) -> u32 {
        self.gaps
    }

    fn write_silence(&mut self, frames: f64) -> Result<()> {
        self.outgoing.clear();
        let samples = frames.max(0.0) as usize * CHANNELS;
        self.outgoing
            .resize(samples.min(self.outgoing.capacity()), 0.0);
        self.is_cut = true;
        self.send()?;
        self.is_cut = true;
        Ok(())
    }

    fn write(&mut self, sound: &[f32], speed: f64) -> Result<()> {
        let skipped = self.frames_to_skip.min(sound.len() / CHANNELS);
        self.frames_to_skip -= skipped;
        self.is_cut |= skipped > 0;
        self.outgoing.clear();
        let outgoing = &mut self.outgoing;
        (self.stretch).process(&sound[skipped * CHANNELS..], speed, |frame| {
            outgoing.extend(frame);
        });
        self.send()
    }

    fn send(&mut self) -> Result<()> {
        let (frames, _) = self.outgoing.as_chunks_mut::<CHANNELS>();
        if let (true, Some(first)) = (self.is_cut, frames.first()) {
            self.step = std::array::from_fn(|channel| self.last[channel] - first[channel]);
            self.is_cut = false;
        }
        if self.step.iter().any(|step| step.abs() > INAUDIBLE) {
            for frame in &mut *frames {
                for (sample, step) in frame.iter_mut().zip(&mut self.step) {
                    *sample += *step;
                    *step *= self.step_decay;
                }
            }
        }
        if let Some(last) = frames.last() {
            self.last = *last;
        }
        let count = frames.len();
        let written = self.playback.write(&self.outgoing)?;
        self.is_cut |= written < count;
        self.frames_refused = if written > 0 {
            0
        } else {
            self.frames_refused + count
        };
        if self.frames_refused > PATIENCE_FRAMES {
            return Err(AUDCLNT_E_DEVICE_INVALIDATED.into());
        }
        Ok(())
    }
}

/// What is known right before a block is played. Times are in seconds, the rest in frames.
#[derive(Clone, Copy, Debug)]
struct Moment {
    /// Since the block was recorded.
    waited: f64,
    in_buffer: f64,
    unheard: f64,
    /// Since the last block.
    passed: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Advice {
    Play { speed: f64 },
    Skip { frames: f64 },
    Pause { frames: f64 },
}

/// Finds the speed at which sound has to be played so that its delay stays the same.
struct Pace {
    /// Frames the playing device fetches at once.
    period: f64,
    reserve: f64,
    /// Seconds since there was nothing left to play.
    calm: f64,
    phase: Phase,
    /// Seconds since the phase began.
    age: f64,
    /// How long after recording sound usually arrives here.
    usual_wait: f64,
    waits_seen: f64,
    /// Frames that have left the buffer and aren't heard yet. As many more as the device fetches
    /// at once right after it did.
    on_the_way: Peak,
    /// Frames by which sound arrives here later than usual.
    lateness: Peak,
    /// How much faster the recording device's clock runs.
    drift: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Both devices are starting, with bursts and pauses that mean nothing.
    Starting,
    /// Getting to know the devices.
    Measuring,
    /// Finding out what a gap has changed. Some devices' clocks go on elsewhere after one.
    MeasuringAgain,
    Steady,
}

const STARTING_SECONDS: f64 = 0.3;
const MEASURING_SECONDS: f64 = 0.4;

/// A critically damped loop that settles within some seconds, so the pitch moves slowly.
const PROPORTIONAL_GAIN: f64 = 0.4;
const INTEGRAL_GAIN: f64 = 0.04;
/// A thirtieth of a semitone, which nobody hears, and several times what real clocks are off.
const MAX_CORRECTION: f64 = 0.002;
const MEMORY_SECONDS: f64 = 10.0;
/// More or less delay than wanted by this much is cut away or filled up, since working it off
/// would take too long.
const WORTH_A_CUT: f64 = 0.020 * RATE;
/// The same for the first second, when hardly anybody listens yet.
const WORTH_AN_EARLY_CUT: f64 = 0.002 * RATE;

impl Pace {
    fn new(period: f64) -> Pace {
        Pace {
            period,
            reserve: LEAST_RESERVE,
            calm: OFTEN_SECONDS,
            phase: Phase::Starting,
            age: 0.0,
            usual_wait: 0.0,
            waits_seen: 0.0,
            on_the_way: Peak::new(period),
            lateness: Peak::new(period),
            drift: 0.0,
        }
    }

    fn is_measuring(&self) -> bool {
        matches!(self.phase, Phase::Measuring | Phase::MeasuringAgain)
    }

    fn is_starting(&self) -> bool {
        self.phase == Phase::Starting
    }

    /// Frames of silence that go out first. Devices fetch several times at once when they start.
    fn cushion(&self) -> f64 {
        self.reserve + 3.0 * self.period
    }

    /// What to do with a block recorded `waited` seconds ago when nothing is left to play. After
    /// a pause everything comes at once, and only the newest of it is still wanted.
    fn refill(&mut self, waited: f64) -> Advice {
        if self.phase != Phase::Measuring {
            if self.calm < OFTEN_SECONDS {
                self.reserve = (self.reserve + LEAST_RESERVE).min(MOST_RESERVE);
            }
            self.calm = 0.0;
            self.enter(Phase::MeasuringAgain);
        }
        let late = self.frames_late(waited);
        cut(late - self.reserve - self.period / 2.0)
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.age = 0.0;
        if phase == Phase::Steady {
            self.on_the_way.settle();
            self.lateness.settle();
        } else {
            self.on_the_way = Peak::new(self.period);
            self.lateness = Peak::new(self.period);
        }
    }

    fn advice(&mut self, moment: Moment) -> Advice {
        self.age += moment.passed;
        if self.phase == Phase::Starting {
            if self.age > STARTING_SECONDS {
                self.enter(Phase::Measuring);
            }
            return Advice::Play { speed: 1.0 };
        }
        self.observe(moment);
        let mut worth_a_cut = WORTH_A_CUT;
        if self.phase != Phase::Steady {
            if self.age < MEASURING_SECONDS {
                let speed = 1.0 + self.drift;
                return Advice::Play { speed };
            }
            if self.phase == Phase::Measuring {
                worth_a_cut = WORTH_AN_EARLY_CUT;
            }
            self.enter(Phase::Steady);
        }

        let late = self.frames_late(moment.waited);
        let deepest_dip = self.on_the_way.height + self.lateness.height;
        let excess = moment.unheard + late - deepest_dip - self.reserve;
        if excess.abs() > worth_a_cut {
            // Whatever the clock says, there has to be something left to play.
            let most = (moment.in_buffer + late - self.reserve).max(0.0);
            return cut(excess.min(most));
        }
        self.calm += moment.passed;
        if self.calm > LONG_SECONDS {
            self.calm = OFTEN_SECONDS;
            self.reserve = (self.reserve - LEAST_RESERVE).max(LEAST_RESERVE);
        }
        let excess = excess / RATE;
        let correction = PROPORTIONAL_GAIN * excess + self.drift;
        if correction.abs() < MAX_CORRECTION {
            self.drift += INTEGRAL_GAIN * excess * moment.passed;
        }
        Advice::Play {
            speed: 1.0 + correction.clamp(-MAX_CORRECTION, MAX_CORRECTION),
        }
    }

    fn observe(&mut self, moment: Moment) {
        self.waits_seen = (self.waits_seen + moment.passed).min(MEMORY_SECONDS);
        self.usual_wait += (moment.waited - self.usual_wait) * moment.passed / self.waits_seen;
        let on_the_way = moment.unheard - moment.in_buffer;
        self.on_the_way.saw(on_the_way, moment.passed);
        let late = self.frames_late(moment.waited);
        self.lateness.saw(late, moment.passed);
    }

    fn frames_late(&self, waited: f64) -> f64 {
        (waited - self.usual_wait) * RATE
    }
}

fn cut(excess: f64) -> Advice {
    if excess > 0.0 {
        Advice::Skip { frames: excess }
    } else {
        Advice::Pause { frames: -excess }
    }
}

/// The highest value there usually is.
struct Peak {
    period: f64,
    height: f64,
    /// The highest in each of the last few seconds, newest first.
    recent: [f64; 3],
    seconds: f64,
}

impl Peak {
    fn new(period: f64) -> Peak {
        Peak {
            period,
            height: 0.0,
            recent: [f64::NEG_INFINITY; 3],
            seconds: 0.0,
        }
    }

    /// Goes by what was seen so far.
    fn settle(&mut self) {
        self.height = self.recent[0];
        self.recent = [self.height; 3];
        self.seconds = 0.0;
    }

    fn saw(&mut self, value: f64, passed: f64) {
        self.recent[0] = self.recent[0].max(value);
        self.seconds += passed;
        if self.seconds < 1.0 {
            return;
        }
        // One odd moment means nothing. Only when all of the last seconds don't fit any more has
        // the device changed its ways.
        let lowest = self.recent.iter().copied().fold(f64::INFINITY, f64::min);
        let highest = self
            .recent
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        if lowest > self.height {
            self.height = lowest;
        } else if highest < self.height - 1.5 * self.period {
            self.height = highest;
        }
        self.recent = [f64::NEG_INFINITY, self.recent[0], self.recent[1]];
        self.seconds = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two devices that fetch and bring 10 ms at a time, with clocks that differ by `drift`, for a
    /// thread that wakes up late now and then. Returns the lowest and highest delay once settled,
    /// and the number of gaps.
    fn simulate(drift: f64, offset: f64, seconds: f64) -> (f64, f64, u32) {
        const PERIOD: f64 = 480.0;
        const TRAVEL: f64 = 700.0;
        let mut pace = Pace::new(PERIOD);
        let mut written = pace.cushion() + PERIOD;
        let (mut lowest, mut highest, mut gaps) = (f64::INFINITY, 0.0f64, 0);
        let mut random = 1u32;
        for block in 1..(seconds * 100.0) as u64 {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let late = f64::from(random >> 16) / 65_536.0;
            let late = if random.is_multiple_of(100) {
                0.004
            } else {
                0.001
            } * late;
            let recorded_at = block as f64 * PERIOD / RATE / (1.0 + drift);
            let now = recorded_at + 0.012 + late;
            let fetched = ((now * RATE + offset) / PERIOD).floor() * PERIOD;
            let moment = Moment {
                waited: now - recorded_at,
                in_buffer: (written - fetched).max(0.0),
                unheard: written - now * RATE + TRAVEL,
                passed: PERIOD / RATE,
            };
            if pace.age > 30.0 {
                gaps += u32::from(moment.in_buffer == 0.0);
                let delay = moment.waited + moment.unheard / RATE;
                (lowest, highest) = (lowest.min(delay), highest.max(delay));
            }
            if pace.is_measuring() {
                pace.on_the_way.saw(TRAVEL + offset, 0.0);
            }
            written += match pace.advice(moment) {
                Advice::Play { speed } => PERIOD / speed,
                Advice::Skip { frames } => PERIOD - frames,
                Advice::Pause { frames } => PERIOD + frames,
            };
        }
        assert!((pace.drift - drift).abs() < 2e-5, "found {}", pace.drift);
        (lowest, highest, gaps)
    }

    #[test]
    fn the_delay_stays_the_same_for_an_hour() {
        let drifts = [0.0, 5e-6, -5e-6, 100e-6, -200e-6, 500e-6];
        for (i, drift) in drifts.into_iter().cycle().take(24).enumerate() {
            let offset = 20.0 * i as f64;
            let (lowest, highest, gaps) = simulate(drift, offset, 3600.0);
            let range = format!("{:.2} to {:.2} ms at {drift}", lowest * 1e3, highest * 1e3);
            assert_eq!(gaps, 0, "{range}");
            assert!(highest - lowest < 0.002, "{range}");
            println!("{range}");
        }
    }
}
