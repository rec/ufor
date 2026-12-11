//! Ordered mapping and sampler predicates against an already-resolved event.
use super::{controls::ControlDeclaration, playback::Mapping};
use crate::{error::Error, identifier::Identifier, quantity};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    #[default]
    Start,
    Control,
    Release,
    LogicalRelease,
    SustainPress,
    SustainRelease,
}

impl Trigger {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Control => "control",
            Self::Release => "release",
            Self::LogicalRelease => "logical_release",
            Self::SustainPress => "sustain_press",
            Self::SustainRelease => "sustain_release",
        }
    }

    pub(crate) fn is_sustain(self) -> bool {
        matches!(self, Self::SustainPress | Self::SustainRelease)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VoiceMapping {
    pub(crate) name: Identifier,
    pub(crate) mapping: Mapping,
    #[serde(default)]
    pub(crate) trigger: Trigger,
}

impl VoiceMapping {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.trigger.is_sustain() != self.mapping.event_key().is_some() {
            return Err(invalid("event_key is required only for sustain voices"));
        }
        Ok(())
    }

    pub(crate) fn matches(&self, trigger: Trigger, key: i64, velocity: f64) -> bool {
        self.trigger == trigger && matches_note(&self.mapping, trigger, Some(key), velocity)
    }
}

/// Synth-family voice mappings in instrument declaration order.
#[derive(Debug)]
pub struct VoiceEligibility(Vec<VoiceMapping>);

impl VoiceEligibility {
    pub(crate) fn decode(value: serde_json::Value, maximum: usize) -> Result<Self, Error> {
        let voices: Vec<VoiceMapping> =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        quantity::record_budget(voices.len(), maximum)?;
        let mut names = BTreeSet::new();
        for voice in &voices {
            if !names.insert(&voice.name) {
                return Err(invalid("duplicate voice name"));
            }
            voice.validate()?;
        }
        Ok(Self(voices))
    }

