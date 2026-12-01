//! Signed, deterministic quantization for captured bitcrusher frames.

use crate::error::Error;

/// Quantize one captured frame into caller-owned storage. Ties round away
/// from zero and the positive endpoint is one step below unity.
pub fn quantize_frame(input: &[f64], output: &mut [f64], bits: i64) -> Result<(), Error> {
    if input.len() != output.len()
        || !(1..=24).contains(&bits)
        || input.iter().any(|value| !value.is_finite())
    {
        return Err(Error::ArithmeticRange);
    }
    let step = 2.0_f64.powi(1 - bits as i32);
    for (sample, quantized) in input.iter().zip(output) {
        *quantized = ((sample.clamp(-1.0, 1.0) / step).round() * step).clamp(-1.0, 1.0 - step);
    }
    Ok(())
}
