//! Shared declarations for values exported through a score interface.

use crate::{error::Error, identifier::Identifier, modulation::Target, quantity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
