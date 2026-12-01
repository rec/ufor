//! Scalar dynamics updates driven by a host-provided detector peak.

use super::smoothing;
use crate::error::Error;

/// Gate state starts closed. Elapsed hold counts consecutive low frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct GateState {
    pub gain: f64,
    pub opened: bool,
    pub elapsed: i64,
}

impl GateState {
    /// Advance the gate by one frame, using the current hold and thresholds.
    pub fn advance(&mut self, peak: f64, parameters: [f64; 5], rate: f64) -> Result<f64, Error> {
        let [threshold, hysteresis, hold, attack, release] = parameters;
        let closing = threshold - hysteresis;
        if hysteresis < 0.0 || !closing.is_finite() || self.elapsed < 0 {
            return Err(Error::ArithmeticRange);
        }
        let frames = gate_hold_frames(hold, rate)?;
        let level = peak_db(peak)?;
        let (opened, elapsed) = if level >= threshold || (self.opened && level >= closing) {
            (true, 0)
        } else if self.opened && self.elapsed < frames {
            (true, self.elapsed + 1)
        } else {
            (false, 0)
        };
        let gain = smooth_gain(self.gain, f64::from(opened), attack, release, rate)?;
        *self = Self {
            gain,
            opened,
            elapsed,
        };
        Ok(gain)
    }
}

/// Convert gate hold to a whole-frame count, rounding up.
pub fn gate_hold_frames(seconds: f64, rate: f64) -> Result<i64, Error> {
    let frames = (seconds * rate).ceil();
    if seconds < 0.0
        || !rate.is_finite()
        || rate <= 0.0
        || !frames.is_finite()
        || frames >= i64::MAX as f64
    {
        return Err(Error::ArithmeticRange);
    }
    Ok(frames as i64)
}

/// Advance the linked downward expander by one frame.
pub fn expand_gain(gain: f64, peak: f64, parameters: [f64; 4], rate: f64) -> Result<f64, Error> {
    let [threshold, ratio, attack, release] = parameters;
    if !threshold.is_finite() || !ratio.is_finite() || ratio < 1.0 {
        return Err(Error::ArithmeticRange);
    }
    let level = peak_db(peak)?;
    let target = if ratio == 1.0 || level >= threshold {
        1.0
    } else {
        10_f64.powf(((ratio - 1.0) * (level - threshold)) / 20.0)
    };
    smooth_gain(gain, target, attack, release, rate)
}

/// Return the updated limiter gain and linear ceiling. The peak comes from the
/// host's inclusive look-ahead window.
pub fn limit_gain(
    gain: f64,
    peak: f64,
    ceiling_db: f64,
    release: f64,
    rate: f64,
) -> Result<(f64, f64), Error> {
    if !(0.0..=1.0).contains(&gain)
        || !peak.is_finite()
        || peak < 0.0
        || !ceiling_db.is_finite()
        || ceiling_db > 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let ceiling = 10_f64.powf(ceiling_db / 20.0);
    let target = if peak == 0.0 {
        1.0
    } else {
        (ceiling / peak).min(1.0)
    };
    let weight = smoothing::coefficient(release, rate)?;
    let released = if release == 0.0 {
        1.0
    } else {
        gain + (1.0 - gain) * weight
    };
    Ok((target.min(released), ceiling))
}

fn peak_db(peak: f64) -> Result<f64, Error> {
    if !peak.is_finite() || peak < 0.0 {
        return Err(Error::ArithmeticRange);
    }
    Ok(20.0 * peak.log10())
}

fn smooth_gain(gain: f64, target: f64, attack: f64, release: f64, rate: f64) -> Result<f64, Error> {
    if !(0.0..=1.0).contains(&gain)
        || !attack.is_finite()
        || attack < 0.0
        || !release.is_finite()
        || release < 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let seconds = if target > gain { attack } else { release };
    let weight = smoothing::coefficient(seconds, rate)?;
    Ok(if seconds == 0.0 {
        target
    } else {
        gain + (target - gain) * weight
    })
}
