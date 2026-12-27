/// The widest group of outputs computed together: eight AVX registers, enough to keep the
/// multipliers busy while earlier sums are still on their way.
pub const WIDE: usize = 64;
pub const NARROW: usize = 16;

/// `FMA` says that the processor can multiply and add in one step. Without it `mul_add` would be a
/// slow function call.
#[inline(always)]
pub fn mul_add<const FMA: bool>(a: f32, b: f32, sum: f32) -> f32 {
    if FMA { a.mul_add(b, sum) } else { a * b + sum }
}

/// Adds the products of `inputs` and one panel of a matrix to `outputs`.
#[inline(always)]
pub fn add_products<const FMA: bool, const N: usize>(
    panel: &[f32],
    inputs: &[f32],
    outputs: &mut [f32; N],
) {
    let (rows, _) = panel.as_chunks::<N>();
    let mut sums = *outputs;
    for (row, input) in rows.iter().zip(inputs) {
        for (sum, weight) in sums.iter_mut().zip(row) {
            *sum = mul_add::<FMA>(*weight, *input, *sum);
        }
    }
    *outputs = sums;
}

/// Sums in lanes, which compilers may not do by themselves with floats.
#[inline(always)]
pub fn dot<const FMA: bool>(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0; NARROW];
    let (a, _) = a.as_chunks::<NARROW>();
    let (b, _) = b.as_chunks::<NARROW>();
    for (a, b) in a.iter().zip(b) {
        for ((sum, a), b) in sums.iter_mut().zip(a).zip(b) {
            *sum = mul_add::<FMA>(*a, *b, *sum);
        }
    }
    sums.iter().sum()
}

/// Within a few units in the last place of the real one. The coefficients are those of Eigen's
/// `ptanh`.
#[inline(always)]
pub fn tanh<const FMA: bool>(x: f32) -> f32 {
    const ODD: [f32; 7] = [
        -2.760_768_5e-16,
        2.000_188e-13,
        -8.604_672e-11,
        5.122_297e-8,
        1.485_722_4e-5,
        6.372_619_3e-4,
        4.893_525e-3,
    ];
    const EVEN: [f32; 4] = [
        1.198_258_4e-6,
        1.185_347_1e-4,
        2.268_434_6e-3,
        4.893_525_3e-3,
    ];
    let x = x.clamp(-7.904_999, 7.904_999);
    let squared = x * x;
    let polynomial = |coefficients: &[f32]| {
        let mut sum = coefficients[0];
        for coefficient in &coefficients[1..] {
            sum = mul_add::<FMA>(sum, squared, *coefficient);
        }
        sum
    };
    x * polynomial(&ODD) / polynomial(&EVEN)
}

#[inline(always)]
pub fn sigmoid<const FMA: bool>(x: f32) -> f32 {
    mul_add::<FMA>(tanh::<FMA>(0.5 * x), 0.5, 0.5)
}

#[inline(always)]
pub fn relu(values: &mut [f32]) {
    for value in values {
        *value = value.max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tanh_is_close_to_the_real_one() {
        for i in -10_000..=10_000 {
            let x = i as f32 / 1000.0;
            let error = (tanh::<false>(x) - x.tanh()).abs();
            assert!(error < 1e-6, "{error} off at {x}");
        }
    }
}
