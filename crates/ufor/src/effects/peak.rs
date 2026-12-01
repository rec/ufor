//! Peak following, Schmitt-trigger octave division, and transient shaping.

use super::smoothing;
use crate::error::Error;

/// Attack and release weights cached independently of the observed level.
#[derive(Clone, Default)]
pub struct Follower {
    weights: [Option<(f64, f64, f64)>; 2],
}

impl Follower {
    /// Advance one nonnegative peak level and flush it below the state floor.
    #[inline]
    pub fn advance(
        &mut self,
        level: f64,
        peak: f64,
        [attack, release]: [f64; 2],
        rate: f64,
        floor: f64,
    ) -> Result<f64, Error> {
        if [level, peak, attack, release, floor]
            .into_iter()
            .any(|value| !value.is_finite() || value < 0.0)
            || !rate.is_finite()
            || rate <= 0.0
        {
            return Err(Error::ArithmeticRange);
        }
        let increasing = peak > level;
        let seconds = if increasing { attack } else { release };
        let next = if seconds == 0.0 {
            peak
        } else {
            let entry = &mut self.weights[usize::from(!increasing)];
            let weight = match *entry {
                Some((time, cached_rate, weight)) if time == seconds && cached_rate == rate => {
                    weight
                }
                _ => {
                    let weight = smoothing::coefficient(seconds, rate)?;
                    *entry = Some((seconds, rate, weight));
                    weight
                }
            };
            level + (peak - level) * weight
        };
        Ok(if next < floor { 0.0 } else { next })
    }
}

/// Per-channel octave divider state. A zero envelope resets the detector.
#[derive(Clone, Copy, Default)]
pub struct OctaveState {
    pub level: f64,
    pub armed: bool,
    pub positive: bool,
    pub active: bool,
}

impl OctaveState {
    /// Advance the envelope and Schmitt trigger using one signed input sample.
    #[inline]
    pub fn advance(
        &mut self,
        follower: &mut Follower,
        input: f64,
        [threshold, attack, release]: [f64; 3],
        rate: f64,
        floor: f64,
    ) -> Result<f64, Error> {
        if !threshold.is_finite() || threshold <= 0.0 {
            return Err(Error::ArithmeticRange);
        }
        self.level = follower.advance(self.level, input.abs(), [attack, release], rate, floor)?;
        if self.level == 0.0 {
            *self = Self::default();
        } else if input <= -threshold {
            self.armed = true;
        } else if input >= threshold && self.armed {
            self.positive = !self.positive;
            self.active = true;
            self.armed = false;
        }
        Ok(if self.active {
            self.level * if self.positive { 1.0 } else { -1.0 }
        } else {
            0.0
        })
    }
}

/// The two linked detector levels used by the transient shaper.
#[derive(Clone, Default)]
pub struct TransientState {
    pub fast: f64,
    pub slow: f64,
    fast_follower: Follower,
    slow_follower: Follower,
}

impl TransientState {
    /// Advance the two detectors and return the gain for all channels.
    #[inline]
    pub fn advance(
        &mut self,
        peak: f64,
        attack_db: f64,
        sustain_db: f64,
        rate: f64,
    ) -> Result<f64, Error> {
        if !(-24.0..=24.0).contains(&attack_db) || !(-24.0..=24.0).contains(&sustain_db) {
            return Err(Error::ArithmeticRange);
        }
        let fast = self
            .fast_follower
            .advance(self.fast, peak, [0.001, 0.01], rate, 1e-30)?;
        let slow = self
            .slow_follower
            .advance(self.slow, peak, [0.01, 0.1], rate, 1e-30)?;
        self.fast = fast;
        self.slow = slow;
        let contrast = (fast - slow) / fast.max(slow).max(1e-12);
        let gain_db = attack_db * contrast.max(0.0) + sustain_db * (-contrast).max(0.0);
        Ok(10_f64.powf(gain_db / 20.0))
    }
}
