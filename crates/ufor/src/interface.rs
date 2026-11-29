//! Shared declarations for values exported through a score interface.

use crate::{
    codec::{self, Format},
    control::Scope,
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    modulation::{Parameter, Target, Unit},
    quantity,
    score::Score,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum PartScore {
    Reference(ScoreReference),
    Inline(Box<Score>),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Part<T = PartScore> {
    pub name: Identifier,
    pub score: T,
    #[serde(default)]
    pub parameters: BTreeMap<Identifier, ParameterValue>,
}

impl<T> Part<T> {
    pub(crate) fn prepare(
        self,
        decode: &impl Fn(T) -> Result<PartScore, Error>,
    ) -> Result<Part, Error> {
        for value in self.parameters.values() {
            if let ParameterValue::Number(value) = value {
                quantity::finite(*value)?;
            }
        }
        Ok(Part {
            name: self.name,
            score: decode(self.score)?,
            parameters: self.parameters,
        })
    }
}

pub(crate) fn decode_part(text: &str, limits: PreparationLimits) -> Result<PartScore, Error> {
    #[derive(Deserialize)]
    struct Kind {
        kind: Option<String>,
    }
    let serde_error = |error: serde_json::Error| Error::Invalid(error.to_string());
    let shape: Kind = serde_json::from_str(text).map_err(serde_error)?;
    if shape.kind.is_some() {
        codec::parse_score(text, Format::Json, limits)
            .map(Box::new)
            .map(PartScore::Inline)
    } else {
        serde_json::from_str(text)
            .map(PartScore::Reference)
            .map_err(serde_error)
    }
}

pub(crate) fn parts_to_toml<T: Serialize>(score: &T, parts: &[Part]) -> Result<toml::Value, Error> {
    let serde_error = |error: serde_json::Error| Error::Invalid(error.to_string());
    let mut document = serde_json::to_value(score).map_err(serde_error)?;
    let serialized = document["body"]["parts"]
        .as_array_mut()
        .expect("serialized score parts");
    for (wire, part) in serialized.iter_mut().zip(parts) {
        if let PartScore::Inline(score) = &part.score {
            let text = codec::score_text(score, Format::Toml)?;
            let score: toml::Value =
                toml::from_str(&text).map_err(|error| Error::Invalid(error.to_string()))?;
            wire["score"] = serde_json::to_value(score).map_err(serde_error)?;
        }
    }
    codec::toml_value(document, false)
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSelection {
    pub part: Identifier,
    pub output: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InputSelection {
    pub part: Identifier,
    pub input: Identifier,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ParameterValue {
    Number(f64),
    Text(String),
}

impl ParameterValue {
    pub(crate) fn resolve(&self, unit: Unit) -> Result<f64, Error> {
        match self {
            Self::Number(value) => quantity::finite(*value),
            Self::Text(text) => quantity::scalar(text, unit.as_str()),
        }
    }
}

/// The effective numeric contract of an exported parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParameterContract {
    pub unit: Unit,
    pub scope: Scope,
    pub minimum: f64,
    pub maximum: f64,
    pub default: f64,
}

impl ParameterContract {
    pub(crate) fn narrow(self, export: &ParameterExport) -> Result<Self, Error> {
        let resolve = |value: &ParameterValue| value.resolve(self.unit);
        let minimum = export
            .minimum()
            .map(resolve)
            .transpose()?
            .unwrap_or(self.minimum);
        let maximum = export
            .maximum()
            .map(resolve)
            .transpose()?
            .unwrap_or(self.maximum);
        if minimum < self.minimum || maximum > self.maximum {
            return Err(Error::Invalid(
                "public parameter cannot widen the internal range".into(),
            ));
        }
        let default = export
            .default_value()
            .map(resolve)
            .transpose()?
            .unwrap_or(self.default);
        if !(minimum..=maximum).contains(&default) {
            return Err(Error::Invalid(
                "parameter default is outside its effective range".into(),
            ));
        }
        Ok(Self {
            minimum,
            maximum,
            default,
            ..self
        })
    }
}

impl From<&Parameter> for ParameterContract {
    fn from(parameter: &Parameter) -> Self {
        Self {
            unit: parameter.unit(),
            scope: parameter.scope(),
            minimum: parameter.minimum(),
            maximum: parameter.maximum(),
            default: parameter.default_value(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "ParameterWire")]
pub struct ParameterExport {
    name: Identifier,
    binding: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum: Option<ParameterValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    maximum: Option<ParameterValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<ParameterValue>,
}

impl ParameterExport {
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn binding(&self) -> &Target {
        &self.binding
    }

    pub fn minimum(&self) -> Option<&ParameterValue> {
        self.minimum.as_ref()
    }

    pub fn maximum(&self) -> Option<&ParameterValue> {
        self.maximum.as_ref()
    }

    pub fn default_value(&self) -> Option<&ParameterValue> {
        self.default.as_ref()
    }

    pub(crate) fn set_default(&mut self, value: f64) {
        self.default = Some(ParameterValue::Number(value));
    }
}

pub(crate) fn validate_parameter_exports(exports: &[ParameterExport]) -> Result<(), Error> {
    let mut names = BTreeSet::new();
    let mut bindings = BTreeSet::new();
    for export in exports {
        if !names.insert(export.name()) {
            return Err(Error::Invalid("duplicate public parameter name".into()));
        }
        if !bindings.insert(export.binding()) {
            return Err(Error::Invalid("duplicate public parameter binding".into()));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParameterWire {
    name: Identifier,
    binding: Target,
    minimum: Option<ParameterValue>,
    maximum: Option<ParameterValue>,
    default: Option<ParameterValue>,
}

impl TryFrom<ParameterWire> for ParameterExport {
    type Error = Error;

    fn try_from(wire: ParameterWire) -> Result<Self, Error> {
        for value in [&wire.minimum, &wire.maximum, &wire.default]
            .into_iter()
            .flatten()
        {
            if let ParameterValue::Number(number) = value {
                quantity::finite(*number)?;
            }
        }
        if let (Some(ParameterValue::Number(min)), Some(ParameterValue::Number(max))) =
            (&wire.minimum, &wire.maximum)
        {
            if min > max {
                return Err(Error::Invalid("parameter minimum exceeds maximum".into()));
            }
        }
        Ok(Self {
            name: wire.name,
            binding: wire.binding,
            minimum: wire.minimum,
            maximum: wire.maximum,
            default: wire.default,
        })
    }
}
