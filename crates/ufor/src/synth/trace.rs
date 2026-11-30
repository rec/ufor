//! Voice lifecycle preparation for a synth-family performance.

use super::{SynthInstrument, SynthVoice, VoiceSource};
use crate::control::{schedule::ScheduledEvent, tempo::TempoMap};
use crate::error::Error;
use crate::events::{
    self, ControlScope, EnvelopeCommand, EnvelopeTarget, LfoCommand, PerformanceEvent,
};
use crate::identifier::Identifier;
use crate::instrument_trace::{
    ActiveTrigger, ActiveVoice, LifecycleSnapshot, reusable_trigger_index,
};
use crate::oscillator::Oscillator;
use crate::samples::{eligibility::Trigger, routing::ChannelRoute};
use crate::voice_admission::{self, Admission};
use crate::voice_release::ReleaseEvent;
use crate::voice_start;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
pub struct SynthTrace<'a> {
    pub seed: u64,
    pub actions: Vec<TraceAction<'a>>,
    pub snapshots: [LifecycleSnapshot; 1],
}

#[derive(Debug, Serialize)]
pub struct TraceAction<'a> {
    pub tick: i64,
    pub ordinal: u64,
    #[serde(flatten)]
    pub action: Action<'a>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action<'a> {
    TriggerContext {
        part: Identifier,
        trigger_id: Identifier,
        velocity: f64,
        controls: BTreeMap<Identifier, f64>,
    },
    TriggerRelease {
        part: Identifier,
        trigger_id: Identifier,
    },
    VoiceStart {
        voice_id: Identifier,
        part: Identifier,
        trigger_id: Option<Identifier>,
        template: &'a Identifier,
        key: i64,
        pitch_hz: Option<f64>,
        #[serde(skip_serializing_if = "is_zero")]
        envelfo_key: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        noise_key: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        velocity: Option<f64>,
        oscillator: Option<&'a Oscillator>,
        channels: &'a [ChannelRoute],
        settings: &'a SynthVoice,
    },
    VoiceRetirement {
        voice_id: Identifier,
        cause: voice_admission::Cause,
        action: voice_admission::Action,
        fade_seconds: Option<f64>,
    },
    Control {
        control: Identifier,
        value: f64,
        scope: ControlScope,
        part: Option<Identifier>,
        trigger_id: Option<Identifier>,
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

/// Resolve event order, voice starts and retirements without rendering audio.
pub fn prepare<'a>(
    instrument: &'a SynthInstrument,
    events: &[PerformanceEvent],
    seed: u64,
    clock: Option<(&TempoMap, i64)>,
) -> Result<SynthTrace<'a>, Error> {
    if instrument.articulations().is_some() {
        return Err(Error::Invalid(
            "articulation preparation is unsupported".into(),
        ));
    }
    let ordered = events::prepare_performance(events, instrument.controls(), clock)?;
    let mut state = State {
        instrument,
        seed,
        actions: Vec::new(),
        voices: Vec::new(),
        triggers: Vec::new(),
        sustain: BTreeMap::new(),
        next_voice: 0,
        requires_admission: instrument.voice_policy().is_some()
            || instrument
                .voices()
                .voices()
                .iter()
                .any(|voice| !voice.template().chokes().is_empty()),
    };
    for &coordinate in &ordered {
        state.apply(coordinate, events[coordinate.index].payload.action())?;
    }
    let (tick, ordinal) = ordered
        .last()
        .map_or((0, 0), |event| (event.tick, event.ordinal));
    Ok(SynthTrace {
        seed,
        actions: state.actions,
        snapshots: [LifecycleSnapshot {
            tick,
            ordinal,
            voices: state.voices,
            triggers: state.triggers,
        }],
    })
}

struct State<'a> {
    instrument: &'a SynthInstrument,
    seed: u64,
    actions: Vec<TraceAction<'a>>,
    voices: Vec<ActiveVoice>,
    triggers: Vec<ActiveTrigger>,
    sustain: BTreeMap<Identifier, bool>,
    next_voice: u64,
    requires_admission: bool,
}

struct Onset<'a> {
    part: &'a Identifier,
    trigger_id: Option<&'a Identifier>,
    key: i64,
    velocity: f64,
    pitch_hz: Option<f64>,
}

