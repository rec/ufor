//! Event history used for sampler eligibility and linked-take choices.

use super::{Sequence, TakeSelector};
use crate::error::Error;
use crate::events::{Action, PerformanceEvent};
use crate::identifier::Identifier;
use crate::samples::articulations::KeySwitch;
use crate::samples::eligibility::{Context, History, Trigger};
use crate::samples::slots::PreparedSlots;
use crate::samples::variation::DrawEvent;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionSnapshot {
    pub seed: u64,
    #[serde(default)]
    pub sequences: Vec<Sequence>,
    #[serde(default)]
    pub note_on_counts: BTreeMap<Identifier, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slot_sequence_positions: BTreeMap<Identifier, BTreeMap<Identifier, u64>>,
    #[serde(default)]
    pub articulations: BTreeMap<Identifier, Option<Identifier>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_latches: BTreeMap<Identifier, BTreeMap<Identifier, bool>>,
    #[serde(default)]
    pub controls: BTreeMap<Identifier, BTreeMap<Identifier, f64>>,
    #[serde(default)]
    pub held_keys: BTreeMap<Identifier, BTreeMap<Identifier, i64>>,
    #[serde(default)]
    pub previous_keys: BTreeMap<Identifier, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_pressures: BTreeMap<Identifier, BTreeMap<i64, f64>>,
}

/// Selection and event facts owned by one trace preparation.
#[derive(Clone)]
pub struct SelectionState<'a> {
    slots: &'a PreparedSlots,
    selector: TakeSelector,
    keyswitches: BTreeMap<i64, &'a KeySwitch>,
    history: History,
    state: SelectionSnapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EventRequirement {
    Ordinary,
    ChangedControl,
    ReleaseWithoutAttack,
}

impl<'a> SelectionState<'a> {
    pub fn new(slots: &'a PreparedSlots, seed: u64) -> Result<Self, Error> {
        let keyswitches = slots
            .latched_keys()?
            .iter()
            .map(|switch| (switch.key, switch))
            .collect();
        Ok(Self {
            slots,
            selector: slots.take_selector(seed)?,
            keyswitches,
            history: slots.eligibility().history(),
            state: SelectionSnapshot {
                seed,
                sequences: Vec::new(),
                note_on_counts: BTreeMap::new(),
                slot_sequence_positions: BTreeMap::new(),
                articulations: BTreeMap::new(),
                key_latches: BTreeMap::new(),
                controls: BTreeMap::new(),
                held_keys: BTreeMap::new(),
                previous_keys: BTreeMap::new(),
                key_pressures: BTreeMap::new(),
            },
        })
    }

    /// Resume event history and take choices against the same prepared sampler.
    pub fn from_snapshot(
        slots: &'a PreparedSlots,
        mut snapshot: SelectionSnapshot,
    ) -> Result<Self, Error> {
        let mut state = Self::new(slots, snapshot.seed)?;
        for (name, position) in snapshot.slot_sequence_positions.values().flatten() {
            if !slots
                .eligibility()
                .valid_slot_sequence_position(name, *position)
            {
                return Err(Error::Invalid(
                    "Invalid snapshot slot sequence position".into(),
                ));
            }
        }
        for controls in snapshot.controls.values() {
            for (name, value) in controls {
                let declaration = slots.controls().get(name).ok_or_else(|| {
                    Error::Invalid(format!("Unknown snapshot control: {}", name.as_str()))
                })?;
                declaration.validate_value(*value)?;
            }
        }
        for articulation in snapshot.articulations.values().flatten() {
            if !state
                .keyswitches
                .values()
                .any(|key| key.articulation.as_ref() == Some(articulation))
            {
                return Err(Error::Invalid(format!(
                    "Unknown latched snapshot articulation: {}",
                    articulation.as_str()
                )));
            }
        }
        for name in snapshot
            .key_latches
            .values()
            .flat_map(|latches| latches.keys())
        {
            if !slots
                .eligibility()
                .key_latches()
                .any(|(slot, _)| slot == name)
            {
                return Err(Error::Invalid("Unknown snapshot key latch".into()));
            }
        }
        if snapshot
            .key_pressures
            .values()
            .flat_map(|keys| keys.values())
            .any(|value| !(0.0..=1.0).contains(value))
        {
            return Err(Error::Invalid("Invalid snapshot key pressure".into()));
        }
        state
            .selector
            .restore_sequences(std::mem::take(&mut snapshot.sequences))?;
        state.state = snapshot;
        Ok(state)
    }

