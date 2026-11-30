//! Shared delay geometry for the eight-line reverb.

use crate::error::Error;

/// Convert each fixed delay to frames by rounding ties to even, with a
/// minimum of one frame per line.
pub fn delay_frames(sample_rate: f64) -> Result<[i64; 8], Error> {
    if !sample_rate.is_finite() || sample_rate <= 0.0 {
        return Err(Error::Invalid(
            "reverb sample rate must be positive and finite".into(),
        ));
    }
    let frames = DELAYS_SECONDS.map(|delay| (delay * sample_rate).round_ties_even().max(1.0));
    if frames.iter().any(|&length| length >= i64::MAX as f64) {
        return Err(Error::ArithmeticRange);
    }
    Ok(frames.map(|length| length as i64))
}

const DELAYS_SECONDS: [f64; 8] = [
    0.0297, 0.0371, 0.0411, 0.0437, 0.0531, 0.0617, 0.0713, 0.0797,
];
