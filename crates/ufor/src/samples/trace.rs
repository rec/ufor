//! Prepare ordered sampler actions and an observational lifecycle snapshot.

use super::eligibility::Trigger;
use super::playback::PlaybackMode;
use super::routing::ChannelRoute;
use super::selection::state::{SelectionSnapshot, SelectionState};
use super::slots::PreparedSlots;
use super::source::{GeneratedSource, PreparedSource};
use super::variation::{DrawEvent, ResolvedVariation};
use super::window::SourceWindow;
use crate::control::schedule::{
    EventCoordinate, ScheduledEvent, quantized_tick, schedule_coordinates,
};
use crate::control::tempo::TempoMap;
use crate::error::Error;
use crate::events::{
    self, ControlScope, EnvelopeCommand, EnvelopeTarget, LfoCommand, PerformanceEvent,
};
use crate::identifier::Identifier;
use crate::instrument_trace::{
    ActiveTrigger, ActiveVoice, LifecycleSnapshot, read_unique_voices, reusable_trigger_index,
};
use crate::time::deserialize_signed_tick;
use crate::voice_admission::{self, Admission, Choke, NoteAdmission};
use crate::voice_release::ReleaseEvent;
use crate::voice_start;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
pub struct SampleTrace<'a> {
    pub seed: u64,
    pub actions: Vec<TraceAction<'a>>,
    pub snapshots: [SampleSnapshot; 1],
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(from = "SampleSnapshotDefinition")]
pub struct SampleSnapshot {
    #[serde(flatten)]
    pub lifecycle: LifecycleSnapshot,
    pub selection: SelectionSnapshot,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SampleSnapshotDefinition {
    #[serde(deserialize_with = "deserialize_signed_tick")]
    tick: i64,
    ordinal: u64,
    #[serde(default, deserialize_with = "read_unique_voices")]
    voices: Vec<ActiveVoice>,
    #[serde(default)]
    triggers: Vec<ActiveTrigger>,
    selection: SelectionSnapshot,
}

impl From<SampleSnapshotDefinition> for SampleSnapshot {
    fn from(value: SampleSnapshotDefinition) -> Self {
        Self {
            lifecycle: LifecycleSnapshot {
                tick: value.tick,
                ordinal: value.ordinal,
                voices: value.voices,
                triggers: value.triggers,
            },
            selection: value.selection,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TraceAction<'a> {
    pub tick: i64,
    pub ordinal: u64,
    #[serde(flatten)]
    pub action: Action<'a>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action<'a> {
    TriggerContext {
        part: Identifier,
        trigger_id: Identifier,
        velocity: f64,
        controls: BTreeMap<Identifier, f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<i64>,
    },
    TriggerRelease {
        part: Identifier,
        trigger_id: Identifier,
    },
    VoiceStart {
        voice_id: Identifier,
        part: Identifier,
        trigger_id: Option<Identifier>,
        template: Identifier,
        key: Option<i64>,
        velocity: f64,
        pitch_hz: Option<f64>,
        #[serde(flatten)]
        source: VoiceSource<'a>,
        channels: &'a [ChannelRoute],
        settings: &'a BTreeMap<&'static str, Box<RawValue>>,
        variation: ResolvedVariation,
        envelfo_key: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        noise_key: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        oscillator_phase_cycles: Option<f64>,
    },
    VoiceRetirement {
        voice_id: Identifier,
        cause: voice_admission::Cause,
        action: voice_admission::Action,
        fade_seconds: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        release_time_constant_seconds: Option<f64>,
    },
    Control {
        control: Identifier,
        value: f64,
        scope: ControlScope,
        part: Option<Identifier>,
        trigger_id: Option<Identifier>,
    },
    KeyPressure {
        part: Identifier,
        key: i64,
        control: Identifier,
        value: f64,
    },
    Lfo {
        name: Identifier,
        action: LfoCommand,
        rate: Option<f64>,
        position: Option<f64>,
        offset: Option<f64>,
    },
    Envelfo {
        target: EnvelopeTarget,
        name: Option<Identifier>,
        op: Option<Identifier>,
        part: Identifier,
        trigger_id: Identifier,
        action: EnvelopeCommand,
        position: Option<f64>,
        offset: Option<f64>,
    },
    Diagnostic {
        code: &'static str,
        message: String,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum VoiceSource<'a> {
    File {
        slice: &'a Identifier,
        start_frame: i64,
        alignment_frames: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        window: Option<SourceWindow>,
    },
    Generated {
        source: &'a GeneratedSource,
    },
}

/// Resolve the sampler trace at authored event coordinates without opening assets.
pub fn prepare<'a>(
    slots: &'a PreparedSlots,
    events: &[PerformanceEvent],
    seed: u64,
) -> Result<SampleTrace<'a>, Error> {
    prepare_impl(slots, events, seed, None)
}

/// Resolve authored sampler onset grids on a predeclared host transport.
pub fn prepare_with_clock<'a>(
    slots: &'a PreparedSlots,
    events: &[PerformanceEvent],
    seed: u64,
    tempo_map: &TempoMap,
    sample_rate: i64,
) -> Result<SampleTrace<'a>, Error> {
    if sample_rate <= 0 {
        return Err(Error::Invalid("sample rate must be positive".into()));
    }
    prepare_impl(slots, events, seed, Some((tempo_map, sample_rate)))
}

fn prepare_impl<'a>(
    slots: &'a PreparedSlots,
    events: &[PerformanceEvent],
    seed: u64,
    clock: Option<(&TempoMap, i64)>,
) -> Result<SampleTrace<'a>, Error> {
    if slots.logical_release_checks_callback_attacks {
        return Err(Error::Invalid(
            "logical release requires renderer callback voice state".into(),
        ));
    }
    let ordered = order_events(events)?;
    let mut state = State::new(slots, seed, clock)?;
    state.apply_events(events, &ordered)?;
    state.flush_pending(None)?;
    let position = ordered
        .last()
        .map_or((0, 0), |event| (event.tick, event.ordinal));
    let (tick, ordinal) = state.actions.last().map_or(position, |action| {
        position.max((action.tick, action.ordinal))
    });
    Ok(SampleTrace {
        seed,
        actions: state.actions,
        snapshots: [SampleSnapshot {
            lifecycle: LifecycleSnapshot {
                tick,
                ordinal,
                voices: state.voices,
                triggers: state.triggers,
            },
            selection: state.selection.into_snapshot(),
        }],
    })
}

/// Prepare consecutive half-open frame windows with one set of musical state.
pub struct TraceSession<'a, 'clock> {
    state: State<'a, 'clock>,
    next_frame: i64,
    clock_digest: [u8; 32],
}

/// One voice still allocated by the renderer at the start of a callback.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackVoice {
    pub voice_id: Identifier,
    /// Present only for voices started by a note-on, including release tails.
    pub attack: Option<CallbackAttack>,
}