    /// Return all mapped voices in declaration order.
    pub fn matching_voices(
        &self,
        trigger: Trigger,
        key: i64,
        velocity: f64,
    ) -> impl Iterator<Item = &Identifier> {
        self.0
            .iter()
            .filter_map(move |voice| voice.matches(trigger, key, velocity).then_some(&voice.name))
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub trigger: Trigger,
    pub key: Option<i64>,
    pub velocity: f64,
    pub active_articulation: Option<Identifier>,
    pub held_keys: Vec<i64>,
    #[serde(default)]
    pub key_latches: BTreeMap<Identifier, bool>,
    pub previous_key: Option<i64>,
    pub controls: BTreeMap<Identifier, f64>,
    pub control_event: Option<(Identifier, f64)>,
    #[serde(default)]
    pub control_value_changed: bool,
    pub note_on_count: u64,
    #[serde(default)]
    pub slot_sequence_positions: BTreeMap<Identifier, u64>,
    pub random_value: f64,
    #[serde(default)]
    pub key_pressure: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Slot {
    pub(super) name: Identifier,
    pub(super) mapping: Mapping,
    #[serde(default)]
    pub(super) trigger: Trigger,
    #[serde(default)]
    articulations: Vec<Identifier>,
    #[serde(default)]
    key_conditions: Vec<KeyCondition>,
    #[serde(default)]
    key_latch: Option<KeyLatch>,
    #[serde(default)]
    previous_key: Option<i64>,
    #[serde(default)]
    control_conditions: Vec<ControlCondition>,
    #[serde(default)]
    pub(super) control_trigger: Option<ControlTrigger>,
    #[serde(default)]
    sequence: Option<Sequence>,
    #[serde(default)]
    random_range: Option<RandomRange>,
    #[serde(default)]
    key_pressure: Option<KeyPressureRange>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyPressureRange {
    #[serde(default)]
    minimum: f64,
    #[serde(default = "one")]
    maximum: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyLatch {
    #[serde(default)]
    pub(super) initially_enabled: bool,
    #[serde(
        default,
        alias = "articulation",
        deserialize_with = "read_latch_articulations"
    )]
    pub(super) articulations: Vec<Identifier>,
    #[serde(default)]
    pub(super) press: Vec<KeyLatchEdge>,
    #[serde(default)]
    pub(super) release: Vec<KeyLatchEdge>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyLatchEdge {
    pub(super) key: i64,
    pub(super) enabled: bool,
}

fn read_latch_articulations<'de, D>(deserializer: D) -> Result<Vec<Identifier>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Articulations {
        Multiple(Vec<Identifier>),
        Single(Identifier),
    }

    Ok(match Option::<Articulations>::deserialize(deserializer)? {
        Some(Articulations::Multiple(names)) => names,
        Some(Articulations::Single(name)) => vec![name],
        None => Vec::new(),
    })
}

impl Slot {
    pub(super) fn validate_references(
        &self,
        controls: &BTreeMap<Identifier, ControlDeclaration>,
        articulations: &[Identifier],
    ) -> Result<(), Error> {
        if self
            .articulations
            .iter()
            .chain(self.key_latch.iter().flat_map(|latch| &latch.articulations))
            .any(|name| !articulations.contains(name))
        {
            return Err(invalid(format!(
                "Slot {}: unknown articulation",
                self.name.as_str()
            )));
        }
        for (name, minimum, maximum) in self
            .control_conditions
            .iter()
            .map(|value| (&value.control, value.minimum_value, value.maximum_value))
            .chain(self.control_trigger.iter().flat_map(ControlTrigger::ranges))
        {
            let control = controls
                .get(name)
                .ok_or_else(|| invalid(format!("Unknown control: {}", name.as_str())))?;
            control.validate_value(minimum)?;
            control.validate_value(maximum)?;
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyCondition {
    key: i64,
    pressed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlCondition {
    control: Identifier,
    #[serde(default)]
    minimum_value: f64,
    #[serde(default = "one")]
    maximum_value: f64,
}

impl ControlCondition {
    fn valid(&self) -> bool {
        -1.0 <= self.minimum_value
            && self.minimum_value <= self.maximum_value
            && self.maximum_value <= 1.0
    }

    fn accepts(&self, value: f64) -> bool {
        (self.minimum_value..=self.maximum_value).contains(&value)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ControlTrigger {
    control: Identifier,
    #[serde(default)]
    minimum_value: f64,
    #[serde(default = "one")]
    maximum_value: f64,
    #[serde(deserialize_with = "quantity::deserialize_hertz")]
    pub(super) pitch_hz: f64,
    pub(super) velocity: f64,
    #[serde(default)]
    additional_ranges: Vec<ControlCondition>,
    #[serde(default)]
    value_change_only: bool,
}

impl ControlTrigger {
    fn ranges(&self) -> impl Iterator<Item = (&Identifier, f64, f64)> {
        std::iter::once((&self.control, self.minimum_value, self.maximum_value)).chain(
            self.additional_ranges
                .iter()
                .map(|range| (&range.control, range.minimum_value, range.maximum_value)),
        )
    }

    fn valid(&self) -> bool {
        let mut controls = BTreeSet::new();
        self.pitch_hz.is_finite()
            && self.pitch_hz > 0.0
            && (0.0..=1.0).contains(&self.velocity)
            && self.ranges().all(|(control, minimum, maximum)| {
                -1.0 <= minimum && minimum <= maximum && maximum <= 1.0 && controls.insert(control)
            })
    }

    fn accepts(&self, context: &Context) -> bool {
        (!self.value_change_only || context.control_value_changed) && self.in_range(context)
    }

    fn in_range(&self, context: &Context) -> bool {
        context
            .control_event
            .as_ref()
            .is_some_and(|(control, value)| {
                self.ranges().any(|(name, minimum, maximum)| {
                    name == control && (minimum..=maximum).contains(value)
                })
            })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sequence {
    length: u64,
    position: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RandomRange {
    #[serde(default)]
    minimum: f64,
    #[serde(default = "one")]
    maximum: f64,
}

impl RandomRange {
    fn contains(&self, value: f64) -> bool {
        (self.minimum..self.maximum).contains(&value)
    }
}

/// Validated slot predicates in instrument declaration order.
#[derive(Debug)]
pub struct Eligibility(Vec<Slot>);

#[derive(Clone, Default)]
pub(super) struct History {
    pub(super) held_keys: bool,
    pub(super) key_latches: bool,
    pub(super) previous_keys: bool,
    pub(super) note_on_counts: bool,
}

impl Eligibility {
    pub(super) fn logical_release_slots(&self) -> impl Iterator<Item = &Slot> {
        self.0
            .iter()
            .filter(|slot| slot.trigger == Trigger::LogicalRelease)
    }

    pub(super) fn requires_key_pressure_input(&self) -> bool {
        self.0.iter().any(|slot| slot.key_pressure.is_some())
    }

    pub(super) fn history(&self) -> History {
        let mut history = History::default();
        for slot in &self.0 {
            history.held_keys |= !slot.key_conditions.is_empty();
            history.key_latches |= slot.key_latch.is_some();
            history.previous_keys |= slot.previous_key.is_some();
            history.note_on_counts |= slot.sequence.is_some() && slot.control_trigger.is_none();
        }
        history
    }

    pub(super) fn key_latches(&self) -> impl Iterator<Item = (&Identifier, &KeyLatch)> {
        self.0
            .iter()
            .filter_map(|slot| Some((&slot.name, slot.key_latch.as_ref()?)))
    }

    pub(crate) fn requires_pitch(&self, key: i64, velocity: f64) -> bool {
        self.0
            .iter()
            .any(|slot| slot.mapping.pitch_tracking() && slot.mapping.accepts_note(key, velocity))
    }

    pub(crate) fn decode(value: serde_json::Value, maximum: usize) -> Result<Self, Error> {
        let slots: Vec<Slot> =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        quantity::record_budget(slots.len(), maximum)?;
        Self::prepare(slots)
    }

    pub(super) fn prepare(slots: Vec<Slot>) -> Result<Self, Error> {
        let mut names = BTreeSet::new();
        for slot in &slots {
            if !names.insert(&slot.name) {
                return Err(invalid("duplicate sample slot"));
            }
            if let Some(latch) = &slot.key_latch {
                if latch.articulations.iter().collect::<BTreeSet<_>>().len()
                    != latch.articulations.len()
                {
                    return Err(invalid("duplicate key latch articulation"));
                }
                for edges in [&latch.press, &latch.release] {
                    if edges
                        .iter()
                        .map(|edge| edge.key)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != edges.len()
                    {
                        return Err(invalid("duplicate key latch edge"));
                    }
                }
            }
            let valid_mapping = if slot.trigger.is_sustain() {
                slot.mapping.has_sustain_mapping()
            } else {
                slot.mapping.event_key().is_none()
            };
            let starts = matches!(slot.trigger, Trigger::Start | Trigger::Control);
            if slot.trigger == Trigger::Control && slot.control_trigger.is_none()
                || !starts && (slot.control_trigger.is_some() || slot.sequence.is_some())
                || !valid_mapping
            {
                return Err(invalid(
                    "invalid eligibility declaration for sample trigger",
                ));
            }
            if slot
                .sequence
                .as_ref()
                .is_some_and(|s| s.position == 0 || s.position > s.length)
                || slot.random_range.as_ref().is_some_and(|r| {
                    !(0.0 <= r.minimum && r.minimum < r.maximum && r.maximum <= 1.0)
                })
            {
                return Err(invalid("invalid sample sequence or random range"));
            }
            if slot.control_conditions.iter().any(|c| !c.valid())
                || slot.control_trigger.as_ref().is_some_and(|c| !c.valid())
            {
                return Err(invalid("invalid sample control condition"));
            }
            if slot.key_pressure.as_ref().is_some_and(|range| {
                !(matches!(
                    slot.trigger,
                    Trigger::Start | Trigger::Release | Trigger::LogicalRelease
                ) && 0.0 <= range.minimum
                    && range.minimum <= range.maximum
                    && range.maximum <= 1.0)
            }) {
                return Err(invalid("invalid sample key pressure condition"));
            }
        }
        Ok(Self(slots))
    }

    pub(super) fn advance_slot_sequences(&self, context: &mut Context) {
        for slot in &self.0 {
            let (Some(sequence), Some(control)) = (&slot.sequence, &slot.control_trigger) else {
                continue;
            };
            let advance = match context.trigger {
                Trigger::Start => {
                    slot.trigger == Trigger::Start
                        && context
                            .key
                            .is_some_and(|key| slot.mapping.note_range().contains(&key))
                }
                Trigger::Control => {
                    context
                        .key
                        .is_none_or(|key| slot.mapping.note_range().contains(&key))
                        && control.in_range(context)
                        && slot
                            .random_range
                            .as_ref()
                            .is_none_or(|r| r.contains(context.random_value))
                }
                _ => false,
            };
            if advance {
                let position = context
                    .slot_sequence_positions
                    .entry(slot.name.clone())
                    .or_default();
                *position = *position % sequence.length + 1;
            }
        }
    }

    pub(super) fn valid_slot_sequence_position(&self, name: &Identifier, position: u64) -> bool {
        self.0.iter().any(|slot| {
            &slot.name == name
                && slot.control_trigger.is_some()
                && slot
                    .sequence
                    .as_ref()
                    .is_some_and(|s| (1..=s.length).contains(&position))
        })
    }

    pub fn matching_slots<'a>(&'a self, context: &Context) -> Result<Vec<&'a Identifier>, Error> {
        if !context.velocity.is_finite()
            || !(0.0..=1.0).contains(&context.random_value)
            || !(0.0..=1.0).contains(&context.key_pressure)
        {
            return Err(invalid(
                "sample velocity must be finite and random draw and key pressure in [0, 1]",
            ));
        }
        let held: BTreeSet<_> = context.held_keys.iter().copied().collect();
        let mut matches = Vec::new();
        for slot in &self.0 {
            if (slot.trigger != context.trigger && context.trigger != Trigger::Control)
                || !matches_note(
                    &slot.mapping,
                    context.trigger,
                    context.key,
                    context.velocity,
                )
                || context.trigger == Trigger::Control
                    && slot
                        .control_trigger
                        .as_ref()
                        .is_none_or(|trigger| !trigger.accepts(context))
                || (!slot.articulations.is_empty()
                    && !context
                        .active_articulation
                        .as_ref()
                        .is_some_and(|a| slot.articulations.contains(a)))
                || slot
                    .key_conditions
                    .iter()
                    .any(|c| held.contains(&c.key) != c.pressed)
                || slot.key_latch.as_ref().is_some_and(|latch| {
                    !context
                        .key_latches
                        .get(&slot.name)
                        .copied()
                        .unwrap_or(latch.initially_enabled)
                })
                || slot
                    .previous_key
                    .is_some_and(|key| Some(key) != context.previous_key)
                || slot.key_pressure.as_ref().is_some_and(|range| {
                    context.key.is_none()
                        || !(range.minimum..=range.maximum).contains(&context.key_pressure)
                })
            {
                continue;
            }
            let mut controls_match = true;
            for condition in &slot.control_conditions {
                let value = context.controls.get(&condition.control).ok_or_else(|| {
                    invalid(format!(
                        "missing sample control {}",
                        condition.control.as_str()
                    ))
                })?;
                if !condition.accepts(*value) {
                    controls_match = false;
                    break;
                }
            }
            if !controls_match
                || slot.sequence.as_ref().is_some_and(|seq| {
                    let position = if slot.control_trigger.is_some() {
                        context
                            .slot_sequence_positions
                            .get(&slot.name)
                            .copied()
                            .unwrap_or_default()
                    } else {
                        context
                            .note_on_count
                            .checked_sub(1)
                            .map_or(seq.length, |count| count % seq.length + 1)
                    };
                    position != seq.position
                })
                || slot
                    .random_range
                    .as_ref()
                    .is_some_and(|r| !r.contains(context.random_value))
            {
                continue;
            }
            matches.push(&slot.name);
        }
        Ok(matches)
    }
}

fn matches_note(mapping: &Mapping, trigger: Trigger, key: Option<i64>, velocity: f64) -> bool {
    key.is_none_or(|key| {
        if trigger == Trigger::Control {
            mapping.note_range().contains(&key)
        } else {
            mapping.accepts_note(key, velocity)
        }
    }) && (!trigger.is_sustain() || mapping.event_key() == key)
}

fn one() -> f64 {
    1.0
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
