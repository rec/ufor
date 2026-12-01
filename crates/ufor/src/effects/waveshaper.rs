//! Transfer curves and the fixed half-band filter for 4× waveshaping.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

pub const HALF_BAND_TAPS: usize = 65;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Hard,
    #[default]
    Soft,
    Fold,
    HalfWave,
    FullWave,
}

impl Curve {
    /// Evaluate the selected transfer curve before bias compensation.
    pub fn apply(self, value: f64) -> f64 {
        match self {
            Self::Hard => value.clamp(-1.0, 1.0),
            Self::Soft => value.tanh(),
            Self::Fold => 1.0 - ((value + 1.0).rem_euclid(4.0) - 2.0).abs(),
            Self::HalfWave => value.max(0.0),
            Self::FullWave => value.abs(),
        }
    }
}

/// Prepare the normalized Blackman-windowed taps shared by the four FIRs.
pub fn halfband_coefficients() -> [f64; HALF_BAND_TAPS] {
    let order = (HALF_BAND_TAPS - 1) as f64;
    let mut taps = std::array::from_fn(|index| {
        let center = HALF_BAND_TAPS / 2;
        let ideal = if index == center {
            0.5
        } else if index % 2 == 0 {
            return 0.0;
        } else {
            let angle = PI * (index as f64 - center as f64);
            (angle / 2.0).sin() / angle
        };
        let index = index as f64;
        let window =
            0.42 - 0.5 * (2.0 * PI * index / order).cos() + 0.08 * (4.0 * PI * index / order).cos();
        ideal * window
    });
    let sum = taps.iter().sum::<f64>();
    for tap in &mut taps {
        *tap /= sum;
    }
    taps
}
