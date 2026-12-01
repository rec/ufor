//! Compensated channel mixing and continuously retimed selector fades.

use crate::modulation::math::{CalculationError, add_partial, sum_partials};
use std::{fmt, num::NonZeroUsize};

/// Distinguish an invalid individual contribution from an invalid sum.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MixError {
    Product,
    Sum(CalculationError),
}

impl fmt::Display for MixError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Product => out.write_str("non-finite mixing product"),
            Self::Sum(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for MixError {}

/// Mix `(sample, weight)` pairs in authored order. Provide one scratch slot
/// per input to accommodate every possible compensated sum without allocating.
#[inline]
pub fn weighted_sum(
    pairs: impl IntoIterator<Item = (f64, f64)>,
    scratch: &mut [f64],
) -> Result<f64, MixError> {
    let mut count = 0;
    for (sample, weight) in pairs {
        let product = sample * weight;
        if !product.is_finite() {
            return Err(MixError::Product);
        }
        add_partial(scratch, &mut count, product).map_err(MixError::Sum)?;
    }
    sum_partials(&scratch[..count]).map_err(MixError::Sum)
}

/// Compute the absolute row sum used to bound a feedback matrix.
#[inline]
pub fn absolute_row_sum(
    row: impl IntoIterator<Item = f64>,
    scratch: &mut [f64],
) -> Result<f64, CalculationError> {
    let mut count = 0;
    for value in row {
        add_partial(scratch, &mut count, value.abs())?;
    }
    sum_partials(&scratch[..count])
}

/// A mixer input's linear gate. Both gain values are in [0, 1].
#[derive(Clone, Copy)]
pub struct SelectorFade {
    pub value: f64,
    pub target: f64,
    pub step: f64,
    pub remaining: usize,
}

impl SelectorFade {
    /// Begin at the authored selector gain without a startup fade.
    pub fn steady(enabled: bool) -> Self {
        let value = f64::from(enabled);
        Self {
            value,
            target: value,
            step: 0.0,
            remaining: 0,
        }
    }

    /// Change destination from the gain used for the current frame.
    #[inline]
    pub fn retarget(&mut self, enabled: bool, frames: NonZeroUsize) {
        let target = f64::from(enabled);
        if target != self.target {
            self.target = target;
            self.remaining = frames.get();
            self.step = (target - self.value) / frames.get() as f64;
        }
    }

    /// Advance the gain after mixing the current frame.
    #[inline]
    pub fn advance(&mut self) {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.value = if self.remaining == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
    }
}