/// The part and onset values retained for an allocated note-on voice.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackAttack {
    pub part: Identifier,
    pub key: i64,
    pub velocity: f64,
}

/// A checkpoint tied to the authored sampler JSON, seed, and fixed clock.
/// Unlike `SampleSnapshot`, it retains starts queued beyond the window.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TraceCheckpoint {
    version: u8,
    sampler_digest: [u8; 32],
    clock_digest: [u8; 32],
    next_frame: i64,
    selection: SelectionSnapshot,
    next_voice: u64,
    #[serde(deserialize_with = "read_unique_voices")]
    voices: Vec<ActiveVoice>,
    #[serde(
        default,
        deserialize_with = "read_unique_voices",
        skip_serializing_if = "Vec::is_empty"
    )]
    releasing_choke_voices: Vec<ActiveVoice>,
    triggers: Vec<ActiveTrigger>,
    latest_key_velocities: BTreeMap<Identifier, BTreeMap<i64, f64>>,
    sustain: BTreeMap<Identifier, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sostenuto: BTreeMap<Identifier, SostenutoPart>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sustained_choke_releases: BTreeMap<Identifier, Vec<SustainedChokeRelease>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    key_released_attacks: BTreeSet<Identifier>,
    pending: Vec<CheckpointOnset>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CheckpointOnset {
    tick: i64,
    event: PerformanceEvent,
    slots: Vec<Identifier>,
}

impl TraceCheckpoint {
    /// Decode the typed checkpoint with the same size limit as `to_json`.
    pub fn from_json(text: &str) -> Result<Self, Error> {
        check_checkpoint_size(text)?;
        serde_json::from_str(text).map_err(|error| Error::Invalid(error.to_string()))
    }

    /// Encode a checkpoint up to 16 MiB. Longer histories can outgrow the
    /// generic score value-count limit while still fitting this budget.
    pub fn to_json(&self) -> Result<String, Error> {
        let text =
            serde_json::to_string(self).map_err(|error| Error::Invalid(error.to_string()))?;
        check_checkpoint_size(&text)?;
        Ok(text)
    }
}

fn check_checkpoint_size(text: &str) -> Result<(), Error> {
    if text.len() > 16 * 1024 * 1024 {
        return Err(Error::Limit("sampler checkpoint bytes"));
    }
    Ok(())
}

impl<'a, 'clock> TraceSession<'a, 'clock> {
    pub fn new(
        slots: &'a PreparedSlots,
        seed: u64,
        start_frame: i64,
        clock: Option<(&'clock TempoMap, i64)>,
    ) -> Result<Self, Error> {
        let clock_json =
            serde_json::to_vec(&clock).map_err(|error| Error::Invalid(error.to_string()))?;
        Ok(Self {
            state: State::new(slots, seed, clock)?,
            next_frame: start_frame,
            clock_digest: Sha256::digest(clock_json).into(),
        })
    }

    pub fn next_frame(&self) -> i64 {
        self.next_frame
    }

    /// Process `[next_frame, end_frame)` and return only actions in that window.
    /// A failed window leaves the session at its previous position.
    pub fn advance(
        &mut self,
        end_frame: i64,
        events: &[PerformanceEvent],
    ) -> Result<Vec<TraceAction<'a>>, Error> {
        self.advance_window(end_frame, events, None)
    }

