//! Shared resonant body for input effects and per-voice processing.
use super::{Domain, TargetFacts, cents, check_tail, floor, hertz, one, seconds, threshold};
use crate::error::Error;
use crate::modulation::Unit;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModalMode {
    #[serde(deserialize_with = "hertz")]
    pub frequency_hz: f64,
    pub gain: f64,
    #[serde(deserialize_with = "seconds")]
    pub decay_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Bank")]
pub struct ModalBank(Bank);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bank {
    modes: Vec<ModalMode>,
    #[serde(default, deserialize_with = "cents")]
    transpose_cents: f64,
    #[serde(default)]
    damping: f64,
    #[serde(default = "one")]
    mix: f64,
    #[serde(default = "threshold")]
    tail_threshold: f64,
    #[serde(default = "floor")]
    state_floor: f64,
}

impl ModalBank {
    pub fn modes(&self) -> &[ModalMode] {
        &self.0.modes
    }
    pub fn transpose_cents(&self) -> f64 {
        self.0.transpose_cents
    }
    pub fn damping(&self) -> f64 {
        self.0.damping
    }
    pub fn mix(&self) -> f64 {
        self.0.mix
    }
    pub fn tail_threshold(&self) -> f64 {
        self.0.tail_threshold
    }
    pub fn state_floor(&self) -> f64 {
        self.0.state_floor
    }

    pub fn resolve_target(&self, field: &str) -> Option<TargetFacts> {
        let (unit, default_value, domain) = match field {
            "transpose_cents" => (
                Unit::Cents,
                self.transpose_cents(),
                Domain::Closed(-12700.0, 12700.0),
            ),
            "damping" => (Unit::Ratio, self.damping(), Domain::Closed(0.0, 1.0)),
            "mix" => (Unit::Ratio, self.mix(), Domain::Closed(0.0, 1.0)),
            _ => return None,
        };
        Some(TargetFacts {
            unit,
            default_value,
            domain,
        })
    }

    pub(crate) fn check(&self, field: &str, value: f64) -> Result<(), Error> {
        self.resolve_target(field)
            .ok_or_else(|| Error::Invalid("unknown modal parameter".into()))?
            .domain
            .check(value)
    }
}

impl TryFrom<Bank> for ModalBank {
    type Error = Error;
    fn try_from(value: Bank) -> Result<Self, Error> {
        if !(1..=64).contains(&value.modes.len()) {
            return Err(Error::Invalid("modal bank requires 1 to 64 modes".into()));
        }
        for mode in &value.modes {
            Domain::Positive.check(mode.frequency_hz)?;
            Domain::Finite.check(mode.gain)?;
            Domain::Positive.check(mode.decay_seconds)?;
        }
        check_tail(value.tail_threshold, value.state_floor)?;
        let bank = Self(value);
        bank.check("transpose_cents", bank.transpose_cents())?;
        bank.check("damping", bank.damping())?;
        bank.check("mix", bank.mix())?;
        Ok(bank)
    }
}
