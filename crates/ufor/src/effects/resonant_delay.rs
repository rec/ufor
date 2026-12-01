//! Shared tuning and loop loss for a fixed resonant delay.

use super::highpass;
use crate::error::Error;
use std::f64::consts::PI;

/// Resolve the integer delay length and fractional all-pass tuning coefficient.
pub fn tuning(frequency_hz: f64, damping_hz: f64, sample_rate: f64) -> Result<(i64, f64), Error> {
    if !frequency_hz.is_finite() || frequency_hz <= 0.0 || frequency_hz > sample_rate / 4.0 {
        return Err(Error::ArithmeticRange);
    }
    highpass::coefficient(damping_hz, sample_rate)?;
    let omega = 2.0 * PI * frequency_hz / sample_rate;
    let half_angle_tangent = (omega / 2.0).tan();
    let phase = half_angle_tangent.atan2((PI * damping_hz / sample_rate).tan());
    let period = (2.0 * PI - phase) / omega;
    if !period.is_finite() || period >= i64::MAX as f64 {
        return Err(Error::ArithmeticRange);
    }
    let frames = (period - 0.5).floor() as i64;
    let residual = (2.0 * PI - phase) - frames as f64 * omega;
    let q = (residual / 2.0).tan() / half_angle_tangent;
    let coefficient = (1.0 - q) / (1.0 + q);
    if frames <= 0 || !(0.0 < residual && residual < PI && -1.0 < coefficient && coefficient < 1.0)
    {
        return Err(Error::ArithmeticRange);
    }
    Ok((frames, coefficient))
}

/// Return the per-period feedback gain for a nominal 60 dB decay time.
pub fn loss(frequency_hz: f64, decay_seconds: f64) -> Result<f64, Error> {
    if !frequency_hz.is_finite()
        || !decay_seconds.is_finite()
        || frequency_hz <= 0.0
        || decay_seconds <= 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let gain = ((-3.0 * 10.0_f64.ln() / frequency_hz) / decay_seconds).exp();
    if !(0.0..1.0).contains(&gain) {
        return Err(Error::ArithmeticRange);
    }
    Ok(gain)
}