    /// Process a host callback using the renderer's allocations before rendering it.
    /// Include voices that are fading out but have not yet freed their slots.
    pub fn advance_callback(
        &mut self,
        end_frame: i64,
        events: &[PerformanceEvent],
        voices: &[CallbackVoice],
    ) -> Result<Vec<TraceAction<'a>>, Error> {
        self.advance_window(end_frame, events, Some(voices))
    }

    fn advance_window(
        &mut self,
        end_frame: i64,
        events: &[PerformanceEvent],
        voices: Option<&[CallbackVoice]>,
    ) -> Result<Vec<TraceAction<'a>>, Error> {
        if self.state.slots.logical_release_checks_callback_attacks != voices.is_some() {
            return Err(Error::Invalid(
                "callback voice state must match the logical release profile".into(),
            ));
        }
        if end_frame < self.next_frame
            || events
                .iter()
                .any(|event| !(self.next_frame..end_frame).contains(&event.tick))
        {
            return Err(Error::Invalid(
                "Sampler events must be inside the next frame window".into(),
            ));
        }
        let ordered = order_events(events)?;
        let mut next = self.state.clone();
        if let Some(voices) = voices {
            let mut ids = BTreeSet::new();
            for voice in voices {
                if !ids.insert(&voice.voice_id) {
                    return Err(Error::Invalid("duplicate callback voice ID".into()));
                }
                if let Some(attack) = &voice.attack {
                    if !(0.0..=1.0).contains(&attack.velocity) {
                        return Err(Error::Invalid(
                            "callback attack velocity must be in [0, 1]".into(),
                        ));
                    }
                    next.callback_attacks
                        .insert(voice.voice_id.clone(), attack.clone());
                }
            }
            next.voices.retain(|voice| ids.contains(&voice.voice_id));
            next.releasing_choke_voices
                .retain(|voice| ids.contains(&voice.voice_id));
            next.key_released_attacks.retain(|id| ids.contains(id));
        }
        next.apply_events(events, &ordered)?;
        next.flush_pending(Some(end_frame))?;
        next.occupied.clear();
        next.callback_attacks.clear();
        let actions = std::mem::take(&mut next.actions);
        self.state = next;
        self.next_frame = end_frame;
        Ok(actions)
    }

    pub fn checkpoint(&self) -> TraceCheckpoint {
        TraceCheckpoint {
            version: 1,
            sampler_digest: self.state.slots.trace_source_digest,
            clock_digest: self.clock_digest,
            next_frame: self.next_frame,
            selection: self.state.selection.snapshot(),
            next_voice: self.state.next_voice,
            voices: self.state.voices.clone(),
            releasing_choke_voices: self.state.releasing_choke_voices.clone(),
            triggers: self.state.triggers.clone(),
            latest_key_velocities: self.state.latest_key_velocities.clone(),
            sustain: self.state.sustain.clone(),
            sostenuto: self.state.sostenuto.clone(),
            sustained_choke_releases: self.state.sustained_choke_releases.clone(),
            key_released_attacks: self.state.key_released_attacks.clone(),
            pending: self
                .state
                .pending
                .iter()
                .map(|(&(tick, _, _), pending)| CheckpointOnset {
                    tick,
                    event: pending.event.clone(),
                    slots: pending.slots.clone(),
                })
                .collect(),
        }
    }

    /// Restore a checkpoint against the same prepared sampler and clock.
    pub fn restore(&mut self, checkpoint: TraceCheckpoint) -> Result<(), Error> {
        if checkpoint.version != 1
            || self.state.slots.trace_source_digest != checkpoint.sampler_digest
            || self.clock_digest != checkpoint.clock_digest
            || self.state.seed != checkpoint.selection.seed
        {
            return Err(Error::Invalid(
                "Sampler checkpoint does not match the trace preparation".into(),
            ));
        }
        let pending = self.validate_checkpoint(&checkpoint)?;
        let selection = SelectionState::from_snapshot(self.state.slots, checkpoint.selection)?;
        self.state.selection = selection;
        self.state.next_voice = checkpoint.next_voice;
        self.state.voices = checkpoint.voices;
        self.state.releasing_choke_voices = checkpoint.releasing_choke_voices;
        self.state.triggers = checkpoint.triggers;
        self.state.latest_key_velocities = checkpoint.latest_key_velocities;
        self.state.sustain = checkpoint.sustain;
        self.state.sostenuto = checkpoint.sostenuto;
        self.state.sustained_choke_releases = checkpoint.sustained_choke_releases;
        self.state.key_released_attacks = checkpoint.key_released_attacks;
        self.state.pending = pending;
        self.next_frame = checkpoint.next_frame;
        Ok(())
    }

    fn validate_checkpoint(&self, checkpoint: &TraceCheckpoint) -> Result<PendingOnsets, Error> {
        let invalid =
            || Error::Invalid("Invalid sampler checkpoint lifecycle or pending onset".into());
        let templates = &self.state.slots.trace_slots;
        if (!self.state.slots.release_choked_attacks
            && !checkpoint.sustained_choke_releases.is_empty())
            || checkpoint
                .sustained_choke_releases
                .values()
                .flatten()
                .any(|release| {
                    !(0.0..=1.0).contains(&release.note.velocity)
                        || release
                            .note
                            .pitch_hz
                            .is_some_and(|pitch| !pitch.is_finite() || pitch <= 0.0)
                        || templates
                            .get(&release.template)
                            .is_none_or(|slot| slot.trigger != Trigger::LogicalRelease)
                })
        {
            return Err(invalid());
        }
        if !checkpoint.key_released_attacks.is_empty() {
            let attacks: BTreeSet<_> = checkpoint
                .voices
                .iter()
                .filter(|voice| voice.template_trigger == Trigger::Start)
                .map(|voice| &voice.voice_id)
                .collect();
            if !self.state.slots.release_attacks_by_key
                || !checkpoint
                    .key_released_attacks
                    .iter()
                    .all(|id| attacks.contains(id))
            {
                return Err(invalid());
            }
        }
        if (self.state.slots.sostenuto.is_none() && !checkpoint.sostenuto.is_empty())
            || checkpoint.sostenuto.values().any(|pedal| {
                pedal.keys.iter().chain(&pedal.transferred).any(|note| {
                    !(0.0..=1.0).contains(&note.velocity)
                        || note
                            .pitch_hz
                            .is_some_and(|pitch| !pitch.is_finite() || pitch <= 0.0)
                })
            })
        {
            return Err(invalid());
        }
        let mut triggers = BTreeMap::new();
        for trigger in &checkpoint.triggers {
            if !(0.0..=1.0).contains(&trigger.velocity)
                || trigger
                    .pitch_hz
                    .is_some_and(|pitch| !pitch.is_finite() || pitch <= 0.0)
                || trigger.logical_released && !trigger.physically_released
                || trigger
                    .templates
                    .iter()
                    .chain(&trigger.logical_release_templates)
                    .any(|name| !templates.contains_key(name))
                || triggers
                    .insert((&trigger.part, &trigger.trigger_id), trigger)
                    .is_some()
            {
                return Err(invalid());
            }
        }
        if !checkpoint.releasing_choke_voices.is_empty() {
            let active_ids: BTreeSet<_> = checkpoint
                .voices
                .iter()
                .map(|voice| &voice.voice_id)
                .collect();
            if !self.state.slots.release_choked_attacks
                || checkpoint.releasing_choke_voices.iter().any(|voice| {
                    voice.template_trigger != Trigger::Start
                        || voice.choke_group.is_none()
                        || active_ids.contains(&voice.voice_id)
                })
            {
                return Err(invalid());
            }
        }
        if checkpoint
            .voices
            .iter()
            .chain(&checkpoint.releasing_choke_voices)
            .any(|voice| {
                voice_number(&voice.voice_id).is_none_or(|id| id >= checkpoint.next_voice)
                    || templates
                        .get(&voice.template)
                        .is_none_or(|slot| slot.choke_group != voice.choke_group)
                    || voice.trigger_id.as_ref().is_some_and(|trigger_id| {
                        !triggers.contains_key(&(&voice.part, trigger_id))
                    })
            })
            || checkpoint
                .latest_key_velocities
                .values()
                .flat_map(|keys| keys.values())
                .any(|value| !(0.0..=1.0).contains(value))
        {
            return Err(invalid());
        }

        let mut pending = BTreeMap::new();
        for onset in &checkpoint.pending {
            let Some((tempo, rate)) = self.state.clock else {
                return Err(invalid());
            };
            let events::Action::Trigger {
                part,
                trigger_id,
                key,
                velocity,
                pitch_hz,
                ..
            } = onset.event.payload.action()
            else {
                return Err(invalid());
            };
            let trigger = triggers.get(&(part, trigger_id)).ok_or_else(invalid)?;
            if onset.event.tick >= checkpoint.next_frame
                || onset.tick < checkpoint.next_frame
                || trigger.physically_released
                || trigger.key != *key
                || trigger.velocity != *velocity
                || trigger.pitch_hz != *pitch_hz
                || onset.slots.is_empty()
            {
                return Err(invalid());
            }
            onset
                .event
                .payload
                .validate_controls(self.state.slots.controls())?;
            let mut matching_slots = Vec::new();
            for name in &trigger.templates {
                if let Some(grid) = templates[name].onset_grid {
                    if quantized_tick(
                        tempo,
                        rate,
                        onset.event.tick,
                        grid.period_beats,
                        grid.offset_beats,
                    )? == Some(onset.tick)
                    {
                        matching_slots.push(name);
                    }
                }
            }
            if !matching_slots.into_iter().eq(&onset.slots)
                || pending
                    .insert(
                        (onset.tick, onset.event.tick, onset.event.ordinal),
                        PendingOnset {
                            event: onset.event.clone(),
                            slots: onset.slots.clone(),
                        },
                    )
                    .is_some()
            {
                return Err(invalid());
            }
        }
        Ok(pending)
    }
}

fn order_events(events: &[PerformanceEvent]) -> Result<Vec<ScheduledEvent>, Error> {
    let coordinates: Vec<_> = events
        .iter()
        .map(|event| EventCoordinate {
            tick: event.tick,
            ordinal: event.ordinal,
            quantize_beats: None,
        })
        .collect();
    schedule_coordinates(&coordinates, None)
}

