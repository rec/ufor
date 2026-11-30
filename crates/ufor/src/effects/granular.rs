//! Scalar granular playback rules shared by effect hosts.

use std::f64::consts::PI;

/// Advance the scheduler before rendering a frame. The caller supplies positive
/// finite density and sample rate, with density at most the sample rate.
#[inline]
pub fn advance(phase: f64, density_hz: f64, sample_rate: f64) -> (bool, f64) {
    let phase = phase + density_hz / sample_rate;
    if phase >= 1.0 {
        (true, phase - 1.0)
    } else {
        (false, phase)
    }
}

/// Equal-power overlap gain for positive finite density and duration.
#[inline]
pub fn overlap_gain(density_hz: f64, duration_seconds: f64) -> f64 {
    1.0 / (density_hz * duration_seconds).max(1.0).sqrt()
}

/// Periodic Hann window. A grain has at least two frames and `index < frames`.
#[inline]
pub fn window(index: usize, frames: usize) -> f64 {
    0.5 - 0.5 * (2.0 * PI * index as f64 / frames as f64).cos()
}

/// Deterministically map a launch counter to a value in `[-1, 1)`.
#[inline]
pub fn jitter(counter: u64) -> f64 {
    let mut value = counter.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    2.0 * ((value >> 11) as f64 / 2_f64.powi(53)) - 1.0
}
