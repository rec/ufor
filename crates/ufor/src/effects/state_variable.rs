//! Trapezoidal state-variable filter coefficients and integrator update.

use crate::error::Error;
use std::f64::consts::PI;

/// Sample-rate-dependent coefficients that can be shared across channels.
#[derive(Clone, Copy, Debug)]
pub struct Coefficients {
    q: f64,
    g: f64,
    d: f64,
    weights: [f64; 3],
}

/// Responses and the two new integrator values for one input sample.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub low: f64,
    pub band: f64,
    pub state: [f64; 2],
}

impl Coefficients {
    /// Resolve a cutoff strictly below Nyquist and a positive Q.
    pub fn new(cutoff_hz: f64, q: f64, sample_rate: f64) -> Result<Self, Error> {
        if !cutoff_hz.is_finite()
            || cutoff_hz <= 0.0
            || !sample_rate.is_finite()
            || cutoff_hz >= sample_rate / 2.0
            || !q.is_finite()
            || q <= 0.0
        {
            return Err(Error::ArithmeticRange);
        }
        let g = (PI * cutoff_hz / sample_rate).tan();
        let (a1, d) = if q < 1.0 {
            let d = q * (1.0 + g * g) + g;
            (q / d, d)
        } else {
            (1.0 / (1.0 + g * (g + 1.0 / q)), 1.0)
        };
        let a2 = g * a1;
        let weights = [a1, a2, g * a2];
        if g < 0.0 || !d.is_finite() || weights.iter().any(|value| !value.is_finite()) {
            return Err(Error::ArithmeticRange);
        }
        Ok(Self { q, g, d, weights })
    }

    /// Return the weights `[a1, a2, a3]` used by the integrators.
    pub fn weights(self) -> [f64; 3] {
        self.weights
    }

    /// Advance the integrators. Check the selected response and returned state
    /// for finite values before using them with arbitrary signal levels.
    #[inline]
    pub fn step(self, input: f64, [s1, s2]: [f64; 2]) -> Step {
        let [a1, a2, a3] = self.weights;
        let v3 = input - s2;
        let v1 = a1 * s1 + a2 * v3;
        let low = s2 + a2 * s1 + a3 * v3;
        let band = if self.q < 1.0 {
            s1 / self.d + (self.g / self.d) * v3
        } else {
            v1 / self.q
        };
        Step {
            low,
            band,
            state: [2.0 * v1 - s1, 2.0 * low - s2],
        }
    }
}