impl<'a, 'clock> State<'a, 'clock> {
    fn new(
        slots: &'a PreparedSlots,
        seed: u64,
        clock: Option<(&'clock TempoMap, i64)>,
    ) -> Result<Self, Error> {
        if clock.is_some_and(|(_, rate)| rate <= 0) {
            return Err(Error::Invalid("sample rate must be positive".into()));
        }
        let selection = SelectionState::new(slots, seed)?;
        let has_grid = slots
            .trace_slots
            .values()
            .any(|slot| slot.onset_grid.is_some());
        if has_grid && clock.is_none() {
            return Err(Error::Invalid(
                "Sampler onset grids require a host tempo map and sample rate".into(),
            ));
        }
        Ok(Self {
            slots,
            seed,
            selection,
            actions: Vec::new(),
            callback_attacks: BTreeMap::new(),
            voices: Vec::new(),
            releasing_choke_voices: Vec::new(),
            triggers: Vec::new(),
            latest_key_velocities: BTreeMap::new(),
            sustain: BTreeMap::new(),
            sostenuto: BTreeMap::new(),
            sustained_choke_releases: BTreeMap::new(),
            key_released_attacks: BTreeSet::new(),
            next_voice: 0,
            clock: clock.filter(|_| has_grid),
            pending: BTreeMap::new(),
            occupied: BTreeMap::new(),
            pool_by_template: slots
                .trace_slots
                .iter()
                .map(|(name, slot)| (name.clone(), slot.voice_pool.clone()))
                .collect(),
            requires_admission: slots.voice_policy.is_some()
                || !slots.voice_pools.is_empty()
                || !slots.note_voice_pools.is_empty()
                || slots
                    .trace_slots
                    .values()
                    .any(|slot| !slot.chokes.is_empty()),
        })
    }

    fn apply_events(
        &mut self,
        events: &[PerformanceEvent],
        ordered: &[ScheduledEvent],
    ) -> Result<(), Error> {
        if self.clock.is_some() {
            self.occupied
                .extend(ordered.iter().map(|event| (event.tick, event.ordinal)));
        }
        for coordinate in ordered {
            let event = &events[coordinate.index];
            self.flush_pending(Some(event.tick))?;
            event.payload.validate_controls(self.slots.controls())?;
            if matches!(event.payload.action(), events::Action::LfoChange { name, .. } if self.slots.is_modulated_lfo(name))
            {
                return Err(Error::Invalid(
                    "LFO commands cannot address a rate- or depth-modulated LFO".into(),
                ));
            }
            self.apply(event)?;
        }
        Ok(())
    }
}

#[derive(Clone)]
struct State<'a, 'clock> {
    slots: &'a PreparedSlots,
    seed: u64,
    selection: SelectionState<'a>,
    actions: Vec<TraceAction<'a>>,
    callback_attacks: BTreeMap<Identifier, CallbackAttack>,
    voices: Vec<ActiveVoice>,
    releasing_choke_voices: Vec<ActiveVoice>,
    triggers: Vec<ActiveTrigger>,
    latest_key_velocities: BTreeMap<Identifier, BTreeMap<i64, f64>>,
    sustain: BTreeMap<Identifier, bool>,
    sostenuto: BTreeMap<Identifier, SostenutoPart>,
    sustained_choke_releases: BTreeMap<Identifier, Vec<SustainedChokeRelease>>,
    key_released_attacks: BTreeSet<Identifier>,
    next_voice: u64,
    clock: Option<(&'clock TempoMap, i64)>,
    pending: PendingOnsets,
    occupied: BTreeMap<i64, u64>,
    pool_by_template: BTreeMap<Identifier, Option<Identifier>>,
    requires_admission: bool,
}

#[derive(Clone)]
struct PendingOnset {
    event: PerformanceEvent,
    slots: Vec<Identifier>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SostenutoPart {
    pressed: bool,
    attacks: BTreeSet<Identifier>,
    keys: Vec<CapturedRelease>,
    transferred: Vec<CapturedRelease>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CapturedRelease {
    key: i64,
    velocity: f64,
    pitch_hz: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SustainedChokeRelease {
    template: Identifier,
    note: CapturedRelease,
}

type PendingOnsets = BTreeMap<(i64, i64, u64), PendingOnset>;

struct Onset<'a> {
    part: &'a Identifier,
    trigger_id: Option<&'a Identifier>,
    key: Option<i64>,
    velocity: f64,
    pitch_hz: Option<f64>,
}

impl<'a> From<&'a ActiveTrigger> for Onset<'a> {
    fn from(trigger: &'a ActiveTrigger) -> Self {
        Self {
            part: &trigger.part,
            trigger_id: Some(&trigger.trigger_id),
            key: Some(trigger.key),
            velocity: trigger.velocity,
            pitch_hz: trigger.pitch_hz,
        }
    }
}

impl<'a> State<'a, '_> {
    fn apply(&mut self, event: &PerformanceEvent) -> Result<(), Error> {
        match event.payload.action() {
            events::Action::Trigger {
                part,
                trigger_id,
                key,
                velocity,
                pitch_hz,
                controls,
            } => {
                if let Some(index) =
                    reusable_trigger_index(&self.triggers, &self.voices, part, trigger_id)?
                {
                    self.triggers.remove(index);
                }
                let consumes = self.selection.begin_onset(part, trigger_id, *key)?;
                let mut onset_controls: BTreeMap<_, _> = self
                    .slots
                    .controls()
                    .iter()
                    .map(|(name, control)| (name.clone(), control.default_value()))
                    .collect();
                onset_controls.extend(controls.iter().map(|(name, value)| (name.clone(), *value)));
                let context_key = self.slots.key_pressure_control.as_ref().map(|control| {
                    onset_controls.insert(control.clone(), self.selection.key_pressure(part, *key));
                    *key
                });
                self.push(
                    event,
                    Action::TriggerContext {
                        part: part.clone(),
                        trigger_id: trigger_id.clone(),
                        velocity: *velocity,
                        controls: onset_controls,
                        key: context_key,
                    },
                );
                let selected = if consumes {
                    Vec::new()
                } else {
                    self.selection
                        .select(event, part, Trigger::Start, Some(*key), *velocity)?
                };
                let trigger = ActiveTrigger {
                    part: part.clone(),
                    trigger_id: trigger_id.clone(),
                    key: *key,
                    velocity: *velocity,
                    pitch_hz: *pitch_hz,
                    templates: selected.clone(),
                    logical_release_templates: Vec::new(),
                    release_velocity: None,
                    physically_released: false,
                    logical_released: false,
                };
                self.queue_onset(event, (&trigger).into(), &selected)?;
                if self.slots.release_velocity_from_latest_key && !consumes {
                    self.latest_key_velocities
                        .entry(part.clone())
                        .or_default()
                        .insert(*key, *velocity);
                }
                self.triggers.push(trigger);
                self.selection.finish_onset(part, *key);
            }
            events::Action::Release { part, trigger_id } => {
                self.pending.retain(|_, pending| {
                    !matches!(pending.event.payload.action(), events::Action::Trigger {
                        part: p, trigger_id: t, ..
                    } if p == part && t == trigger_id)
                });
                self.key_release(event, part, trigger_id)?
            }
            events::Action::KeyPressure { part, key, value } => {
                self.selection.observe_key_pressure(part, *key, *value);
                if let Some(control) = &self.slots.key_pressure_control {
                    self.push(
                        event,
                        Action::KeyPressure {
                            part: part.clone(),
                            key: *key,
                            control: control.clone(),
                            value: *value,
                        },
                    );
                    let selected = self.selection.select_with_control_change(
                        event,
                        part,
                        Trigger::Control,
                        Some(*key),
                        1.0,
                        true,
                    )?;
                    self.start_slots(
                        event,
                        Onset {
                            part,
                            trigger_id: None,
                            key: None,
                            velocity: 1.0,
                            pitch_hz: None,
                        },
                        Trigger::Control,
                        &selected,
                        None,
                    )?;
                }
            }
            events::Action::ControlChange {
                control,
                value,
                scope,
                part,
                trigger_id,
            } => {
                self.push(
                    event,
                    Action::Control {
                        control: control.clone(),
                        value: *value,
                        scope: *scope,
                        part: part.clone(),
                        trigger_id: trigger_id.clone(),
                    },
                );
                if let (ControlScope::Part, Some(part)) = (scope, part) {
                    let changed = self.selection.observe_part_control(part, control, *value);
                    if let Some(sustain) = self
                        .slots
                        .sustain
                        .as_ref()
                        .filter(|sustain| control == sustain.control())
                    {
                        self.pedal_change(event, part, *value, sustain.threshold())?;
                    }
                    if let Some(sostenuto) = self
                        .slots
                        .sostenuto
                        .as_ref()
                        .filter(|sostenuto| control == sostenuto.control())
                    {
                        self.sostenuto_change(event, part, *value >= sostenuto.threshold())?;
                    }
                    let selected = self.selection.select_with_control_change(
                        event,
                        part,
                        Trigger::Control,
                        None,
                        1.0,
                        changed,
                    )?;
                    self.start_slots(
                        event,
                        Onset {
                            part,
                            trigger_id: None,
                            key: None,
                            velocity: 1.0,
                            pitch_hz: None,
                        },
                        Trigger::Control,
                        &selected,
                        None,
                    )?;
                }
            }
            events::Action::LfoChange {
                name,
                action,
                rate,
                position,
                offset,
            } => self.push(
                event,
                Action::Lfo {
                    name: name.clone(),
                    action: *action,
                    rate: *rate,
                    position: *position,
                    offset: *offset,
                },
            ),
            events::Action::EnvelfoChange {
                target,
                name,
                op,
                part,
                trigger_id,
                action,
                position,
                offset,
                ..
            } => self.push(
                event,
                Action::Envelfo {
                    target: *target,
                    name: name.clone(),
                    op: op.clone(),
                    part: part.clone(),
                    trigger_id: trigger_id.clone(),
                    action: *action,
                    position: *position,
                    offset: *offset,
                },
            ),
        }
        Ok(())
    }

