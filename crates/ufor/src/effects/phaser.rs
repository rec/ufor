//! Shared coefficient preparation for the phaser's all-pass stages.

use crate::error::Error;
use std::f64::consts::PI;

/// Prepare the stable all-pass coefficient at a normalized sweep position.
/// The swept frequency must be below half the sample rate.
pub fn coefficient(
    center_hz: f64,
    depth_cents: f64,
    sweep: f64,
    sample_rate: f64,
) -> Result<f64, Error> {
    if !center_hz.is_finite()
        || center_hz <= 0.0
        || !depth_cents.is_finite()
        || depth_cents < 0.0
        || !(-1.0..=1.0).contains(&sweep)
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let exponent = center_hz.log2() + depth_cents * sweep / 1200.0;
    if !exponent.is_finite() || exponent >= (sample_rate / 2.0).log2() {
        return Err(Error::ArithmeticRange);
    }
    let tangent = (PI * exponent.exp2() / sample_rate).tan();
    let coefficient = (tangent - 1.0) / (tangent + 1.0);
    if !(-1.0 < coefficient && coefficient < 1.0) {
        return Err(Error::ArithmeticRange);
    }
    Ok(coefficient)
}
