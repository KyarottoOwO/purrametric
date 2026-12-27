/// A volume that glides to its target instead of jumping, which would click.
pub struct Ramp {
    now: f32,
    target: f32,
    step: f32,
    frames_left: u32,
    length: u32,
}

impl Ramp {
    pub fn new(value: f32, sample_rate: f64, seconds: f64) -> Ramp {
        Ramp {
            now: value,
            target: value,
            step: 0.0,
            frames_left: 0,
            length: (sample_rate * seconds).max(1.0) as u32,
        }
    }

    pub fn set(&mut self, target: f32) {
        if target != self.target {
            self.target = target;
            self.frames_left = self.length;
            self.step = (target - self.now) / self.length as f32;
        }
    }

    /// Jumps to the target.
    pub fn settle(&mut self) {
        self.now = self.target;
        self.frames_left = 0;
    }

    pub fn is_at(&self, value: f32) -> bool {
        self.frames_left == 0 && self.now == value
    }

    pub fn next_gain(&mut self) -> f32 {
        if self.frames_left > 0 {
            self.frames_left -= 1;
            self.now = if self.frames_left == 0 {
                self.target
            } else {
                self.now + self.step
            };
        }
        self.now
    }

    pub fn apply(&mut self, interleaved: &mut [f32], channels: usize) {
        if self.is_at(1.0) {
            return;
        }
        for frame in interleaved.chunks_exact_mut(channels) {
            let gain = self.next_gain();
            for sample in frame {
                *sample *= gain;
            }
        }
    }
}