    fn push(&mut self, event: &PerformanceEvent, action: Action<'a>) {
        self.push_at((event.tick, event.ordinal), action);
    }

    fn push_at(&mut self, (tick, ordinal): (i64, u64), action: Action<'a>) {
        self.actions.push(TraceAction {
            tick,
            ordinal,
            action,
        });
    }

    fn queue_onset(
        &mut self,
        event: &PerformanceEvent,
        onset: Onset<'_>,
        selected: &[Identifier],
    ) -> Result<(), Error> {
        let Some((tempo_map, sample_rate)) = self.clock else {
            return self.start_slots(event, onset, Trigger::Start, selected, None);
        };
        let mut batches = BTreeMap::<i64, Vec<Identifier>>::new();
        for name in selected {
            let tick = if let Some(grid) = self.slots.trace_slots[name].onset_grid {
                let Some(tick) = quantized_tick(
                    tempo_map,
                    sample_rate,
                    event.tick,
                    grid.period_beats,
                    grid.offset_beats,
                )?
                else {
                    continue;
                };
                tick
            } else {
                event.tick
            };
            batches.entry(tick).or_default().push(name.clone());
        }
        if let Some(immediate) = batches.remove(&event.tick) {
            self.start_slots(event, onset, Trigger::Start, &immediate, None)?;
        }
        for (tick, slots) in batches {
            self.pending.insert(
                (tick, event.tick, event.ordinal),
                PendingOnset {
                    event: event.clone(),
                    slots,
                },
            );
        }
        Ok(())
    }

    fn flush_pending(&mut self, before: Option<i64>) -> Result<(), Error> {
        while let Some((&(tick, _, _), _)) = self.pending.first_key_value() {
            if before.is_some_and(|before| tick >= before) {
                break;
            }
            let (_, PendingOnset { event, slots }) =
                self.pending.pop_first().expect("pending onset");
            let events::Action::Trigger {
                part,
                trigger_id,
                key,
                velocity,
                pitch_hz,
                ..
            } = event.payload.action()
            else {
                unreachable!("only note-on events enter the onset queue")
            };
            let ordinal = match self.occupied.get(&tick) {
                Some(last) => last.checked_add(1).ok_or(Error::ArithmeticRange)?,
                None => 0,
            };
            self.occupied.insert(tick, ordinal);
            self.start_slots(
                &event,
                Onset {
                    part,
                    trigger_id: Some(trigger_id),
                    key: Some(*key),
                    velocity: *velocity,
                    pitch_hz: *pitch_hz,
                },
                Trigger::Start,
                &slots,
                Some((tick, ordinal)),
            )?;
        }
        Ok(())
    }

    fn select_and_start(
        &mut self,
        event: &PerformanceEvent,
        onset: Onset<'_>,
        kind: Trigger,
    ) -> Result<(), Error> {
        let selected = self
            .selection
            .select(event, onset.part, kind, onset.key, onset.velocity)?;
        self.start_slots(event, onset, kind, &selected, None)
    }

