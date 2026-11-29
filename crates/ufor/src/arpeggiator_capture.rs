//! Captured note material and lossless references into a source event ledger.

use crate::{
    envelfo::{Clock, PreparationLimits},
    error::Error,
    events::StoredEvent,
    identifier::Identifier,
    number::Rational,
    quantity::{ExactInput, serialize_exact},
    samples::playback::Slice,
    time::{Timebase, deserialize_tick},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct CapturedPhrase(Definition);

impl CapturedPhrase {
    pub fn capture_id(&self) -> &Identifier {
        &self.0.capture_id
    }

    pub fn timebase(&self) -> &Timebase {
        &self.0.timebase
    }

    pub fn end_tick(&self) -> i64 {
        self.0.end_tick
    }

    pub fn events(&self) -> &[StoredEvent] {
        &self.0.events
    }

    pub fn notes(&self) -> &[SourceNote] {
        &self.0.notes
    }

    pub fn prefix_events(&self) -> &[u64] {
        &self.0.prefix_events
    }

    pub(crate) fn decode<'de, D: Deserializer<'de>>(
        decoder: D,
        limits: PreparationLimits,
    ) -> Result<Self, D::Error> {
        Definition::deserialize(decoder)?
            .prepare(limits)
            .map_err(serde::de::Error::custom)
    }
}

impl<'de> Deserialize<'de> for CapturedPhrase {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        Self::decode(decoder, PreparationLimits::default())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceNote {
    pub capture_id: Identifier,
    pub note_id: Identifier,
    #[serde(deserialize_with = "deserialize_tick")]
    pub onset_tick: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub gate_end_tick: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub cell_end_tick: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onset_event: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_event: Option<u64>,
    #[serde(default)]
    pub expression_events: Vec<u64>,
    #[serde(default)]
    pub following_events: Vec<u64>,
    #[serde(default)]
    pub entry_state: BTreeMap<Identifier, EntryState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_key: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_velocity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<Slice>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EntryState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_event: Option<u64>,
}

/// One output lifetime selected from a captured source note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "OccurrenceDefinition")]
pub struct Occurrence {
    pub source_capture: Identifier,
    pub source_note: Identifier,
    pub bank_revision: u64,
    pub decision: u64,
    pub destination: Identifier,
    pub trigger_id: Identifier,
    pub clock: Clock,
    #[serde(serialize_with = "serialize_exact")]
    pub onset: Rational,
    #[serde(serialize_with = "serialize_exact")]
    pub gate_end: Rational,
    #[serde(serialize_with = "serialize_exact")]
    pub transposition_cents: Rational,
}

impl Occurrence {
    pub fn validate(&self) -> Result<(), Error> {
        if self.onset < 0.into() || self.gate_end < self.onset {
            return Err(invalid(
                "output gate end must be at or after its nonnegative onset",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OccurrenceDefinition {
    source_capture: Identifier,
    source_note: Identifier,
    bank_revision: u64,
    decision: u64,
    destination: Identifier,
    trigger_id: Identifier,
    clock: Clock,
    onset: ExactInput,
    gate_end: ExactInput,
    #[serde(default = "zero")]
    transposition_cents: ExactInput,
}

impl TryFrom<OccurrenceDefinition> for Occurrence {
    type Error = Error;

    fn try_from(value: OccurrenceDefinition) -> Result<Self, Error> {
        let unit = match value.clock {
            Clock::Seconds => "seconds",
            Clock::Beats => "beats",
        };
        let occurrence = Self {
            source_capture: value.source_capture,
            source_note: value.source_note,
            bank_revision: value.bank_revision,
            decision: value.decision,
            destination: value.destination,
            trigger_id: value.trigger_id,
            clock: value.clock,
            onset: value.onset.resolve(unit)?,
            gate_end: value.gate_end.resolve(unit)?,
            transposition_cents: value.transposition_cents.resolve("cents")?,
        };
        occurrence.validate()?;
        Ok(occurrence)
    }
}

fn zero() -> ExactInput {
    ExactInput::Integer(0)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    capture_id: Identifier,
    timebase: Timebase,
    #[serde(deserialize_with = "deserialize_tick")]
    end_tick: i64,
    #[serde(default)]
    events: Vec<StoredEvent>,
    #[serde(default)]
    notes: Vec<SourceNote>,
    #[serde(default)]
    prefix_events: Vec<u64>,
}

impl Definition {
    fn prepare(self, limits: PreparationLimits) -> Result<CapturedPhrase, Error> {
        let records = 2
            + self.events.len()
            + self.prefix_events.len()
            + self
                .notes
                .iter()
                .map(|note| {
                    1 + note.expression_events.len()
                        + note.following_events.len()
                        + note.entry_state.len()
                        + usize::from(note.region.is_some())
                })
                .sum::<usize>();
        if records > limits.max_records() {
            return Err(Error::Limit("captured phrase records"));
        }
        if self.events.iter().any(|event| event.tick > self.end_tick) {
            return Err(invalid("source event exceeds phrase end"));
        }
        if self
            .events
            .windows(2)
            .any(|pair| (pair[1].tick, pair[1].ordinal) <= (pair[0].tick, pair[0].ordinal))
        {
            return Err(invalid(
                "source events must increase in (tick, ordinal) order",
            ));
        }
        let event_tick = |index| {
            usize::try_from(index)
                .ok()
                .and_then(|index| self.events.get(index))
                .map(|event| event.tick)
                .ok_or_else(|| invalid("source event reference is outside the phrase ledger"))
        };
        for &index in &self.prefix_events {
            event_tick(index)?;
        }
        let mut notes = BTreeSet::new();
        for note in &self.notes {
            if !notes.insert(&note.note_id) {
                return Err(invalid("duplicate source note ID"));
            }
            if note.capture_id != self.capture_id {
                return Err(invalid("source note belongs to another capture"));
            }
            if note.gate_end_tick < note.onset_tick || note.cell_end_tick <= note.onset_tick {
                return Err(invalid(
                    "source note gate or cell precedes or contradicts its onset",
                ));
            }
            if note.gate_end_tick > self.end_tick || note.cell_end_tick > self.end_tick {
                return Err(invalid("source note gate or cell exceeds phrase end"));
            }
            if note.key.is_none() && note.selection_key.is_none() {
                return Err(invalid("source note requires a key or selection key"));
            }
            if [note.velocity, note.release_velocity]
                .into_iter()
                .flatten()
                .any(|value| !(0.0..=1.0).contains(&value))
            {
                return Err(invalid("source note velocity must be in [0, 1]"));
            }
            for (reference, tick) in [
                (note.onset_event, note.onset_tick),
                (note.release_event, note.gate_end_tick),
            ] {
                if let Some(index) = reference {
                    if event_tick(index)? != tick {
                        return Err(invalid(
                            "onset or release event must match its note boundary",
                        ));
                    }
                }
            }
            for state in note.entry_state.values() {
                if state
                    .value
                    .is_some_and(|value| !(-1.0..=1.0).contains(&value))
                {
                    return Err(invalid("entry state value must be in [-1, 1]"));
                }
                if let Some(index) = state.source_event {
                    if state.value.is_none() {
                        return Err(invalid("unknown entry state cannot have a source event"));
                    }
                    if event_tick(index)? > note.onset_tick {
                        return Err(invalid("entry state cannot observe a future event"));
                    }
                }
            }
            for &index in &note.expression_events {
                if event_tick(index)? < note.onset_tick {
                    return Err(invalid("note expression precedes note onset"));
                }
            }
            for &index in &note.following_events {
                if !(note.gate_end_tick..note.cell_end_tick).contains(&event_tick(index)?) {
                    return Err(invalid("following event is outside the note gap"));
                }
            }
        }
        Ok(CapturedPhrase(self))
    }
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
