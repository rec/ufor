//! Authored presets and parameter overrides for resolved scores.

use crate::{
    codec::{self, Format},
    envelfo::{EnvelfoScore, PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    interface::{ParameterExport, ParameterValue},
    modulation::Unit,
    musical::header,
    quantity,
    score::Score,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PresetScore(ScoreWire);

impl PresetScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }

    pub fn score(&self) -> &ScoreReference {
        &self.0.score
    }

    pub fn parameters(&self) -> &BTreeMap<Identifier, ParameterValue> {
        &self.0.parameters
    }

    /// Apply the preset to the score already resolved by the caller.
    pub fn apply(&self, target: &Score, limits: PreparationLimits) -> Result<Score, Error> {
        self.apply_with_resolver(target, "", limits, |_, _| {
            Err(invalid(
                "composition preset requires a resolver for its score references",
            ))
        })
    }

    /// Apply a preset with access to the target's authored child references.
    /// `identity` is the target document's identity for relative paths. The
    /// resolver supplies canonical identities and validates reference pins.
    pub fn apply_with_resolver<'a>(
        &self,
        target: &'a Score,
        identity: &'a str,
        limits: PreparationLimits,
        resolve: impl FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
    ) -> Result<Score, Error> {
        if matches!(target, Score::Preset(_)) {
            return Err(invalid("preset requires its resolved target score"));
        }
        self.0.check_records(limits)?;
        let document = serde_json::to_string(target).map_err(serde_error)?;
        let mut fields: BTreeMap<&str, &RawValue> =
            serde_json::from_str(&document).map_err(serde_error)?;
        let name = raw(self.name())?;
        let title = raw(self.title())?;
        let tags = raw(self.tags())?;
        fields.insert("name", &name);
        fields.insert("title", &title);
        fields.insert("tags", &tags);
        let parameters = if self.parameters().is_empty() {
            None
        } else {
            let applied = match target {
                Score::Envelfo(score) => self.envelfo_defaults(score, fields["parameters"])?,
                Score::Instrument(score) => raw(&self.interface_defaults(
                    score.parameters(),
                    |export, value| {
                        let contract = score.parameter_contract(export)?;
                        let value = value.resolve(contract.unit)?;
                        require_in_range(export.name(), contract.minimum, contract.maximum, value)?;
                        Ok(value)
                    },
                )?)?,
                Score::Arrangement(score) => {
                    let resolved = score.resolve_streams(identity, limits, resolve)?;
                    let configured = resolved.configure_parameters(self.parameters())?;
                    raw(&self.interface_defaults(score.parameters(), |export, _| {
                        Ok(configured["root"][export.name()])
                    })?)?
                }
                Score::Animation(score) => {
                    let resolved = score.resolve_streams(identity, limits, resolve)?;
                    let configured = resolved.configure_parameters(self.parameters())?;
                    raw(&self.interface_defaults(score.parameters(), |export, _| {
                        Ok(configured["root"][export.name()])
                    })?)?
                }
                _ => return Err(invalid("selected score has no supported public parameters")),
            };
            Some(applied)
        };
        if let Some(parameters) = &parameters {
            fields.insert("parameters", parameters);
        }
        let text = serde_json::to_string(&fields).map_err(serde_error)?;
        codec::parse_score(&text, Format::Json, limits)
    }

    fn envelfo_defaults(
        &self,
        target: &EnvelfoScore,
        fields: &RawValue,
    ) -> Result<Box<RawValue>, Error> {
        let mut exports: serde_json::Value =
            serde_json::from_str(fields.get()).map_err(serde_error)?;
        for (name, value) in self.parameters() {
            let parameter = target
                .parameters()
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, parameter)| parameter)
                .ok_or_else(|| {
                    invalid(format!(
                        "unknown public envelfo parameter {}",
                        name.as_str()
                    ))
                })?;
            let default = match value {
                ParameterValue::Text(text) if parameter.unit() == Unit::Hz => quantity::rate(text)?,
                _ => value.resolve(parameter.unit())?,
            };
            require_in_range(name, parameter.minimum(), parameter.maximum(), default)?;
            exports[name.as_str()]["default"] = serde_json::Value::from(default);
        }
        raw(&exports)
    }

    fn interface_defaults(
        &self,
        parameters: &[ParameterExport],
        mut default: impl FnMut(&ParameterExport, &ParameterValue) -> Result<f64, Error>,
    ) -> Result<Vec<ParameterExport>, Error> {
        let mut exports = parameters.to_vec();
        for (name, value) in self.parameters() {
            let export = exports
                .iter_mut()
                .find(|export| export.name() == name)
                .ok_or_else(|| invalid(format!("unknown public parameter {}", name.as_str())))?;
            export.set_default(default(export, value)?);
        }
        Ok(exports)
    }
}

impl<'de> Deserialize<'de> for PresetScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire {
    #[serde(default = "format")]
    format: String,
    #[serde(default = "version")]
    version: i64,
    #[serde(default = "kind")]
    kind: String,
    name: String,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    score: ScoreReference,
    #[serde(default)]
    parameters: BTreeMap<Identifier, ParameterValue>,
}

impl ScoreWire {
    pub(crate) fn prepare(mut self, limits: PreparationLimits) -> Result<PresetScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "preset" {
            return Err(invalid("expected a recs version 4 preset score"));
        }
        self.check_records(limits)?;
        self.tags = header(&self.name, &self.title, std::mem::take(&mut self.tags))?;
        for value in self.parameters.values() {
            if let ParameterValue::Number(value) = value {
                quantity::finite(*value)?;
            }
        }
        Ok(PresetScore(self))
    }

    fn check_records(&self, limits: PreparationLimits) -> Result<(), Error> {
        if self.parameters.len() + 2 > limits.max_records() {
            return Err(Error::Limit("preset records"));
        }
        Ok(())
    }
}

fn require_in_range(
    name: &Identifier,
    minimum: f64,
    maximum: f64,
    value: f64,
) -> Result<(), Error> {
    if !(minimum..=maximum).contains(&value) {
        return Err(invalid(format!(
            "preset parameter {} is outside its range",
            name.as_str()
        )));
    }
    Ok(())
}

fn raw<T: Serialize + ?Sized>(value: &T) -> Result<Box<RawValue>, Error> {
    to_raw_value(value).map_err(serde_error)
}

fn serde_error(error: serde_json::Error) -> Error {
    invalid(error.to_string())
}

fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "preset".into()
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