    fn start_slots(
        &mut self,
        event: &PerformanceEvent,
        onset: Onset<'_>,
        kind: Trigger,
        selected: &[Identifier],
        dispatch: Option<(i64, u64)>,
    ) -> Result<(), Error> {
        if selected.is_empty() {
            return Ok(());
        }
        let at @ (tick, ordinal) = dispatch.unwrap_or((event.tick, event.ordinal));
        let mut window_values = None;
        let mut playable = Vec::with_capacity(selected.len());
        for name in selected {
            let window = if let Some(window) = &self.slots.trace_slots[name].source_window {
                let values = window_values
                    .get_or_insert_with(|| self.selection.controls_at(event, onset.part));
                let Some(captured) = window.capture(self.slots.controls(), values) else {
                    continue;
                };
                Some(captured)
            } else {
                None
            };
            playable.push((name, window));
        }
        if self.requires_admission {
            let mut counts = BTreeMap::new();
            let mut chokes = if self.slots.suppress_delayed_release_chokes
                && kind == Trigger::LogicalRelease
                && matches!(event.payload.action(), events::Action::ControlChange { .. })
            {
                Vec::new()
            } else {
                selected
                    .iter()
                    .flat_map(|name| self.slots.trace_slots[name].chokes.iter().cloned())
                    .collect()
            };
            if self.slots.release_choked_attacks && !chokes.is_empty() {
                let dispatch_release_layers =
                    matches!(
                        kind,
                        Trigger::Start | Trigger::Release | Trigger::LogicalRelease
                    ) && !matches!(event.payload.action(), events::Action::ControlChange { .. });
                self.choke(
                    event,
                    &onset,
                    at,
                    std::mem::take(&mut chokes),
                    dispatch_release_layers,
                )?;
            }
            for (name, _) in &playable {
                if let Some(pool) = &self.slots.trace_slots[*name].voice_pool {
                    *counts.entry(pool.clone()).or_default() += 1;
                }
            }
            let policy = self.slots.voice_policy.filter(|_| {
                !playable.is_empty() && matches!(kind, Trigger::Start | Trigger::Control)
            });
            let mut batch = Admission::trace_batch(
                tick,
                ordinal,
                onset.part.clone(),
                onset.key,
                chokes,
                playable.len() as u64,
                policy,
            )
            .with_pools(counts, &self.slots.voice_pools, &self.pool_by_template);
            if kind == Trigger::Start && !self.slots.note_voice_pools.is_empty() {
                batch = batch.with_note_admission(NoteAdmission {
                    velocity: onset.velocity,
                    velocities: self
                        .triggers
                        .iter()
                        .filter(|t| &t.part == onset.part)
                        .map(|t| (t.trigger_id.clone(), t.velocity))
                        .collect(),
                    incoming: playable.iter().map(|(name, _)| (*name).clone()).collect(),
                    pools: self.slots.note_voice_pools.clone(),
                });
            }
            for retirement in batch.retirements_for(&self.voices)? {
                self.retire_voice(at, retirement);
            }
        }
        for (name, window) in playable {
            let slot = &self.slots.trace_slots[name];
            let (pitch, velocity) = match (kind, slot.control_start) {
                (Trigger::Control, Some((pitch, velocity))) => (Some(pitch), velocity),
                _ => (onset.pitch_hz, onset.velocity),
            };
            let voice_id = Identifier::new(format!("voice-{}", self.next_voice))?;
            self.next_voice = self
                .next_voice
                .checked_add(1)
                .ok_or(Error::ArithmeticRange)?;
            let values = voice_start::prepare_values(
                self.seed,
                &voice_id,
                pitch,
                0.0,
                matches!(
                    &slot.source,
                    PreparedSource::Generated(GeneratedSource::Noise { .. })
                ),
            )?;
            let draw = DrawEvent {
                seed: self.seed,
                part: onset.part.clone(),
                trigger_id: onset.trigger_id.cloned(),
                tick: event.tick,
                ordinal: event.ordinal,
            };
            let identity = onset
                .trigger_id
                .and_then(|_| self.slots.take_id(name))
                .unwrap_or(name);
            let source = match &slot.source {
                PreparedSource::File {
                    slice,
                    slice_start,
                    alignment_frames,
                    ..
                } => VoiceSource::File {
                    slice,
                    start_frame: slice_start
                        .checked_add(*alignment_frames)
                        .ok_or(Error::ArithmeticRange)?,
                    alignment_frames: *alignment_frames,
                    window,
                },
                PreparedSource::Generated(source) => VoiceSource::Generated { source },
            };
            self.push_at(
                at,
                Action::VoiceStart {
                    voice_id: voice_id.clone(),
                    part: onset.part.clone(),
                    trigger_id: onset.trigger_id.cloned(),
                    template: name.clone(),
                    key: onset.key,
                    velocity,
                    pitch_hz: values.pitch_hz,
                    source,
                    channels: slot
                        .channels
                        .as_deref()
                        .map_err(|error| Error::Invalid(error.clone()))?,
                    settings: &self.slots.settings()[name].settings,
                    variation: slot.variation.resolve(&draw, identity)?,
                    envelfo_key: values.envelfo_key,
                    noise_key: values.noise_key,
                    oscillator_phase_cycles: slot
                        .random_phase
                        .then(|| voice_start::oscillator_phase(self.seed, &voice_id)),
                },
            );
            if let (true, Trigger::Start, Some(key)) = (
                self.slots.logical_release_checks_callback_attacks,
                kind,
                onset.key,
            ) {
                self.callback_attacks.insert(
                    voice_id.clone(),
                    CallbackAttack {
                        part: onset.part.clone(),
                        key,
                        velocity,
                    },
                );
            }
            self.voices.push(ActiveVoice {
                voice_id,
                part: onset.part.clone(),
                trigger_id: onset.trigger_id.cloned(),
                template: name.clone(),
                key: onset.key,
                template_trigger: kind,
                choke_group: slot.choke_group.clone(),
            });
        }
        Ok(())
    }

    fn retire_voice(&mut self, at: (i64, u64), retirement: voice_admission::Retirement) {
        self.voices
            .retain(|voice| voice.voice_id != retirement.voice_id);
        self.releasing_choke_voices
            .retain(|voice| voice.voice_id != retirement.voice_id);
        self.key_released_attacks.remove(&retirement.voice_id);
        if matches!(retirement.action, voice_admission::Action::Stop) {
            self.callback_attacks.remove(&retirement.voice_id);
        }
        self.push_at(
            at,
            Action::VoiceRetirement {
                voice_id: retirement.voice_id,
                cause: retirement.cause,
                action: retirement.action,
                fade_seconds: retirement.fade_seconds,
                release_time_constant_seconds: retirement.release_time_constant_seconds,
            },
        );
    }

    fn choke(
        &mut self,
        event: &PerformanceEvent,
        onset: &Onset<'_>,
        at: (i64, u64),
        chokes: Vec<Choke>,
        dispatch_release_layers: bool,
    ) -> Result<(), Error> {
        let batch =
            Admission::trace_batch(at.0, at.1, onset.part.clone(), onset.key, chokes, 0, None);
        let retirements = if self.releasing_choke_voices.is_empty() {
            batch.retirements_for(&self.voices)?
        } else {
            let mut candidates: Vec<_> = self
                .voices
                .iter()
                .chain(&self.releasing_choke_voices)
                .cloned()
                .collect();
            candidates.sort_by_key(|voice| voice_number(&voice.voice_id));
            batch.retirements_for(&candidates)?
        };
        for retirement in retirements {
            let Some(voice) = self
                .voices
                .iter()
                .chain(&self.releasing_choke_voices)
                .find(|v| v.voice_id == retirement.voice_id)
            else {
                // A release layer from an earlier victim may have choked this voice.
                continue;
            };
            let note = self
                .callback_attacks
                .get(&voice.voice_id)
                .filter(|_| dispatch_release_layers)
                .map(|attack| CapturedRelease {
                    key: attack.key,
                    velocity: attack.velocity,
                    pitch_hz: self
                        .triggers
                        .iter()
                        .find(|trigger| onset_voice(voice, trigger))
                        .and_then(|trigger| trigger.pitch_hz),
                });
            self.retire_voice(at, retirement);
            if let Some(note) = note {
                self.release_choked_attack(event, onset.part, &note, at)?;
            }
        }
        Ok(())
    }

