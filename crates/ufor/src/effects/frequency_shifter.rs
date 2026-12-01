//! Fixed Hilbert FIR and continuous signed frequency translation.

use crate::error::Error;
use std::f64::consts::{PI, TAU};

pub const LATENCY: usize = 512;
pub const TAIL_FRAMES: usize = 2 * LATENCY;
pub const HISTORY_FRAMES: usize = TAIL_FRAMES + 1;

/// Nonzero taps in the first half of the antisymmetric Hilbert FIR.
#[derive(Clone)]
pub struct HilbertFir([f64; LATENCY / 2]);

impl Default for HilbertFir {
    fn default() -> Self {
        Self(std::array::from_fn(|index| {
            let tap = (2 * index + 1) as f64;
            let angle = TAU * tap / TAIL_FRAMES as f64;
            2.0 / (PI * (tap - LATENCY as f64))
                * (0.42 - 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos())
        }))
    }
}

impl HilbertFir {
    /// Evaluate the quadrature branch from host audio indexed by frame lag.
    #[inline]
    pub fn quadrature(&self, mut at_lag: impl FnMut(usize) -> f64) -> f64 {
        let mut quadrature = 0.0;
        for (index, coefficient) in self.0.iter().enumerate() {
            let tap = 2 * index + 1;
            quadrature += coefficient * (at_lag(tap) - at_lag(TAIL_FRAMES - tap));
        }
        quadrature
    }
}

/// Oscillator weights for the current frame and the phase for the next one.
#[derive(Clone, Copy)]
pub struct ShiftFrame {
    sin: f64,
    cos: f64,
    pub next_phase: f64,
}

impl ShiftFrame {
    /// Compute weights from the current phase before applying the signed shift.
    #[inline]
    pub fn new(phase: f64, shift_hz: f64, rate: f64) -> Result<Self, Error> {
        if !(0.0..1.0).contains(&phase)
            || !(-2000.0..=2000.0).contains(&shift_hz)
            || !rate.is_finite()
            || rate <= 0.0
        {
            return Err(Error::ArithmeticRange);
        }
        let next = phase + shift_hz / rate;
        if !next.is_finite() {
            return Err(Error::ArithmeticRange);
        }
        let (sin, cos) = (TAU * phase).sin_cos();
        let wrapped = next.rem_euclid(1.0);
        // A tiny negative remainder can round to the positive divisor.
        let next_phase = if wrapped == 1.0 { 0.0 } else { wrapped };
        Ok(Self {
            sin,
            cos,
            next_phase,
        })
    }

    /// Rotate the delayed real and Hilbert quadrature branches.
    #[inline]
    pub fn translate(self, real: f64, quadrature: f64) -> f64 {
        real * self.cos - quadrature * self.sin
    }
}
