//! Named controller domains and exact-time smoothing.
use crate::control::Polarity;
use crate::error::Error;
use crate::number::Rational;
use crate::quantity::{ExactInput, finite, serialize_exact};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::num::NonZeroU64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Definition", into = "Definition")]
pub struct ControlDeclaration {
    polarity: Polarity,
    default: f64,
}
impl ControlDeclaration {
    pub fn new(polarity: Polarity, default: f64) -> Result<Self, Error> {
        let value = Self { polarity, default };
        value.validate_value(default)?;
        Ok(value)
    }
    pub fn polarity(&self) -> Polarity {
        self.polarity
    }
    pub fn default_value(&self) -> f64 {
        self.default
    }
    pub fn validate_value(&self, value: f64) -> Result<(), Error> {
        finite(value)?;
        let minimum = if self.polarity == Polarity::Bipolar {
            -1.0
        } else {
            0.0
        };
        if !(minimum..=1.0).contains(&value) {
            return Err(Error::Invalid(
                "control value outside polarity domain".into(),
            ));
        }
        Ok(())
    }
}
impl Default for ControlDeclaration {
    fn default() -> Self {
        Self {
            polarity: Polarity::Unipolar,
            default: 0.0,
        }
    }
}

/// One source-domain ramp on the rational seconds clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Ramp")]
pub struct ControlState {
    #[serde(serialize_with = "serialize_exact")]
    at: Rational,
    ordinal: i64,
    value: f64,
    target: f64,
    #[serde(serialize_with = "serialize_exact")]
    smoothing: Rational,
}

impl ControlState {
    pub fn initial(
        declaration: &ControlDeclaration,
        at: Rational,
        smoothing: Rational,
        value: Option<f64>,
    ) -> Result<Self, Error> {
        let value = value.unwrap_or(declaration.default_value());
        declaration.validate_value(value)?;
        Self::new(at, -1, value, value, smoothing)
    }

    /// Restore the anchor, event ordinal, and ramp endpoints.
    pub fn new(
        at: Rational,
        ordinal: i64,
        value: f64,
        target: f64,
        smoothing: Rational,
    ) -> Result<Self, Error> {
        if ordinal < -1 || smoothing < 0.into() {
            return Err(Error::Invalid(
                "control ordinal must be at least -1 and smoothing must be nonnegative".into(),
            ));
        }
        if !(-1.0..=1.0).contains(&value) || !(-1.0..=1.0).contains(&target) {
            return Err(Error::Invalid(
                "control state values must be in [-1, 1]".into(),
            ));
        }
        Ok(Self {
            at,
            ordinal,
            value,
            target,
            smoothing,
        })
    }

    pub fn value_at(&self, at: Rational) -> Result<f64, Error> {
        let elapsed = self.elapsed(at)?;
        if elapsed >= self.smoothing {
            return Ok(self.target);
        }
        Ok(self.interpolate(elapsed.checked_div(self.smoothing)?.to_f64()))
    }

    /// Capture the current value and start the new ramp in event order.
    pub fn apply(
        &self,
        declaration: &ControlDeclaration,
        at: Rational,
        ordinal: i64,
        target: f64,
    ) -> Result<Self, Error> {
        if ordinal < 0 || (at, ordinal) <= (self.at, self.ordinal) {
            return Err(Error::Invalid(
                "control events must increase in (at, ordinal) order".into(),
            ));
        }
        declaration.validate_value(target)?;
        Self::new(at, ordinal, self.value_at(at)?, target, self.smoothing)
    }

