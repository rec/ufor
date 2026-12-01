//! Shared coefficient preparation for the one-pole high-pass filter.

use crate::error::Error;
use std::f64::consts::PI;

/// Prepare the normalized all-pass coefficient for a cutoff below Nyquist.
pub fn coefficient(cutoff_hz: f64, sample_rate: f64) -> Result<f64, Error> {
    if !cutoff_hz.is_finite()
        || !sample_rate.is_finite()
        || cutoff_hz <= 0.0
        || cutoff_hz >= sample_rate / 2.0
    {
        return Err(Error::ArithmeticRange);
    }
    allpass_coefficient(PI * (cutoff_hz / sample_rate))
}

pub(super) fn allpass_coefficient(angle: f64) -> Result<f64, Error> {
    let tangent = angle.tan();
    let value = (tangent - 1.0) / (tangent + 1.0);
    if !(-1.0 < value && value < 1.0) {
        return Err(Error::ArithmeticRange);
    }
    Ok(value)
}
