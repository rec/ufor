//! One-pole update weights for effect attack and release time constants.

use crate::error::Error;

/// Return the per-frame weight of the distance from the current value to the
/// target. A zero time constant gives an immediate update.
pub fn coefficient(seconds: f64, sample_rate: f64) -> Result<f64, Error> {
    if !seconds.is_finite() || seconds < 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return Err(Error::ArithmeticRange);
    }
    if seconds == 0.0 {
        return Ok(1.0);
    }
    Ok(-(-1.0 / (sample_rate * seconds)).exp_m1())
}