    /// Sample a contiguous block, resolving the ramp endpoint in exact time.
    pub fn fill_frames(&self, start: i64, rate: i64, output: &mut [f64]) -> Result<(), Error> {
        if output.is_empty() {
            return Ok(());
        }
        if rate <= 0 {
            return Err(Error::Invalid("sample rate must be positive".into()));
        }
        let elapsed = self.elapsed(Rational::new(start, rate)?)?;
        let (active, elapsed_frames, smoothing_frames) =
            if self.value == self.target || elapsed >= self.smoothing {
                (0, 0.0, 1.0)
            } else {
                let remaining = self
                    .smoothing
                    .checked_sub(elapsed)?
                    .checked_mul(rate.into())?;
                let active = usize::try_from(remaining.ceil()).unwrap_or(usize::MAX);
                (
                    active.min(output.len()),
                    elapsed.checked_mul(rate.into())?.to_f64(),
                    self.smoothing.checked_mul(rate.into())?.to_f64(),
                )
            };
        let (rising, settled) = output.split_at_mut(active);
        for (offset, value) in rising.iter_mut().enumerate() {
            *value = self.interpolate((elapsed_frames + offset as f64) / smoothing_frames);
        }
        settled.fill(self.target);
        Ok(())
    }

    fn elapsed(&self, at: Rational) -> Result<Rational, Error> {
        if at < self.at {
            return Err(Error::Invalid(
                "query precedes current state; replay events to seek".into(),
            ));
        }
        at.checked_sub(self.at)
    }

    fn interpolate(&self, progress: f64) -> f64 {
        self.value + (self.target - self.value) * progress
    }
}

/// A nonnegative, exact duration in frames for callback evaluation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameSmoothing {
    numerator: u64,
    denominator: NonZeroU64,
}

impl FrameSmoothing {
    pub fn new(numerator: u64, denominator: u64) -> Result<Self, Error> {
        let denominator = NonZeroU64::new(denominator).ok_or(Error::DivisionByZero)?;
        Ok(Self {
            numerator,
            denominator,
        })
    }
}

/// Allocation-free linear ramp state on an advancing frame clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameRamp {
    start: f64,
    target: f64,
    elapsed: u64,
}

impl FrameRamp {
    #[inline]
    pub fn new(value: f64) -> Self {
        Self {
            start: value,
            target: value,
            elapsed: 0,
        }
    }

    #[inline]
    pub fn advance(&mut self) {
        self.elapsed = self.elapsed.saturating_add(1);
    }

    #[inline]
    pub fn value(&self, smoothing: FrameSmoothing) -> f64 {
        let denominator = smoothing.denominator.get();
        if u128::from(self.elapsed) * u128::from(denominator) >= u128::from(smoothing.numerator) {
            self.target
        } else {
            self.start
                + (self.target - self.start) * self.elapsed as f64 * denominator as f64
                    / smoothing.numerator as f64
        }
    }

    /// Start a new ramp at the value observed at the current frame.
    #[inline]
    pub fn retarget(&mut self, target: f64, smoothing: FrameSmoothing) {
        self.start = self.value(smoothing);
        self.target = target;
        self.elapsed = 0;
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ramp {
    #[serde(deserialize_with = "deserialize_time")]
    at: Rational,
    #[serde(default = "initial_ordinal")]
    ordinal: i64,
    value: f64,
    target: f64,
    smoothing: ExactInput,
}

impl TryFrom<Ramp> for ControlState {
    type Error = Error;
    fn try_from(ramp: Ramp) -> Result<Self, Error> {
        Self::new(
            ramp.at,
            ramp.ordinal,
            ramp.value,
            ramp.target,
            ramp.smoothing.resolve("seconds")?,
        )
    }
}

fn initial_ordinal() -> i64 {
    -1
}

fn deserialize_time<'de, D: Deserializer<'de>>(decoder: D) -> Result<Rational, D::Error> {
    ExactInput::deserialize(decoder)?
        .resolve("ratio")
        .map_err(de::Error::custom)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Definition {
    polarity: Polarity,
    default: f64,
}
impl TryFrom<Definition> for ControlDeclaration {
    type Error = Error;
    fn try_from(v: Definition) -> Result<Self, Error> {
        Self::new(v.polarity, v.default)
    }
}
impl From<ControlDeclaration> for Definition {
    fn from(v: ControlDeclaration) -> Self {
        Self {
            polarity: v.polarity,
            default: v.default,
        }
    }
}