    fn release_choked_attack(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        note: &CapturedRelease,
        at: (i64, u64),
    ) -> Result<(), Error> {
        let onset = || Onset {
            part,
            trigger_id: None,
            key: Some(note.key),
            velocity: note.velocity,
            pitch_hz: note.pitch_hz,
        };
        let physical =
            self.selection
                .select(event, part, Trigger::Release, Some(note.key), note.velocity)?;
        self.start_slots(event, onset(), Trigger::Release, &physical, Some(at))?;
        if self.sostenuto.get(part).is_some_and(|pedal| {
            pedal.pressed && pedal.keys.iter().any(|captured| captured.key == note.key)
        }) {
            return Ok(());
        }
        let mut logical =
            self.selection
                .select_logical_release(event, part, note.key, note.velocity, true)?;
        if logical.is_empty() {
            return Ok(());
        }
        if self.pedal_pressed(part) {
            let velocity = self
                .latest_key_velocities
                .get(part)
                .and_then(|values| values.get(&note.key))
                .copied()
                .unwrap_or(note.velocity);
            self.sustained_choke_releases
                .entry(part.clone())
                .or_default()
                .extend(logical.into_iter().map(|template| SustainedChokeRelease {
                    template,
                    note: CapturedRelease {
                        velocity,
                        ..note.clone()
                    },
                }));
        } else {
            logical.retain(|name| self.callback_release_eligible(part, name));
            self.start_slots(event, onset(), Trigger::LogicalRelease, &logical, Some(at))?;
        }
        Ok(())
    }

    fn pedal_pressed(&self, part: &Identifier) -> bool {
        self.sustain
            .get(part)
            .copied()
            .unwrap_or_else(|| self.slots.sustain_pressed())
    }

    fn key_release(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        trigger_id: &Identifier,
    ) -> Result<(), Error> {
        let plan = ReleaseEvent::KeyRelease {
            part: part.clone(),
            trigger_id: trigger_id.clone(),
            sustain_pressed: self.pedal_pressed(part),
        }
        .plan(&self.triggers)?;
        if plan.unknown_release {
            self.push(
                event,
                Action::Diagnostic {
                    code: "unknown-release",
                    message: format!("No active trigger {}", trigger_id.as_str()),
                },
            );
        }
        if let Some(index) = plan.physical_index {
            self.push(
                event,
                Action::TriggerRelease {
                    part: part.clone(),
                    trigger_id: trigger_id.clone(),
                },
            );
            self.selection.release_key(part, trigger_id);
            let trigger = &mut self.triggers[index];
            trigger.physically_released = true;
            if self.slots.release_attacks_by_key {
                self.key_released_attacks.extend(
                    self.voices
                        .iter()
                        .filter(|voice| {
                            &voice.part == part
                                && voice.key == Some(trigger.key)
                                && voice.template_trigger == Trigger::Start
                                && self
                                    .slots
                                    .playback(voice.template.as_str())
                                    .expect("active slot has playback settings")
                                    .playback
                                    .mode
                                    != PlaybackMode::OneShot
                        })
                        .map(|voice| voice.voice_id.clone()),
                );
            }
            trigger.release_velocity = self
                .latest_key_velocities
                .get(part)
                .and_then(|velocities| velocities.get(&trigger.key))
                .copied();
            let captured_key = self
                .sostenuto
                .get(part)
                .is_some_and(|pedal| pedal.keys.iter().any(|note| note.key == trigger.key));
            if self.slots.logical_release_at_note_off && !captured_key {
                let has_attack = self
                    .voices
                    .iter()
                    .any(|voice| onset_voice(voice, &self.triggers[index]));
                let trigger = &mut self.triggers[index];
                trigger.logical_release_templates = self.selection.select_logical_release(
                    event,
                    &trigger.part,
                    trigger.key,
                    trigger.release_velocity.unwrap_or(trigger.velocity),
                    has_attack || self.slots.logical_release_checks_callback_attacks,
                )?;
            }
            self.start_release_layers(event, index, Trigger::Release)?;
        }
        for index in plan.logical_indices {
            self.release_logically(event, index)?;
        }
        if self.slots.release_attacks_by_key {
            self.retire_released_attacks(event, part);
        }
        Ok(())
    }

    fn pedal_change(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        value: f64,
        threshold: f64,
    ) -> Result<(), Error> {
        let plan = ReleaseEvent::PedalChange {
            part: part.clone(),
            was_pressed: self.pedal_pressed(part),
            value,
            threshold,
        }
        .plan(&self.triggers)?;
        self.sustain.insert(
            part.clone(),
            plan.sustain_pressed
                .expect("pedal change determines its state"),
        );
        for index in plan.logical_indices {
            self.release_logically(event, index)?;
        }
        if plan.sustain_trigger == Some(Trigger::SustainRelease) {
            for release in self
                .sustained_choke_releases
                .remove(part)
                .unwrap_or_default()
            {
                if self.callback_release_eligible(part, &release.template) {
                    self.start_slots(
                        event,
                        Onset {
                            part,
                            trigger_id: None,
                            key: Some(release.note.key),
                            velocity: release.note.velocity,
                            pitch_hz: release.note.pitch_hz,
                        },
                        Trigger::LogicalRelease,
                        std::slice::from_ref(&release.template),
                        None,
                    )?;
                }
            }
            if let Some(pedal) = self.sostenuto.get_mut(part) {
                let notes = std::mem::take(&mut pedal.transferred);
                self.start_captured_releases(event, part, &notes)?;
            }
            self.retire_released_attacks(event, part);
        }
        if let Some(kind) = plan.sustain_trigger {
            let keys: BTreeSet<_> = self
                .slots
                .trace_slots
                .values()
                .filter(|slot| slot.trigger == kind)
                .filter_map(|slot| slot.event_key)
                .collect();
            for key in keys {
                self.select_and_start(
                    event,
                    Onset {
                        part,
                        trigger_id: None,
                        key: Some(key),
                        velocity: value,
                        pitch_hz: None,
                    },
                    kind,
                )?;
            }
        }
        Ok(())
    }

