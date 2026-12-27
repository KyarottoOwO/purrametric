use crate::cleaner::HOP;

/// How much of the sound has to be voice to open the gate, and to keep it open.
const OPENS_ABOVE: f32 = 0.6;
const STAYS_OPEN_ABOVE: f32 = 0.3;
const HOPS_HELD_OPEN: u32 = 25;
const CLOSED_GAIN: f32 = 0.01;
const CLOSING_FACTOR_PER_HOP: f32 = 0.6;

/// Mutes what is left while nobody speaks.
pub struct VoiceGate {
    gain: f32,
    is_open: bool,
    hops_without_voice: u32,
}

impl VoiceGate {
    pub fn new() -> VoiceGate {
        VoiceGate {
            gain: 1.0,
            is_open: true,
            hops_without_voice: 0,
        }
    }

    /// `voice` was computed from sound newer than the hops, so the gate opens ahead of a word.
    pub fn apply(&mut self, is_on: bool, voice: f32, hops: &mut [[f32; HOP]]) {
        let target = if is_on { self.follow(voice) } else { 1.0 };
        if self.gain == 1.0 && target == 1.0 {
            return;
        }
        let step = (target - self.gain) / HOP as f32;
        for hop in hops {
            for (i, sample) in hop.iter_mut().enumerate() {
                *sample *= self.gain + step * (i + 1) as f32;
            }
        }
        self.gain = target;
    }

    fn follow(&mut self, voice: f32) -> f32 {
        let threshold = if self.is_open {
            STAYS_OPEN_ABOVE
        } else {
            OPENS_ABOVE
        };
        if voice >= threshold {
            self.hops_without_voice = 0;
            self.is_open = true;
        } else {
            self.hops_without_voice = self.hops_without_voice.saturating_add(1);
            self.is_open &= self.hops_without_voice <= HOPS_HELD_OPEN;
        }
        if self.is_open {
            1.0
        } else {
            (self.gain * CLOSING_FACTOR_PER_HOP).max(CLOSED_GAIN)
        }
    }
}
