//! Normalized analysis observations supplied by the host at a light-frame boundary.

use crate::error::Error;
use serde::{Deserialize, Deserializer, Serialize, de};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioFeatures {
    #[serde(deserialize_with = "read_normalized")]
    pub level: f64,
    #[serde(deserialize_with = "read_normalized")]
    pub bass: f64,
    #[serde(deserialize_with = "read_normalized")]
    pub mid: f64,
    #[serde(deserialize_with = "read_normalized")]
    pub treble: f64,
    #[serde(deserialize_with = "read_normalized")]
    pub onset: f64,
    #[serde(deserialize_with = "read_normalized")]
    pub beat: f64,
    #[serde(deserialize_with = "read_spectrum")]
    pub spectrum: Vec<f64>,
}

impl AudioFeatures {
    /// Check observations assembled directly by an analyzer.
    pub fn validate(&self) -> Result<(), Error> {
        for value in [
            self.level,
            self.bass,
            self.mid,
            self.treble,
            self.onset,
            self.beat,
        ] {
            validate_normalized(value)?;
        }
        validate_spectrum(&self.spectrum)
    }
}

fn validate_normalized(value: f64) -> Result<(), Error> {
    if !(0.0..=1.0).contains(&value) {
        return Err(Error::Invalid(
            "audio feature must be finite and in [0, 1]".into(),
        ));
    }
    Ok(())
}

fn validate_spectrum(spectrum: &[f64]) -> Result<(), Error> {
    if spectrum.is_empty() {
        return Err(Error::Invalid(
            "audio spectrum requires at least one bin".into(),
        ));
    }
    spectrum.iter().copied().try_for_each(validate_normalized)
}

fn read_normalized<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(deserializer)?;
    validate_normalized(value).map_err(de::Error::custom)?;
    Ok(value)
}

fn read_spectrum<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<f64>, D::Error> {
    let spectrum = Vec::deserialize(deserializer)?;
    validate_spectrum(&spectrum).map_err(de::Error::custom)?;
    Ok(spectrum)
}
