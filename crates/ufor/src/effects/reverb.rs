//! Shared delay geometry and feedback coefficients for the eight-line reverb.

use crate::error::Error;
use std::f64::consts::PI;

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

/// Return the one-pole damping coefficient and the feedback gains in delay
/// line order. Both successful and failed evaluations are allocation-free.
pub fn coefficients(
    lengths: [i64; 8],
    decay_seconds: f64,
    damping_hz: f64,
    sample_rate: f64,
) -> Result<(f64, [f64; 8]), Error> {
    if [decay_seconds, damping_hz, sample_rate]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err(Error::ArithmeticRange);
    }
    let damping = (-2.0 * PI * damping_hz / sample_rate).exp();
    if !(0.0..1.0).contains(&damping) {
        return Err(Error::ArithmeticRange);
    }
    let mut gains = [0.0; 8];
    for (gain, length) in gains.iter_mut().zip(lengths) {
        *gain = 10.0_f64.powf(-3.0 * length as f64 / (sample_rate * decay_seconds));
        if !(0.0..1.0).contains(gain) {
            return Err(Error::ArithmeticRange);
        }
    }
    Ok((damping, gains))
}

const DELAYS_SECONDS: [f64; 8] = [
    0.0297, 0.0371, 0.0411, 0.0437, 0.0531, 0.0617, 0.0713, 0.0797,
];