    /// Track a physical onset before matching slots. Returns whether its keyswitch consumes it.
    pub fn begin_onset(
        &mut self,
        part: &Identifier,
        trigger_id: &Identifier,
        key: i64,
    ) -> Result<bool, Error> {
        self.update_key_latches(part, key, true);
        if self.history.note_on_counts {
            let count = self.state.note_on_counts.entry(part.clone()).or_default();
            *count = count.checked_add(1).ok_or(Error::ArithmeticRange)?;
        }
        if self.history.held_keys || self.history.key_latches {
            self.state
                .held_keys
                .entry(part.clone())
                .or_default()
                .insert(trigger_id.clone(), key);
        }
        let Some(switch) = self.keyswitches.get(&key) else {
            return Ok(false);
        };
        if !switch.preserve_selection {
            self.state
                .articulations
                .insert(part.clone(), switch.articulation.clone());
        }
        Ok(switch.consume)
    }

    /// Remember the key after matching, including onsets consumed by a keyswitch.
    pub fn finish_onset(&mut self, part: &Identifier, key: i64) {
        if self.history.previous_keys {
            self.state.previous_keys.insert(part.clone(), key);
        }
    }

    pub(in crate::samples) fn consumes_key(&self, key: i64) -> bool {
        self.keyswitches
            .get(&key)
            .is_some_and(|switch| switch.consume)
    }

    /// Drop the held key before evaluating physical and logical release layers.
    pub fn release_key(&mut self, part: &Identifier, trigger_id: &Identifier) {
        if self.history.held_keys || self.history.key_latches {
            let held = self.state.held_keys.entry(part.clone()).or_default();
            if let Some(key) = held.remove(trigger_id) {
                self.update_key_latches(part, key, false);
            }
        }
    }

    fn update_key_latches(&mut self, part: &Identifier, key: i64, pressed: bool) {
        if !self.history.key_latches {
            return;
        }
        let previous = self
            .state
            .articulations
            .get(part)
            .map_or_else(|| self.slots.default_articulation(), Option::as_ref);
        let switch = self
            .keyswitches
            .get(&key)
            .filter(|switch| pressed && !switch.preserve_selection);
        for (name, latch) in self.slots.eligibility().key_latches() {
            let edges = if pressed {
                &latch.press
            } else {
                &latch.release
            };
            let action = edges
                .iter()
                .find(|edge| edge.key == key)
                .map(|edge| edge.enabled)
                .or_else(|| {
                    if switch?
                        .articulation
                        .as_ref()
                        .is_some_and(|name| latch.articulations.contains(name))
                    {
                        Some(true)
                    } else if previous.is_some_and(|name| latch.articulations.contains(name)) {
                        Some(false)
                    } else {
                        None
                    }
                });
            if let Some(enabled) = action {
                self.state
                    .key_latches
                    .entry(part.clone())
                    .or_default()
                    .insert(name.clone(), enabled);
            }
        }
    }

    /// Record a part control and report whether it differs from its held or default value.
    pub fn observe_part_control(
        &mut self,
        part: &Identifier,
        control: &Identifier,
        value: f64,
    ) -> bool {
        let previous = self
            .state
            .controls
            .entry(part.clone())
            .or_default()
            .insert(control.clone(), value);
        previous.or_else(|| {
            self.slots
                .controls()
                .get(control)
                .map(|d| d.default_value())
        }) != Some(value)
    }

    pub fn observe_key_pressure(&mut self, part: &Identifier, key: i64, value: f64) {
        self.state
            .key_pressures
            .entry(part.clone())
            .or_default()
            .insert(key, value);
    }

    pub(in crate::samples) fn key_pressure(&self, part: &Identifier, key: i64) -> f64 {
        self.state
            .key_pressures
            .get(part)
            .and_then(|pressures| pressures.get(&key))
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::samples) fn controls_at(
        &self,
        event: &PerformanceEvent,
        part: &Identifier,
    ) -> BTreeMap<Identifier, f64> {
        let mut controls: BTreeMap<_, _> = self
            .slots
            .controls()
            .iter()
            .map(|(name, declaration)| (name.clone(), declaration.default_value()))
            .collect();
        if let Some(part_controls) = self.state.controls.get(part) {
            controls.extend(
                part_controls
                    .iter()
                    .map(|(name, value)| (name.clone(), *value)),
            );
        }
        if let Action::Trigger {
            controls: overrides,
            ..
        } = event.payload.action()
        {
            controls.extend(overrides.iter().map(|(name, value)| (name.clone(), *value)));
        }
        controls
    }

