/// Half floats, little endian, in the order in which `Network` reads them.
static FILE: &[u8] = include_bytes!("weights.f16");

pub struct Weights {
    left: &'static [u8],
}

impl Weights {
    pub fn open() -> Weights {
        Weights { left: FILE }
    }

    pub fn take(&mut self, count: usize) -> Box<[f32]> {
        let (taken, left) = self.left.split_at(count * 2);
        self.left = left;
        let (halves, _) = taken.as_chunks::<2>();
        (halves.iter())
            .map(|half| widen(u16::from_le_bytes(*half)))
            .collect()
    }

    pub fn finish(self) {
        assert!(self.left.is_empty(), "the weights don't fit the network");
    }
}

/// From half to single precision. Infinities don't occur in weights.
fn widen(half: u16) -> f32 {
    const SMALLEST: f32 = 1.0 / (1 << 24) as f32;
    let (exponent, fraction) = (u32::from(half >> 10 & 31), u32::from(half & 1023));
    let size = if exponent == 0 {
        fraction as f32 * SMALLEST
    } else {
        f32::from_bits((exponent + 112) << 23 | fraction << 13)
    };
    if half >> 15 == 1 { -size } else { size }
}

#[cfg(test)]
mod tests {
    use super::widen;

    #[test]
    fn half_floats_widen_exactly() {
        for (half, single) in [
            (0x0000, 0.0),
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3555, 0.333_251_95),
            (0x0001, 5.960_464_5e-8),
            (0x7bff, 65504.0),
        ] {
            assert_eq!(widen(half), single);
        }
    }
}
