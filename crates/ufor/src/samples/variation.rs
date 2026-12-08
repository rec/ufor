//! Stateless sample draws tied to a performance event and, for variation, a take.

use super::random::{hash_field, uniform_integer};
use crate::{error::Error, identifier::Identifier, quantity, time::deserialize_frame};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::num::NonZeroU64;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawEvent {
    pub seed: u64,
    pub part: Identifier,
    pub trigger_id: Option<Identifier>,
    pub tick: i64,
    pub ordinal: u64,
}

impl DrawEvent {
    /// One shared draw for all random-range conditions at this event.
    pub fn random_range_value(&self) -> f64 {
        let bytes = self.digest("sample-random-range-v1").finalize();
        let prefix = u64::from_be_bytes(bytes[..8].try_into().expect("eight digest bytes"));
        (prefix >> 8) as f64 / (1_u64 << 56) as f64
    }

    fn digest(&self, domain: &str) -> Sha256 {
        let mut digest = Sha256::new();
        for field in [
            domain,
            &self.seed.to_string(),
            self.part.as_str(),
            self.trigger_id.as_ref().map_or("", Identifier::as_str),
            &self.tick.to_string(),
            &self.ordinal.to_string(),
        ] {
            hash_field(&mut digest, field);
        }
        digest
    }
}

/// Canonical variation bounds in seconds, sample frames, cents and decibels.
#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "VariationDefinition")]
pub struct Variation {
    pub delay_seconds: f64,
    pub offset_frames: i64,
    pub pitch_cents: f64,
    pub gain_db: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResolvedVariation {
    #[serde(deserialize_with = "nonnegative_seconds")]
    pub delay_seconds: f64,
    #[serde(deserialize_with = "deserialize_frame")]
    pub offset_frames: i64,
    #[serde(deserialize_with = "cents")]
    pub pitch_cents: f64,
    #[serde(deserialize_with = "decibels")]
    pub gain_db: f64,
}

impl Variation {
    /// Resolve independent draws for the supplied take or slot identity.
    pub fn resolve(
        &self,
        event: &DrawEvent,
        identity: &Identifier,
    ) -> Result<ResolvedVariation, Error> {
        self.validate()?;
        let mut digest = event.digest("sample-variation-v1");
        hash_field(&mut digest, identity.as_str());
        let mut offset = digest.clone();
        hash_field(&mut offset, "offset_frames");
        let bound = NonZeroU64::new(self.offset_frames as u64 + 1).expect("positive offset bound");
        Ok(ResolvedVariation {
            delay_seconds: self.delay_seconds * unit_interval(&digest, "delay_seconds"),
            offset_frames: uniform_integer(offset, bound)? as i64,
            pitch_cents: self.pitch_cents * (2.0 * unit_interval(&digest, "pitch_cents") - 1.0),
            gain_db: self.gain_db * (2.0 * unit_interval(&digest, "gain_db") - 1.0),
        })
    }

    fn validate(&self) -> Result<(), Error> {
        if self.offset_frames < 0
            || [self.delay_seconds, self.pitch_cents, self.gain_db]
                .iter()
                .any(|value| !value.is_finite() || *value < 0.0)
        {
            return Err(Error::Invalid(
                "sample variation bounds must be finite and nonnegative".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct VariationDefinition {
    #[serde(deserialize_with = "seconds")]
    delay_seconds: f64,
    #[serde(deserialize_with = "deserialize_frame")]
    offset_frames: i64,
    #[serde(deserialize_with = "cents")]
    pitch_cents: f64,
    #[serde(deserialize_with = "decibels")]
    gain_db: f64,
}

impl TryFrom<VariationDefinition> for Variation {
    type Error = Error;

    fn try_from(value: VariationDefinition) -> Result<Self, Error> {
        let variation = Self {
            delay_seconds: value.delay_seconds,
            offset_frames: value.offset_frames,
            pitch_cents: value.pitch_cents,
            gain_db: value.gain_db,
        };
        variation.validate()?;
        Ok(variation)
    }
}

fn seconds<'de, D: Deserializer<'de>>(decoder: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(decoder, "seconds")
}

fn nonnegative_seconds<'de, D: Deserializer<'de>>(decoder: D) -> Result<f64, D::Error> {
    let value = seconds(decoder)?;
    if value < 0.0 {
        return Err(serde::de::Error::custom(
            "sample variation delay must be nonnegative",
        ));
    }
    Ok(value)
}

fn cents<'de, D: Deserializer<'de>>(decoder: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(decoder, "cents")
}

fn decibels<'de, D: Deserializer<'de>>(decoder: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(decoder, "db")
}

fn unit_interval(digest: &Sha256, parameter: &str) -> f64 {
    let mut draw = digest.clone();
    hash_field(&mut draw, parameter);
    let bytes = draw.finalize();
    let prefix = u64::from_be_bytes(bytes[..8].try_into().expect("eight digest bytes"));
    (prefix >> 11) as f64 / (1_u64 << 53) as f64
}