    fn sostenuto_change(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        pressed: bool,
    ) -> Result<(), Error> {
        let was_pressed = self
            .sostenuto
            .get(part)
            .map_or(self.slots.sostenuto_pressed, |pedal| pedal.pressed);
        if pressed == was_pressed {
            return Ok(());
        }
        let sustain_pressed = self.pedal_pressed(part);
        let pedal = self.sostenuto.entry(part.clone()).or_default();
        pedal.pressed = pressed;
        if pressed {
            pedal.attacks = self
                .voices
                .iter()
                .filter(|voice| &voice.part == part && voice.template_trigger == Trigger::Start)
                .map(|voice| voice.voice_id.clone())
                .collect();
            let keys: BTreeMap<_, _> = self
                .triggers
                .iter()
                .filter(|trigger| &trigger.part == part && !trigger.physically_released)
                .map(|trigger| {
                    (
                        trigger.key,
                        CapturedRelease {
                            key: trigger.key,
                            velocity: trigger.velocity,
                            pitch_hz: trigger.pitch_hz,
                        },
                    )
                })
                .collect();
            pedal.keys = keys.into_values().collect();
        } else {
            pedal.attacks.clear();
            let notes = std::mem::take(&mut pedal.keys);
            if sustain_pressed {
                pedal.transferred.extend(notes);
            } else {
                self.start_captured_releases(event, part, &notes)?;
                self.retire_released_attacks(event, part);
            }
        }
        Ok(())
    }

    fn start_captured_releases(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        notes: &[CapturedRelease],
    ) -> Result<(), Error> {
        for slot in self.slots.eligibility().logical_release_slots() {
            if !self.callback_release_eligible(part, &slot.name) {
                continue;
            }
            for note in notes
                .iter()
                .filter(|note| slot.mapping.note_range().contains(&note.key))
            {
                self.start_slots(
                    event,
                    Onset {
                        part,
                        trigger_id: None,
                        key: Some(note.key),
                        velocity: note.velocity,
                        pitch_hz: note.pitch_hz,
                    },
                    Trigger::LogicalRelease,
                    std::slice::from_ref(&slot.name),
                    None,
                )?;
            }
        }
        Ok(())
    }

    fn callback_release_eligible(&self, part: &Identifier, name: &Identifier) -> bool {
        let slot = &self.slots.trace_slots[name];
        slot.logical_release_without_attack
            || self.callback_attacks.values().any(|attack| {
                &attack.part == part && slot.mapping.accepts_note(attack.key, attack.velocity)
            })
    }

    fn start_release_layers(
        &mut self,
        event: &PerformanceEvent,
        index: usize,
        kind: Trigger,
    ) -> Result<(), Error> {
        let trigger = &self.triggers[index];
        let has_attack = self.voices.iter().any(|voice| onset_voice(voice, trigger));
        if kind == Trigger::LogicalRelease {
            let trigger = trigger.clone();
            let velocity = trigger.release_velocity.unwrap_or(trigger.velocity);
            let selected = if self.slots.logical_release_at_note_off {
                trigger
                    .logical_release_templates
                    .iter()
                    .filter(|name| {
                        if self.slots.logical_release_checks_callback_attacks {
                            self.callback_release_eligible(&trigger.part, name)
                        } else {
                            has_attack
                                || self.slots.trace_slots[*name].logical_release_without_attack
                        }
                    })
                    .cloned()
                    .collect()
            } else {
                self.selection.select_logical_release(
                    event,
                    &trigger.part,
                    trigger.key,
                    velocity,
                    has_attack,
                )?
            };
            let onset = Onset {
                velocity,
                ..(&trigger).into()
            };
            self.start_slots(event, onset, kind, &selected, None)?;
        } else if (self.slots.physical_release_without_attack
            && !self.selection.consumes_key(trigger.key))
            || has_attack
        {
            let trigger = trigger.clone();
            let onset = Onset {
                velocity: trigger.release_velocity.unwrap_or(trigger.velocity),
                ..(&trigger).into()
            };
            self.select_and_start(event, onset, kind)?;
        }
        Ok(())
    }

    fn release_logically(&mut self, event: &PerformanceEvent, index: usize) -> Result<(), Error> {
        self.start_release_layers(event, index, Trigger::LogicalRelease)?;
        if !self.slots.release_attacks_by_key {
            let trigger = &self.triggers[index];
            let part = trigger.part.clone();
            let trigger_id = trigger.trigger_id.clone();
            self.retire_attacks(event, &part, Some(&trigger_id));
        }
        self.triggers[index].logical_released = true;
        Ok(())
    }

    fn retire_released_attacks(&mut self, event: &PerformanceEvent, part: &Identifier) {
        if self.slots.release_attacks_by_key {
            if !self.pedal_pressed(part) {
                self.retire_attacks(event, part, None);
            }
            return;
        }
        if !self.sostenuto.contains_key(part) {
            return;
        }
        for index in 0..self.triggers.len() {
            let trigger = &self.triggers[index];
            if &trigger.part == part && trigger.physically_released {
                let trigger_id = trigger.trigger_id.clone();
                self.retire_attacks(event, part, Some(&trigger_id));
            }
        }
    }

    fn retire_attacks(
        &mut self,
        event: &PerformanceEvent,
        part: &Identifier,
        trigger_id: Option<&Identifier>,
    ) {
        let sostenuto = self.sostenuto.get(part);
        let mut retired = Vec::new();
        self.voices.retain(|voice| {
            let released = if let Some(trigger_id) = trigger_id {
                voice.trigger_id.as_ref() == Some(trigger_id)
            } else {
                self.key_released_attacks.contains(&voice.voice_id)
            };
            if &voice.part == part
                && voice.template_trigger == Trigger::Start
                && released
                && sostenuto.is_none_or(|pedal| !pedal.attacks.contains(&voice.voice_id))
                && self
                    .slots
                    .playback(voice.template.as_str())
                    .expect("active slot has playback settings")
                    .playback
                    .mode
                    != PlaybackMode::OneShot
            {
                if self.slots.release_choked_attacks && voice.choke_group.is_some() {
                    self.releasing_choke_voices.push(voice.clone());
                }
                retired.push(voice.voice_id.clone());
                false
            } else {
                true
            }
        });
        for voice_id in retired {
            self.key_released_attacks.remove(&voice_id);
            self.push(
                event,
                Action::VoiceRetirement {
                    voice_id,
                    cause: voice_admission::Cause::LogicalRelease,
                    action: voice_admission::Action::Release,
                    fade_seconds: None,
                    release_time_constant_seconds: None,
                },
            );
        }
    }
}

fn voice_number(voice_id: &Identifier) -> Option<u64> {
    voice_id.as_str().strip_prefix("voice-")?.parse().ok()
}

fn onset_voice(voice: &ActiveVoice, trigger: &ActiveTrigger) -> bool {
    voice.part == trigger.part
        && voice.trigger_id.as_ref() == Some(&trigger.trigger_id)
        && voice.template_trigger == Trigger::Start
}
