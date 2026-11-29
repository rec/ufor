//! Portable contracts for host adapters and their canonical parameter values.

pub mod parameter;

use crate::{
    assets::Asset,
    control::Scope,
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    musical::header,
    quantity,
    time::deserialize_tick,
};
use parameter::{Conversion, ParameterMapping};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct BindingScore(ScoreWire<Binding>);

impl BindingScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn title(&self) -> &str {
        &self.0.title
    }
    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }
    pub fn body(&self) -> &Binding {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for BindingScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "Definition")]
pub struct Binding(Definition);

impl Binding {
    pub fn definition(&self) -> &ScoreReference {
        &self.0.definition
    }
    pub fn adapter(&self) -> &str {
        &self.0.adapter
    }
    pub fn implementation(&self) -> &str {
        &self.0.implementation
    }
    pub fn implementation_revision(&self) -> &str {
        &self.0.implementation_revision
    }
    pub fn capabilities(&self) -> &[Capability] {
        &self.0.capabilities
    }
    pub fn parameters(&self) -> &[ParameterMapping] {
        &self.0.parameters
    }
    pub fn streams(&self) -> &[StreamContract] {
        &self.0.streams
    }
    pub fn stream_mappings(&self) -> &[StreamMapping] {
        &self.0.stream_mappings
    }
    pub fn controls(&self) -> &[InputControl] {
        &self.0.controls
    }
    pub fn opaque_state(&self) -> Option<&OpaqueState> {
        self.0.opaque_state.as_ref()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StreamContract {
    pub name: Identifier,
    pub direction: Direction,
    pub family: StreamFamily,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<NonZeroU64>,
    #[serde(
        default,
        deserialize_with = "optional_rate",
        skip_serializing_if = "Option::is_none"
    )]
    pub rate: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamFamily {
    Audio,
    Event,
    Control,
    Light,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Input,
    Output,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StreamMapping {
    pub stream: Identifier,
    pub native: Identifier,
    pub direction: Direction,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InputControl {
    pub source: Identifier,
    pub protocol: Identifier,
    pub field: Identifier,
    pub target: Identifier,
    pub source_unit: crate::modulation::Unit,
    pub target_unit: crate::modulation::Unit,
    #[serde(default)]
    pub conversion: Conversion,
    #[serde(default = "instrument_scope")]
    pub scope: Scope,
    #[serde(default)]
    pub reset: ControlReset,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlReset {
    #[default]
    Hold,
    Default,
    Zero,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpaqueState {
    pub asset: Asset,
    #[serde(default)]
    pub order: StateOrder,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StateOrder {
    #[default]
    OpaqueThenCanonical,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub name: Identifier,
    pub live: bool,
    pub offline: bool,
    pub deterministic: bool,
    pub state_restore: bool,
    #[serde(deserialize_with = "deserialize_tick")]
    pub latency_ticks: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire<T = Definition> {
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
    body: T,
}

impl ScoreWire {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<BindingScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "binding" {
            return Err(invalid("expected a recs version 4 binding score"));
        }
        self.body.check_records(limits, 1)?;
        Ok(BindingScore(ScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            tags: header(&self.name, &self.title, self.tags)?,
            name: self.name,
            title: self.title,
            body: Binding::prepare(self.body)?,
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    definition: ScoreReference,
    adapter: String,
    implementation: String,
    implementation_revision: String,
    capabilities: Vec<Capability>,
    #[serde(default)]
    parameters: Vec<ParameterMapping>,
    #[serde(default)]
    streams: Vec<StreamContract>,
    #[serde(default)]
    stream_mappings: Vec<StreamMapping>,
    #[serde(default)]
    controls: Vec<InputControl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    opaque_state: Option<OpaqueState>,
}

impl TryFrom<Definition> for Binding {
    type Error = Error;

    fn try_from(definition: Definition) -> Result<Self, Error> {
        definition.check_records(PreparationLimits::default(), 0)?;
        Self::prepare(definition)
    }
}

impl Binding {
    fn prepare(definition: Definition) -> Result<Self, Error> {
        if [
            &definition.adapter,
            &definition.implementation,
            &definition.implementation_revision,
        ]
        .into_iter()
        .any(String::is_empty)
            || definition.capabilities.is_empty()
        {
            return Err(invalid(
                "binding requires an adapter, implementation, revision and capability",
            ));
        }
        distinct(
            definition.capabilities.iter().map(|value| &value.name),
            "duplicate capability",
        )?;
        distinct(
            definition
                .parameters
                .iter()
                .map(ParameterMapping::parameter),
            "duplicate mapped parameter",
        )?;
        distinct(
            definition
                .parameters
                .iter()
                .map(ParameterMapping::native_id),
            "duplicate native parameter",
        )?;
        let mut streams = BTreeMap::new();
        for stream in &definition.streams {
            if streams.insert(&stream.name, stream.direction).is_some() {
                return Err(invalid("duplicate stream"));
            }
            match (stream.family, stream.channels, stream.rate) {
                (StreamFamily::Audio, Some(_), Some(rate)) if rate > 0 => {}
                (StreamFamily::Audio, _, _) => {
                    return Err(invalid(
                        "audio stream contracts require channels and positive rate",
                    ));
                }
                (_, None, None) => {}
                _ => {
                    return Err(invalid(
                        "only audio stream contracts declare channels and rate",
                    ));
                }
            }
        }
        distinct(
            definition.stream_mappings.iter().map(|value| &value.stream),
            "duplicate logical stream",
        )?;
        distinct(
            definition.stream_mappings.iter().map(|value| &value.native),
            "duplicate native stream",
        )?;
        for mapping in &definition.stream_mappings {
            if streams.get(&mapping.stream) != Some(&mapping.direction) {
                return Err(invalid(
                    "stream mapping references an unknown logical stream",
                ));
            }
        }
        Ok(Self(definition))
    }
}

impl Definition {
    fn check_records(&self, limits: PreparationLimits, overhead: usize) -> Result<(), Error> {
        let records = overhead
            + 2
            + self.capabilities.len()
            + self
                .parameters
                .iter()
                .map(ParameterMapping::records)
                .sum::<usize>()
            + self.streams.len()
            + self.stream_mappings.len()
            + self.controls.len()
            + 2 * usize::from(self.opaque_state.is_some());
        if records > limits.max_records() {
            return Err(Error::Limit("binding score records"));
        }
        Ok(())
    }
}

fn distinct<T: Ord>(values: impl Iterator<Item = T>, message: &str) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    for value in values {
        if !seen.insert(value) {
            return Err(invalid(message));
        }
    }
    Ok(())
}

fn optional_rate<'de, D: Deserializer<'de>>(decoder: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Hertz {
        Integer(i64),
        Text(String),
    }
    match Option::<Hertz>::deserialize(decoder)? {
        Some(Hertz::Integer(rate)) => Ok(Some(rate)),
        Some(Hertz::Text(text)) => {
            let rate = quantity::exact(&text, "hz").map_err(serde::de::Error::custom)?;
            if rate.denominator() != 1 {
                return Err(serde::de::Error::custom(
                    "audio stream rate must be an integer number of hertz",
                ));
            }
            Ok(Some(rate.numerator()))
        }
        None => Ok(None),
    }
}

fn instrument_scope() -> Scope {
    Scope::Instrument
}
fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "binding".into()
}
fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
