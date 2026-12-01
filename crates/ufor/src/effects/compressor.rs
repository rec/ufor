//! Static gain reduction for linked peak compression.

use crate::error::Error;

/// Return the unsmoothed gain reduction in dB for a linear peak amplitude.
/// A zero peak produces no reduction, and a zero-width knee is a hard knee.
pub fn target_reduction(
    peak: f64,
    threshold_db: f64,
    ratio: f64,
    knee_db: f64,
) -> Result<f64, Error> {
    if !peak.is_finite()
        || peak < 0.0
        || !threshold_db.is_finite()
        || !ratio.is_finite()
        || ratio < 1.0
        || !knee_db.is_finite()
        || knee_db < 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    if peak == 0.0 {
        return Ok(0.0);
    }
    let relative_db = 20.0 * peak.log10() - threshold_db;
    let slope = 1.0 / ratio - 1.0;
    let reduction = if relative_db <= -knee_db / 2.0 {
        0.0
    } else if relative_db >= knee_db / 2.0 {
        slope * relative_db
    } else {
        (0.5 * slope * knee_db) * (relative_db / knee_db + 0.5).powi(2)
    };
    if !reduction.is_finite() {
        return Err(Error::ArithmeticRange);
    }
    Ok(reduction)
}