    /// Match slots and advance take choice using the source event's identity and coordinates.
    pub fn select(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        trigger: Trigger,
        key: Option<i64>,
        velocity: f64,
    ) -> Result<Vec<Identifier>, Error> {
        self.select_with_control_change(event, part, trigger, key, velocity, false)
    }

    /// Select using the change flag returned by `observe_part_control`.
    pub fn select_with_control_change(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        trigger: Trigger,
        key: Option<i64>,
        velocity: f64,
        control_value_changed: bool,
    ) -> Result<Vec<Identifier>, Error> {
        let requirement = if control_value_changed {
            EventRequirement::ChangedControl
        } else {
            EventRequirement::Ordinary
        };
        self.select_for_event(event, part, trigger, key, velocity, requirement)
    }

    pub(in crate::samples) fn select_logical_release(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        key: i64,
        velocity: f64,
        has_attack: bool,
    ) -> Result<Vec<Identifier>, Error> {
        let requirement = if has_attack {
            EventRequirement::Ordinary
        } else {
            EventRequirement::ReleaseWithoutAttack
        };
        self.select_for_event(
            event,
            part,
            Trigger::LogicalRelease,
            Some(key),
            velocity,
            requirement,
        )
    }

    fn select_for_event(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        trigger: Trigger,
        key: Option<i64>,
        velocity: f64,
        requirement: EventRequirement,
    ) -> Result<Vec<Identifier>, Error> {
        let (trigger_id, control_event) = match event.payload.action() {
            Action::Trigger { trigger_id, .. } => (Some(trigger_id), None),
            Action::ControlChange {
                control,
                value,
                trigger_id,
                ..
            } => (trigger_id.as_ref(), Some((control.clone(), *value))),
            Action::Release { trigger_id, .. } | Action::EnvelfoChange { trigger_id, .. } => {
                (Some(trigger_id), None)
            }
            Action::KeyPressure { value, .. } => (
                None,
                self.slots
                    .key_pressure_control
                    .as_ref()
                    .map(|control| (control.clone(), *value)),
            ),
            Action::LfoChange { .. } => (None, None),
        };
        let draw = DrawEvent {
            seed: self.state.seed,
            part: part.clone(),
            trigger_id: trigger_id.cloned(),
            tick: event.tick,
            ordinal: event.ordinal,
        };
        let mut context = Context {
            trigger,
            key,
            velocity,
            active_articulation: self
                .state
                .articulations
                .get(part)
                .map_or_else(|| self.slots.default_articulation(), Option::as_ref)
                .cloned(),
            held_keys: self
                .state
                .held_keys
                .get(part)
                .into_iter()
                .flat_map(|keys| keys.values().copied())
                .collect(),
            key_latches: self
                .state
                .key_latches
                .get(part)
                .cloned()
                .unwrap_or_default(),
            previous_key: self.state.previous_keys.get(part).copied(),
            controls: self.controls_at(event, part),
            control_event,
            control_value_changed: requirement == EventRequirement::ChangedControl,
            note_on_count: self
                .state
                .note_on_counts
                .get(part)
                .copied()
                .unwrap_or_default(),
            random_value: draw.random_range_value(),
            key_pressure: key.map_or(0.0, |key| self.key_pressure(part, key)),
            slot_sequence_positions: self
                .state
                .slot_sequence_positions
                .get(part)
                .cloned()
                .unwrap_or_default(),
        };
        self.slots
            .eligibility()
            .advance_slot_sequences(&mut context);
        let eligible = self.slots.eligibility().matching_slots(&context)?;
        let names: Vec<_> = eligible
            .into_iter()
            .filter(|name| {
                requirement != EventRequirement::ReleaseWithoutAttack
                    || self.slots.trace_slots[*name].logical_release_without_attack
            })
            .cloned()
            .collect();
        let selection = self.selector.select(&names, part, trigger, key)?;
        if !context.slot_sequence_positions.is_empty() {
            self.state
                .slot_sequence_positions
                .insert(part.clone(), context.slot_sequence_positions);
        }
        Ok(selection)
    }

    pub fn into_snapshot(mut self) -> SelectionSnapshot {
        self.state.sequences = self.selector.sequences().cloned().collect();
        self.state
    }

    pub(in crate::samples) fn snapshot(&self) -> SelectionSnapshot {
        SelectionSnapshot {
            sequences: self.selector.sequences().cloned().collect(),
            ..self.state.clone()
        }
    }
}
