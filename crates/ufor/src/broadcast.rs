//! Planned programme sections and immutable as-aired decisions.

use crate::{
    envelfo::PreparationLimits,
    error::Error,
    graph::dependency_order,
    identifier::Identifier,
    musical::header,
    time::{Timebase, deserialize_optional_tick, deserialize_tick},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct BroadcastScore(ScoreWire<Broadcast>);

impl BroadcastScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }

    pub fn timebase(&self) -> &Timebase {
        &self.0.timebase
    }

    pub fn body(&self) -> &Broadcast {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for BroadcastScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Broadcast {
    wire: BroadcastWire,
    #[serde(skip)]
    provisional: Vec<Identifier>,
}

impl Broadcast {
    pub fn sources(&self) -> &[ProgrammeSource] {
        &self.wire.sources
    }

    pub fn sections(&self) -> &[Section] {
        &self.wire.sections
    }

    pub fn aired(&self) -> Option<&AiredRun> {
        self.wire.aired.as_ref()
    }

    /// Sections whose complete timing depends on live decisions, in authored order.
    pub fn provisional_sections(&self) -> &[Identifier] {
        &self.provisional
    }
}

impl<'de> Deserialize<'de> for Broadcast {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        BroadcastWire::deserialize(decoder)?
            .prepare(PreparationLimits::default(), 0)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProgrammeSource {
    pub name: Identifier,
    pub kind: SourceKind,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub relay_buffer: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Recorded,
    Live,
    Relay,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StartRule {
    pub kind: StartKind,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub tick: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<Identifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue: Option<Identifier>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub earliest: Option<i64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub deadline: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartKind {
    At,
    After,
    Cue,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EndRule {
    pub kind: EndKind,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub tick: Option<i64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue: Option<Identifier>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub maximum: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndKind {
    Duration,
    At,
    CueOrSourceEnd,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    #[serde(default)]
    pub kind: TransitionKind,
    #[serde(default, deserialize_with = "deserialize_tick")]
    pub duration: i64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    #[default]
    Cut,
    Crossfade,
    Mix,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Unavailable {
    pub kind: UnavailableKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Identifier>,
}

impl Default for Unavailable {
    fn default() -> Self {
        Self {
            kind: UnavailableKind::Stop,
            source: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableKind {
    Replacement,
    Skip,
    Stop,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub name: Identifier,
    pub source: Identifier,
    pub start: StartRule,
    pub end: EndRule,
    #[serde(default)]
    pub transition: Transition,
    #[serde(default)]
    pub unavailable: Unavailable,
    #[serde(default)]
    pub late_join: LateJoin,
    #[serde(default)]
    pub capture: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LateJoin {
    #[default]
    Current,
    FromStart,
    Reject,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiredEvent {
    #[serde(deserialize_with = "deserialize_tick")]
    pub tick: i64,
    pub ordinal: u64,
    pub section: Identifier,
    pub action: AiredAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_instance: Option<Identifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiredAction {
    Start,
    End,
    Replacement,
    Cue,
    Dropout,
    Submitted,
    Delivered,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiredRun {
    pub events: Vec<AiredEvent>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire<T = BroadcastWire> {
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
    timebase: Timebase,
    body: T,
}

impl ScoreWire {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<BroadcastScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "broadcast" {
            return Err(invalid("expected a recs version 4 broadcast score"));
        }
        Ok(BroadcastScore(ScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            tags: header(&self.name, &self.title, self.tags)?,
            name: self.name,
            title: self.title,
            timebase: self.timebase,
            body: self.body.prepare(limits, 2)?,
        }))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BroadcastWire {
    sources: Vec<ProgrammeSource>,
    sections: Vec<Section>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aired: Option<AiredRun>,
}

impl BroadcastWire {
    fn prepare(self, limits: PreparationLimits, overhead: usize) -> Result<Broadcast, Error> {
        let records = overhead
            + 1
            + self.sources.len()
            + 5 * self.sections.len()
            + self.aired.as_ref().map_or(0, |run| 1 + run.events.len());
        if records > limits.max_records() {
            return Err(Error::Limit("broadcast score records"));
        }
        if self.sources.is_empty() || self.sections.is_empty() {
            return Err(invalid("broadcast requires sources and sections"));
        }
        let mut sources = BTreeSet::new();
        for source in &self.sources {
            if !sources.insert(&source.name) {
                return Err(invalid("duplicate programme source"));
            }
            if (source.kind == SourceKind::Relay) != source.relay_buffer.is_some()
                || source.relay_buffer == Some(0)
            {
                return Err(invalid("only relays declare a required positive buffer"));
            }
        }
        let mut sections = BTreeMap::new();
        for section in &self.sections {
            if sections.insert(&section.name, section).is_some() {
                return Err(invalid("duplicate programme section"));
            }
            section.validate(&sources)?;
        }
        if self.sections.iter().any(|section| {
            section
                .start
                .section
                .as_ref()
                .is_some_and(|parent| !sections.contains_key(parent))
        }) {
            return Err(invalid("after start references an unknown section"));
        }
        let order = dependency_order(
            self.sections.iter().map(|section| &section.name),
            self.sections.iter().filter_map(|section| {
                section
                    .start
                    .section
                    .as_ref()
                    .map(|parent| (parent, &section.name))
            }),
            "after start cycle",
        )?;
        let mut provisional = BTreeSet::new();
        for name in order {
            let section = sections[&name];
            if section.start.kind == StartKind::Cue
                || section.end.kind == EndKind::CueOrSourceEnd
                || section
                    .start
                    .section
                    .as_ref()
                    .is_some_and(|parent| provisional.contains(parent))
            {
                provisional.insert(&section.name);
            }
        }
        let provisional = self
            .sections
            .iter()
            .filter(|section| provisional.contains(&section.name))
            .map(|section| section.name.clone())
            .collect();
        if let Some(run) = &self.aired {
            if run.events.is_empty() {
                return Err(invalid("as-aired run requires an event"));
            }
            let mut ordinals = BTreeSet::new();
            let mut previous = None;
            for event in &run.events {
                let position = (event.tick, event.ordinal);
                if previous.is_some_and(|last| last > position) || !ordinals.insert(event.ordinal) {
                    return Err(invalid("as-aired events require ordered unique ordinals"));
                }
                if !sections.contains_key(&event.section) {
                    return Err(invalid("as-aired event references an unknown section"));
                }
                previous = Some(position);
            }
        }
        Ok(Broadcast {
            wire: self,
            provisional,
        })
    }
}

impl Section {
    fn validate(&self, sources: &BTreeSet<&Identifier>) -> Result<(), Error> {
        if !sources.contains(&self.source)
            || self
                .unavailable
                .source
                .as_ref()
                .is_some_and(|source| !sources.contains(source))
        {
            return Err(invalid("section references an unknown source"));
        }
        if (self.unavailable.kind == UnavailableKind::Replacement)
            != self.unavailable.source.is_some()
        {
            return Err(invalid("only replacement availability names a source"));
        }
        if self.transition.kind == TransitionKind::Cut && self.transition.duration != 0 {
            return Err(invalid("a cut has no duration"));
        }
        self.start.validate()?;
        self.end.validate()
    }
}

impl StartRule {
    fn validate(&self) -> Result<(), Error> {
        if self.kind != StartKind::Cue && (self.earliest.is_some() || self.deadline.is_some()) {
            return Err(invalid("only cue starts declare earliest or deadline"));
        }
        match (self.kind, self.tick, &self.section, &self.cue) {
            (StartKind::At, Some(_), None, None) | (StartKind::After, None, Some(_), None) => {
                Ok(())
            }
            (StartKind::Cue, None, None, Some(_)) => {
                if self
                    .deadline
                    .is_some_and(|end| end < self.earliest.unwrap_or(0))
                {
                    return Err(invalid("cue deadline must not precede earliest tick"));
                }
                Ok(())
            }
            _ => Err(invalid("start rule fields do not match its kind")),
        }
    }
}

impl EndRule {
    fn validate(&self) -> Result<(), Error> {
        match (self.kind, self.tick, self.duration, &self.cue, self.maximum) {
            (EndKind::At, Some(_), None, None, None) => Ok(()),
            (EndKind::Duration, None, Some(duration), None, None) if duration > 0 => Ok(()),
            (EndKind::CueOrSourceEnd, None, None, _, Some(maximum)) if maximum > 0 => Ok(()),
            _ => Err(invalid(
                "end rule fields do not match its kind or positive duration",
            )),
        }
    }
}

fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "broadcast".into()
}
fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