impl<'a> From<&'a ActiveTrigger> for Onset<'a> {
    fn from(trigger: &'a ActiveTrigger) -> Self {
        Self {
            part: &trigger.part,
            trigger_id: Some(&trigger.trigger_id),
            key: trigger.key,
            velocity: trigger.velocity,
            pitch_hz: trigger.pitch_hz,
        }
    }
}

impl<'a> State<'a> {
    fn apply(&mut self, point: ScheduledEvent, event: &events::Action) -> Result<(), Error> {
        match event {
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
                let mut onset_controls: BTreeMap<_, _> = self
                    .instrument
                    .controls()
                    .iter()
                    .map(|(name, value)| (name.clone(), value.default_value()))
                    .collect();
                onset_controls.extend(controls.iter().map(|(name, value)| (name.clone(), *value)));
                self.push(
                    point,
                    Action::TriggerContext {
                        part: part.clone(),
                        trigger_id: trigger_id.clone(),
                        velocity: *velocity,
                        controls: onset_controls,
                    },
                );
                let selected = self.matching(Trigger::Start, *key, *velocity);
                let trigger = ActiveTrigger {
                    part: part.clone(),
                    trigger_id: trigger_id.clone(),
                    key: *key,
                    velocity: *velocity,
                    pitch_hz: *pitch_hz,
                    templates: selected
                        .iter()
                        .map(|voice| voice.template().name().clone())
                        .collect(),
                    physically_released: false,
                    logical_release_templates: Vec::new(),
                    release_velocity: None,
                    logical_released: false,
                };
                self.start_voices(point, (&trigger).into(), Trigger::Start, selected)?;
                self.triggers.push(trigger);
            }
            events::Action::Release { part, trigger_id } => {
                self.key_release(point, part, trigger_id)?
            }
            events::Action::KeyPressure { .. } => {}
            events::Action::ControlChange {
                control,
                value,
                scope,
                part,
                trigger_id,
            } => {
                self.push(
                    point,
                    Action::Control {
                        control: control.clone(),
                        value: *value,
                        scope: *scope,
                        part: part.clone(),
                        trigger_id: trigger_id.clone(),
                    },
                );
                let sustain = self
                    .instrument
                    .sustain()
                    .filter(|sustain| control == sustain.control());
                if let (ControlScope::Part, Some(sustain), Some(part)) = (scope, sustain, part) {
                    self.pedal_change(point, part, *value, sustain.threshold())?;
                }
            }
            events::Action::LfoChange {
                name,
                action,
                rate,
                position,
                offset,
            } => self.push(
                point,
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
                point,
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

    fn push(&mut self, point: ScheduledEvent, action: Action<'a>) {
        self.actions.push(TraceAction {
            tick: point.tick,
            ordinal: point.ordinal,
            action,
        });
    }

    fn matching(&self, kind: Trigger, key: i64, velocity: f64) -> Vec<&'a SynthVoice> {
        self.instrument
            .voices()
            .mapped_voices(kind, key, velocity)
            .collect()
    }

    fn start_voices(
        &mut self,
        point: ScheduledEvent,
        onset: Onset<'_>,
        kind: Trigger,
        selected: Vec<&'a SynthVoice>,
    ) -> Result<(), Error> {
        if selected.is_empty() {
            return Ok(());
        }
        if self.requires_admission {
            let batch = Admission::trace_batch(
                point.tick,
                point.ordinal,
                onset.part.clone(),
                Some(onset.key),
                selected
                    .iter()
                    .flat_map(|voice| voice.template().chokes().iter().cloned())
                    .collect(),
                selected.len() as u64,
                self.instrument
                    .voice_policy()
                    .copied()
                    .filter(|_| kind == Trigger::Start),
            );
            for retirement in batch.retirements_for(&self.voices)? {
                self.voices
                    .retain(|voice| voice.voice_id != retirement.voice_id);
                self.push(
                    point,
                    Action::VoiceRetirement {
                        voice_id: retirement.voice_id,
                        cause: retirement.cause,
                        action: retirement.action,
                        fade_seconds: retirement.fade_seconds,
                    },
                );
            }
        }
        for voice in selected {
            let template = voice.template();
            let voice_id = Identifier::new(format!("voice-{}", self.next_voice))?;
            self.next_voice = self
                .next_voice
                .checked_add(1)
                .ok_or(Error::ArithmeticRange)?;
            let values = voice_start::prepare_values(
                self.seed,
                &voice_id,
                onset.pitch_hz,
                template.frequency_offset_hz(),
                matches!(voice.source(), VoiceSource::Noise { .. }),
            )?;
            let oscillator = match voice.source() {
                VoiceSource::Oscillator { oscillator, .. } => Some(oscillator),
                _ => None,
            };
            self.push(
                point,
                Action::VoiceStart {
                    voice_id: voice_id.clone(),
                    part: onset.part.clone(),
                    trigger_id: onset.trigger_id.cloned(),
                    template: template.name(),
                    key: onset.key,
                    pitch_hz: values.pitch_hz,
                    envelfo_key: values.envelfo_key,
                    noise_key: values.noise_key,
                    velocity: matches!(voice.source(), VoiceSource::Yamaha { .. })
                        .then_some(onset.velocity),
                    oscillator,
                    channels: template.channels(),
                    settings: voice,
                },
            );
            self.voices.push(ActiveVoice {
                voice_id,
                part: onset.part.clone(),
                trigger_id: onset.trigger_id.cloned(),
                template: template.name().clone(),
                key: Some(onset.key),
                template_trigger: kind,
                choke_group: template.choke_group().cloned(),
            });
        }
        Ok(())
    }

    fn pedal_pressed(&self, part: &Identifier) -> bool {
        self.sustain
            .get(part)
            .copied()
            .unwrap_or_else(|| self.instrument.sustain_pressed())
    }

    fn key_release(
        &mut self,
        point: ScheduledEvent,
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
                point,
                Action::Diagnostic {
                    code: "unknown-release",
                    message: format!("No active trigger {}", trigger_id.as_str()),
                },
            );
        }
        if let Some(index) = plan.physical_index {
            self.push(
                point,
                Action::TriggerRelease {
                    part: part.clone(),
                    trigger_id: trigger_id.clone(),
                },
            );
            self.triggers[index].physically_released = true;
            self.start_release_layers(point, index, Trigger::Release)?;
        }
        for index in plan.logical_indices {
            self.release_logically(point, index)?;
        }
        Ok(())
    }

    fn pedal_change(
        &mut self,
        point: ScheduledEvent,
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
            self.release_logically(point, index)?;
        }
        if let Some(kind) = plan.sustain_trigger {
            let keys: BTreeSet<_> = self
                .instrument
                .voices()
                .voices()
                .iter()
                .filter_map(|voice| {
                    let template = voice.template();
                    template
                        .mapping()
                        .event_key()
                        .filter(|_| template.trigger() == kind)
                })
                .collect();
            for key in keys {
                self.start_voices(
                    point,
                    Onset {
                        part,
                        trigger_id: None,
                        key,
                        velocity: value,
                        pitch_hz: None,
                    },
                    kind,
                    self.matching(kind, key, value),
                )?;
            }
        }
        Ok(())
    }

    fn start_release_layers(
        &mut self,
        point: ScheduledEvent,
        index: usize,
        kind: Trigger,
    ) -> Result<(), Error> {
        let trigger = &self.triggers[index];
        if self.voices.iter().any(|voice| onset_voice(voice, trigger)) {
            let trigger = trigger.clone();
            let selected = self.matching(kind, trigger.key, trigger.velocity);
            self.start_voices(point, (&trigger).into(), kind, selected)?;
        }
        Ok(())
    }

    fn release_logically(&mut self, point: ScheduledEvent, index: usize) -> Result<(), Error> {
        self.start_release_layers(point, index, Trigger::LogicalRelease)?;
        let trigger = &mut self.triggers[index];
        let mut retired = Vec::new();
        self.voices.retain(|voice| {
            if onset_voice(voice, trigger) {
                retired.push(voice.voice_id.clone());
                false
            } else {
                true
            }
        });
        trigger.logical_released = true;
        for voice_id in retired {
            self.push(
                point,
                Action::VoiceRetirement {
                    voice_id,
                    cause: voice_admission::Cause::LogicalRelease,
                    action: voice_admission::Action::Release,
                    fade_seconds: None,
                },
            );
        }
        Ok(())
    }
}

fn onset_voice(voice: &ActiveVoice, trigger: &ActiveTrigger) -> bool {
    voice.part == trigger.part
        && voice.trigger_id.as_ref() == Some(&trigger.trigger_id)
        && voice.template_trigger == Trigger::Start
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}
