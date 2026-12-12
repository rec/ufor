//! Prepare slot predicates, inherited settings and playback from an authored sampler body.

use super::articulations::{Articulations, KeySwitch};
use super::controls::ControlDeclaration;
use super::crossfade::Crossfade;
use super::eligibility::{Eligibility, Slot, Trigger};
use super::inheritance::{Layer, ResolvedSlotSettings, resolve_layers};
use super::loop_points::CallbackLoopControls;
use super::playback::{
    Direction, Mapping, Playback, PlaybackMode, ResolvedSlotPlayback, Slice, SlotPlayback,
};
use super::processing::{Processing, SoundSettings};
use super::routing::{ChannelRoute, PanLaw, SpatialTarget};
use super::selection::{self, Mode, Selection, SlotSelection, TakeSelector};
use super::source::{GeneratedSource, PreparedSource, SlotSource};
use super::variation::Variation;
use super::window::{PreparedSourceWindow, SourceWindowControls};
use crate::envelfo::{Body, EnvelopeSegment, PreparationLimits};
use crate::modulation::Parameter;
use crate::number::Rational;
use crate::time::deserialize_signed_frame;
use crate::voice_admission::{Choke, NoteVoicePool, VoicePolicy, VoicePool};
use crate::voice_release::Sustain;
use crate::{codec, error::Error, identifier::Identifier};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};

mod references;
mod sound;
use references::TakeReferences;

/// Slot data used by sampler traces and render preparation.
#[derive(Debug)]
pub struct PreparedSlots {
    maximum_grains: usize,
    pub(super) trace_source_digest: [u8; 32],
    eligibility: Eligibility,
    settings: BTreeMap<Identifier, ResolvedSlotSettings>,
    modulated_lfos: BTreeSet<String>,
    playback: BTreeMap<String, ResolvedSlotPlayback>,
    controls: BTreeMap<Identifier, ControlDeclaration>,
    articulations: Option<Articulations>,
    sustain_pressed: bool,
    limits: PreparationLimits,
    instrument_parameters: Vec<Parameter>,
    spatial_targets: BTreeMap<Identifier, [bool; 4]>,
    selections: Vec<Selection>,
    take_ids: BTreeMap<Identifier, Identifier>,
    pub(crate) has_random_or_shuffled_selection: bool,
    pub(super) trace_slots: BTreeMap<Identifier, TraceSlot>,
    pub(super) voice_policy: Option<VoicePolicy>,
    pub(super) voice_pools: BTreeMap<Identifier, VoicePolicy>,
    pub(super) note_voice_pools: Vec<NoteVoicePool>,
    pub(super) sustain: Option<Sustain>,
    pub(super) sostenuto: Option<Sustain>,
    pub(super) sostenuto_pressed: bool,
    pub(super) key_pressure_control: Option<Identifier>,
    pub(super) processing: Processing,
    pub(super) logical_release_at_note_off: bool,
    pub(super) logical_release_checks_callback_attacks: bool,
    pub(super) suppress_delayed_release_chokes: bool,
    pub(super) release_attacks_by_key: bool,
    pub(super) release_choked_attacks: bool,
    pub(super) physical_release_without_attack: bool,
    pub(super) release_velocity_from_latest_key: bool,
}

#[derive(Debug)]
pub(super) struct TraceSlot {
    stretch: Option<SliceStretch>,
    pub(super) source: PreparedSource,
    pub(super) random_phase: bool,
    pub(super) onset_grid: Option<OnsetGrid>,
    pub(super) source_window: Option<PreparedSourceWindow>,
    loop_point_controls: Option<CallbackLoopControls>,
    // Standalone slot settings can be resolved without complete audio routes.
    pub(super) channels: Result<Vec<ChannelRoute>, String>,
    pub(super) trigger: Trigger,
    pub(super) mapping: Mapping,
    pub(super) logical_release_without_attack: bool,
    pub(super) event_key: Option<i64>,
    pub(super) control_start: Option<(f64, f64)>,
    pub(super) voice_pool: Option<Identifier>,
    pub(super) choke_group: Option<Identifier>,
    pub(super) chokes: Vec<Choke>,
    pub(super) variation: Variation,
    pub(super) processing: Processing,
}

/// Offline target duration including the native-frame attack prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceStretch {
    pub stretch_beats: Rational,
    pub preserve_attack_frames: i64,
}

impl PreparedSlots {
    pub fn stretch(&self, name: &Identifier) -> Option<SliceStretch> {
        self.trace_slots.get(name)?.stretch
    }

    /// Simultaneous grains across all notes and slots of this instrument.
    pub fn maximum_grains(&self) -> usize {
        self.maximum_grains
    }

    /// Read the slot and group declarations from a sampler body.
    ///
    /// The rest of the instrument is consumed by its respective preparation
    /// stages. Raw setting fragments preserve nested declaration order.
    pub fn from_json(text: &str, limits: PreparationLimits) -> Result<Self, Error> {
        codec::parse_value(text, codec::Format::Json)?;
        Self::decode(text, limits)
    }

    pub(crate) fn decode(text: &str, limits: PreparationLimits) -> Result<Self, Error> {
        let instrument: Declaration<'_> = decode(text)?;
        if !(1..=4096).contains(&instrument.maximum_grains) {
            return Err(invalid("maximum_grains must be in [1, 4096]"));
        }
        if instrument.release_attacks_by_key && !instrument.logical_release_checks_callback_attacks
        {
            return Err(invalid(
                "key-based attack release requires callback attack eligibility",
            ));
        }
        if instrument.release_choked_attacks && !instrument.logical_release_checks_callback_attacks
        {
            return Err(invalid(
                "choke release requires callback attack eligibility",
            ));
        }
        if instrument.logical_release_checks_callback_attacks
            && !instrument.logical_release_at_note_off
        {
            return Err(invalid(
                "callback attack eligibility requires note-off release selection",
            ));
        }
        if instrument.slots.is_empty() {
            return Err(invalid("sample instrument requires at least one slot"));
        }
        if instrument.slots.len() > limits.max_records() {
            return Err(Error::Limit("sample slot records"));
        }
        let mut slices = BTreeMap::new();
        for slice in &instrument.slices {
            if slices.insert(slice.name(), slice).is_some() {
                return Err(invalid("duplicate sample slice name"));
            }
        }
        let authored_settings: InstrumentSettings = instrument
            .settings
            .map(|raw| decode(raw.get()))
            .transpose()?
            .unwrap_or_default();
        let selections = unique_names(
            authored_settings.selections.iter().map(|item| &item.name),
            "selection",
        )?;
        let pools = unique_names(
            instrument.voice_pools.iter().map(|item| &item.name),
            "voice pool",
        )?;
        let controls = &authored_settings.controls;
        if authored_settings
            .key_pressure_control
            .as_ref()
            .is_some_and(|name| controls.get(name) != Some(&ControlDeclaration::default()))
        {
            return Err(invalid(
                "key pressure requires a unipolar control with zero default",
            ));
        }
        let common_layer: Layer = instrument
            .settings
            .map(|raw| decode(raw.get()))
            .transpose()?
            .unwrap_or_default();
        let common = sound::decode(
            &resolve_layers(common_layer.with_instrument_envelope()?, None)?,
            controls,
            limits,
        )?;
        sound::validate_common(&common)?;
        let mut modulated_lfos = BTreeSet::new();
        add_modulated_lfos(&mut modulated_lfos, &common);
        let articulations = authored_settings
            .articulations
            .as_ref()
            .map_or(&[][..], Articulations::ids);
        if let Some(declarations) = &authored_settings.articulations {
            declarations.validate_controls(controls)?;
        }
        let sustain_pressed = if let Some(sustain) = &authored_settings.sustain {
            let declaration = controls.get(sustain.control()).ok_or_else(|| {
                invalid(format!(
                    "Unknown sustain control: {}",
                    sustain.control().as_str()
                ))
            })?;
            sustain.initially_pressed(declaration)?
        } else {
            false
        };
        let sostenuto_pressed = if let Some(sostenuto) = &authored_settings.sostenuto {
            if !instrument.logical_release_checks_callback_attacks {
                return Err(invalid("sostenuto requires callback attack eligibility"));
            }
            if authored_settings
                .sustain
                .as_ref()
                .is_some_and(|sustain| sustain.control() == sostenuto.control())
            {
                return Err(invalid("sustain and sostenuto require distinct controls"));
            }
            let declaration = controls.get(sostenuto.control()).ok_or_else(|| {
                invalid(format!(
                    "Unknown sostenuto control: {}",
                    sostenuto.control().as_str()
                ))
            })?;
            sostenuto.initially_pressed(declaration)?
        } else {
            false
        };
        let mut groups = BTreeMap::new();
        for raw in instrument.groups {
            let identity: GroupIdentity = decode(raw.get())?;
            let layer: Layer = decode(raw.get())?;
            sound::decode(&resolve_layers(layer.clone(), None)?, controls, limits)?;
            if layer
                .group_selection()?
                .is_some_and(|name| !selections.contains(name))
            {
                return Err(invalid(format!(
                    "Slot group {}: unknown selection",
                    identity.name.as_str()
                )));
            }
            if groups.insert(identity.name, layer).is_some() {
                return Err(invalid("duplicate sample slot group"));
            }
        }
        let mut slots = Vec::with_capacity(instrument.slots.len());
        let mut settings = BTreeMap::new();
        let mut playback = BTreeMap::new();
        let mut spatial_targets = BTreeMap::new();
        let axes = SpatialTarget::ALL;
        let common_active = axes.map(|axis| axis.is_active(&common));
        let declarations: Vec<SlotDeclaration> = instrument
            .slots
            .iter()
            .map(|raw| decode(raw.get()))
            .collect::<Result<_, _>>()?;
        let source_records = declarations
            .iter()
            .filter_map(|s| s.source.generated.as_ref())
            .map(GeneratedSource::records)
            .sum::<usize>();
        limits.check_records(declarations.len() + source_records)?;
        unique_names(
            instrument.note_voice_pools.iter().map(|p| &p.name),
            "note voice pool",
        )?;
        let note_slots = unique_names(
            instrument
                .note_voice_pools
                .iter()
                .flat_map(|p| &p.templates),
            "note voice slot",
        )?;
        let start_slots: BTreeSet<_> = declarations
            .iter()
            .filter(|s| s.predicate.trigger == Trigger::Start)
            .map(|s| &s.predicate.name)
            .collect();
        if instrument
            .note_voice_pools
            .iter()
            .any(|p| p.templates.is_empty())
            || !note_slots.is_subset(&start_slots)
        {
            return Err(invalid("Note voice pools require note-on slots"));
        }
        let choke_groups: BTreeSet<_> = declarations
            .iter()
            .filter_map(|slot| slot.choke_group.clone())
            .collect();
        let timed_choke_groups: BTreeSet<_> = declarations
            .iter()
            .flat_map(|slot| &slot.chokes)
            .filter(|rule| rule.release_time_constant_seconds().is_some())
            .map(|rule| rule.group().clone())
            .collect();
        let mut takes = TakeReferences::default();
        let mut take_ids = BTreeMap::new();
        let mut trace_slots = BTreeMap::new();
        for (raw, slot) in instrument.slots.into_iter().zip(declarations) {
            if slot.logical_release_without_attack
                && slot.predicate.trigger != Trigger::LogicalRelease
            {
                return Err(invalid(
                    "release without attack requires a logical release trigger",
                ));
            }
            slot.predicate
                .validate_references(controls, articulations)?;
            if slot.predicate.control_trigger.is_some()
                && !slot.crossfades.is_empty()
                && (slot.predicate.trigger == Trigger::Control
                    || slot
                        .crossfades
                        .iter()
                        .any(|fade| fade.control_route().is_some()))
            {
                return Err(invalid(
                    "Controller-enabled slots support only note onset crossfades",
                ));
            }
            Crossfade::validate_slot(
                &slot.crossfades,
                slot.predicate
                    .control_trigger
                    .is_none()
                    .then_some(&slot.predicate.mapping),
                controls,
            )?;
            if slot
                .voice_pool
                .as_ref()
                .is_some_and(|pool| !pools.contains(pool))
            {
                return Err(invalid(format!(
                    "Slot {}: unknown voice pool",
                    slot.predicate.name.as_str()
                )));
            }
            let chokes = unique_names(slot.chokes.iter().map(Choke::group), "choke target")?;
            if chokes.iter().any(|group| !choke_groups.contains(*group)) {
                return Err(invalid(format!(
                    "Slot {}: unknown choke group",
                    slot.predicate.name.as_str()
                )));
            }
            let (source, traversal, source_window) =
                slot.prepare_source(&slices, authored_settings.playback, controls)?;
            let end_hold = traversal.end_hold_release_time_constant_seconds.is_some();
            let group = slot
                .group
                .as_ref()
                .map(|name| {
                    groups.get(name).ok_or_else(|| {
                        invalid(format!(
                            "Slot {}: unknown group {}",
                            slot.predicate.name.as_str(),
                            name.as_str()
                        ))
                    })
                })
                .transpose()?;
            let resolved = resolve_layers(decode(raw.get())?, group)?;
            let effective = sound::decode(&resolved, controls, limits)?;
            for parameter in effective.modulation().parameters() {
                let target = parameter.target();
                let name = target.name().as_str();
                if matches!(name, "wavetable" | "granular")
                    && slot
                        .source
                        .generated
                        .as_ref()
                        .and_then(|s| s.parameter_default(name, target.parameter().as_str()))
                        != Some(parameter.default_value())
                {
                    return Err(invalid("source target must match slot source and default"));
                }
            }
            if effective
                .modulation()
                .parameters()
                .iter()
                .any(|p| p.target().name().as_str() == "oscillator-pair")
                && !matches!(
                    &source,
                    PreparedSource::Generated(GeneratedSource::OscillatorPair { .. })
                )
            {
                return Err(invalid(
                    "Oscillator pair modulation requires an oscillator pair source",
                ));
            }
            if end_hold
                || slot
                    .choke_group
                    .as_ref()
                    .is_some_and(|group| timed_choke_groups.contains(group))
            {
                let envelope = effective.envelope().or_else(|| common.envelope());
                if !matches!(envelope.map(|generator| generator.body()), Some(Body::Envelope(body)) if matches!(body.release().first(), Some(EnvelopeSegment::Approach(_))))
                {
                    return Err(invalid(if end_hold {
                        "Held sample end requires a captured exponential release"
                    } else {
                        "Choke release override requires a captured exponential release"
                    }));
                }
            }
            add_modulated_lfos(&mut modulated_lfos, &effective);
            sound::validate_layers(
                &common,
                &effective,
                &slot.predicate,
                instrument.pan_law,
                authored_settings.key_pressure_control.as_ref(),
            )?;
            let active = std::array::from_fn(|i| common_active[i] || axes[i].is_active(&effective));
            if active.into_iter().any(|enabled| enabled) {
                spatial_targets.insert(slot.predicate.name.clone(), active);
            }
            if resolved
                .selection
                .as_ref()
                .is_some_and(|name| !selections.contains(name))
            {
                return Err(invalid(format!(
                    "Slot {}: unknown selection",
                    slot.predicate.name.as_str()
                )));
            }
            if slot.predicate.trigger.is_sustain() && authored_settings.sustain.is_none() {
                return Err(invalid("sustain triggers require a sustain control"));
            }
            takes.add(&slot, resolved.selection.as_ref())?;
            if let Some(take) = slot.take {
                take_ids.insert(slot.predicate.name.clone(), take);
            }
            let channels: Result<Vec<ChannelRoute>, _> = slot.channels.map_or_else(
                || Ok(Vec::new()),
                |routes| serde_json::from_str(routes.get()).map_err(|error| error.to_string()),
            );
            if let PreparedSource::Generated(generator) = &source {
                let inputs = generator.input_channels();
                if channels.as_ref().is_ok_and(|routes| {
                    routes
                        .iter()
                        .any(|route| !inputs.contains(&route.input.as_str()))
                }) {
                    return Err(invalid(format!(
                        "Generated source routes must use inputs {}",
                        inputs.join(", ")
                    )));
                }
            }
            trace_slots.insert(
                slot.predicate.name.clone(),
                TraceSlot {
                    stretch: slot.stretch_beats.map(|stretch_beats| SliceStretch {
                        stretch_beats,
                        preserve_attack_frames: slot.preserve_attack_frames,
                    }),
                    source,
                    random_phase: slot.random_phase,
                    onset_grid: slot.onset_grid,
                    source_window,
                    loop_point_controls: slot.loop_point_controls,
                    channels,
                    trigger: slot.predicate.trigger,
                    mapping: slot.predicate.mapping.clone(),
                    logical_release_without_attack: slot.logical_release_without_attack,
                    event_key: slot.predicate.mapping.event_key(),
                    control_start: slot
                        .predicate
                        .control_trigger
                        .as_ref()
                        .map(|control| (control.pitch_hz, control.velocity)),
                    voice_pool: slot.voice_pool,
                    choke_group: slot.choke_group,
                    chokes: slot.chokes,
                    variation: slot.variation,
                    processing: effective.processing().clone(),
                },
            );
            settings.insert(slot.predicate.name.clone(), resolved);
            playback.insert(slot.predicate.name.as_str().to_owned(), traversal);
            slots.push(slot.predicate);
        }
        takes.validate_microphones()?;
        Ok(Self {
            maximum_grains: instrument.maximum_grains,
            trace_source_digest: <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()).into(),
            eligibility: Eligibility::prepare(slots)?,
            settings,
            modulated_lfos,
            playback,
            controls: authored_settings.controls,
            articulations: authored_settings.articulations,
            sustain_pressed,
            limits,
            instrument_parameters: common.modulation().parameters().to_vec(),
            spatial_targets,
            take_ids,
            has_random_or_shuffled_selection: authored_settings
                .selections
                .iter()
                .any(|selection| matches!(selection.mode, Mode::Random | Mode::Shuffle)),
            selections: authored_settings.selections,
            trace_slots,
            voice_policy: authored_settings.voice_policy,
            voice_pools: instrument
                .voice_pools
                .into_iter()
                .map(|pool| (pool.name, pool.policy))
                .collect(),
            sustain: authored_settings.sustain,
            sostenuto: authored_settings.sostenuto,
            sostenuto_pressed,
            key_pressure_control: authored_settings.key_pressure_control,
            note_voice_pools: instrument.note_voice_pools,
            processing: common.processing().clone(),
            logical_release_at_note_off: instrument.logical_release_at_note_off,
            logical_release_checks_callback_attacks: instrument
                .logical_release_checks_callback_attacks,
            suppress_delayed_release_chokes: instrument.suppress_delayed_release_chokes,
            release_attacks_by_key: instrument.release_attacks_by_key,
            release_choked_attacks: instrument.release_choked_attacks,
            physical_release_without_attack: instrument.physical_release_without_attack,
            release_velocity_from_latest_key: instrument.release_velocity_from_latest_key,
        })
    }

    pub(super) fn spatial_targets(&self, slot: &Identifier) -> impl Iterator<Item = SpatialTarget> {
        let active = self.spatial_targets.get(slot).copied().unwrap_or_default();
        SpatialTarget::ALL
            .into_iter()
            .zip(active)
            .filter_map(|(axis, active)| active.then_some(axis))
    }

    pub fn eligibility(&self) -> &Eligibility {
        &self.eligibility
    }

    /// Resolve the file or generated source selected by a named slot.
    pub fn source(&self, name: &Identifier) -> Option<&PreparedSource> {
        self.trace_slots.get(name).map(|slot| &slot.source)
    }

    pub fn settings(&self) -> &BTreeMap<Identifier, ResolvedSlotSettings> {
        &self.settings
    }

    /// Whether a named LFO uses frame-driven rate or depth in any prepared layer.
    pub fn is_modulated_lfo(&self, name: &Identifier) -> bool {
        self.modulated_lfos.contains(name.as_str())
    }

    pub(crate) fn instrument_parameters(&self) -> &[Parameter] {
        &self.instrument_parameters
    }

    pub fn playback(&self, slot: &str) -> Option<ResolvedSlotPlayback> {
        self.playback.get(slot).copied()
    }

    /// Fetch the validated callback loop declaration for a file slot.
    pub fn loop_point_controls(&self, slot: &Identifier) -> Option<&CallbackLoopControls> {
        self.trace_slots.get(slot)?.loop_point_controls.as_ref()
    }

    pub fn controls(&self) -> &BTreeMap<Identifier, ControlDeclaration> {
        &self.controls
    }

    pub fn sustain_pressed(&self) -> bool {
        self.sustain_pressed
    }

    pub(super) fn take_selector(&self, seed: u64) -> Result<TakeSelector, Error> {
        TakeSelector::prepare(
            selection::Definition {
                selections: self.selections.clone(),
                slots: self
                    .settings
                    .iter()
                    .map(|(name, settings)| SlotSelection {
                        name: name.clone(),
                        selection: settings.selection.clone(),
                        take: self.take_ids.get(name).cloned(),
                    })
                    .collect(),
            },
            seed,
        )
    }

    pub(super) fn take_id(&self, slot: &Identifier) -> Option<&Identifier> {
        self.take_ids.get(slot)
    }

    pub(super) fn default_articulation(&self) -> Option<&Identifier> {
        self.articulations
            .as_ref()
            .and_then(Articulations::default_articulation)
    }

    pub fn latched_keys(&self) -> Result<&[KeySwitch], Error> {
        self.articulations
            .as_ref()
            .map_or(Ok(&[]), |articulations| {
                articulations.check_records(self.limits)?;
                articulations.latched_keys()
            })
    }
}

fn add_modulated_lfos(names: &mut BTreeSet<String>, sound: &SoundSettings) {
    names.extend(
        sound
            .modulation()
            .parameters()
            .iter()
            .filter_map(|p| p.target().lfo_name().map(str::to_owned)),
    );
}

fn default_grains() -> usize {
    128
}

#[derive(Deserialize)]
struct Declaration<'a> {
    #[serde(default = "default_grains")]
    maximum_grains: usize,
    #[serde(default, rename = "kind")]
    _kind: Kind,
    #[serde(default)]
    pan_law: PanLaw,
    #[serde(default)]
    logical_release_at_note_off: bool,
    #[serde(default)]
    logical_release_checks_callback_attacks: bool,
    #[serde(default)]
    suppress_delayed_release_chokes: bool,
    #[serde(default)]
    release_attacks_by_key: bool,
    #[serde(default)]
    release_choked_attacks: bool,
    #[serde(default)]
    physical_release_without_attack: bool,
    #[serde(default)]
    release_velocity_from_latest_key: bool,
    slices: Vec<Slice>,
    #[serde(default, borrow)]
    settings: Option<&'a RawValue>,
    #[serde(default)]
    voice_pools: Vec<VoicePool>,
    #[serde(default)]
    note_voice_pools: Vec<NoteVoicePool>,
    #[serde(default, borrow)]
    groups: Vec<&'a RawValue>,
    #[serde(borrow)]
    slots: Vec<&'a RawValue>,
}

#[derive(Default, Deserialize)]
struct InstrumentSettings {
    #[serde(default)]
    playback: Playback,
    #[serde(default)]
    selections: Vec<Selection>,
    #[serde(default)]
    controls: BTreeMap<Identifier, ControlDeclaration>,
    articulations: Option<Articulations>,
    sustain: Option<Sustain>,
    sostenuto: Option<Sustain>,
    key_pressure_control: Option<Identifier>,
    voice_policy: Option<VoicePolicy>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    #[default]
    SampleInstrument,
}

#[derive(Deserialize)]
struct GroupIdentity {
    name: Identifier,
}

#[derive(Deserialize)]
struct SlotDeclaration {
    #[serde(default, deserialize_with = "crate::control::tempo::optional_beats")]
    stretch_beats: Option<Rational>,
    #[serde(default, deserialize_with = "crate::time::deserialize_frame")]
    preserve_attack_frames: i64,
    #[serde(flatten)]
    source: SlotSource,
    #[serde(default)]
    random_phase: bool,
    onset_grid: Option<OnsetGrid>,
    source_window: Option<SourceWindowControls>,
    loop_point_controls: Option<CallbackLoopControls>,
    group: Option<Identifier>,
    #[serde(default)]
    playback: SlotPlayback,
    voice_pool: Option<Identifier>,
    choke_group: Option<Identifier>,
    #[serde(default)]
    logical_release_without_attack: bool,
    #[serde(default)]
    chokes: Vec<Choke>,
    #[serde(default)]
    crossfades: Vec<Crossfade>,
    take: Option<Identifier>,
    microphone: Option<Identifier>,
    #[serde(default, deserialize_with = "deserialize_signed_frame")]
    alignment_frames: i64,
    channels: Option<Box<RawValue>>,
    #[serde(default)]
    variation: Variation,
    #[serde(flatten)]
    predicate: Slot,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OnsetGrid {
    #[serde(deserialize_with = "crate::control::tempo::beats")]
    pub(super) period_beats: Rational,
    #[serde(
        default = "zero_beats",
        deserialize_with = "crate::control::tempo::beats"
    )]
    pub(super) offset_beats: Rational,
}

fn zero_beats() -> Rational {
    0.into()
}

impl SlotDeclaration {
    fn prepare_source(
        &self,
        slices: &BTreeMap<&Identifier, &Slice>,
        defaults: Playback,
        controls: &BTreeMap<Identifier, ControlDeclaration>,
    ) -> Result<
        (
            PreparedSource,
            ResolvedSlotPlayback,
            Option<PreparedSourceWindow>,
        ),
        Error,
    > {
        if self.preserve_attack_frames != 0 && self.stretch_beats.is_none() {
            return Err(invalid("Preserving an attack requires stretch_beats"));
        }
        let Some(slice_name) = self.source.file_slice()? else {
            if self.stretch_beats.is_some() {
                return Err(invalid("Stretch requires a file slice"));
            }
            let generated = self
                .source
                .generated
                .as_ref()
                .expect("validated generated slot");
            if self.random_phase && generated.phase_cycles() != Some(0.0) {
                return Err(invalid(
                    "Random phase requires a zero-phase periodic source",
                ));
            }
            if self.onset_grid.is_some() {
                return Err(invalid("Onset grids require file-backed sampler slots"));
            }
            if self.predicate.trigger != Trigger::Start || self.predicate.control_trigger.is_some()
            {
                return Err(invalid("Generated sources require a note-on slot"));
            }
            if self.loop_point_controls.is_some() {
                return Err(invalid(
                    "Callback loop points require file-backed sampler slots",
                ));
            }
            if self.alignment_frames != 0
                || self.variation.offset_frames != 0
                || self.source_window.is_some()
            {
                return Err(invalid(
                    "Generated sources do not use file traversal or offsets",
                ));
            }
            let mut length = None;
            for name in generated.source_slices() {
                let region = slices
                    .get(name)
                    .ok_or_else(|| invalid("unknown generated source slice"))?;
                let span = region.end_frame() - region.start_frame();
                if matches!(generated, GeneratedSource::Wavetable { .. })
                    && (span < 2 || length.is_some_and(|v| v != span))
                {
                    return Err(invalid(
                        "wavetable cycles require equal lengths of at least two frames",
                    ));
                }
                length = Some(span);
            }
            if !matches!(
                generated,
                GeneratedSource::Noise { .. } | GeneratedSource::Silence {}
            ) && self
                .predicate
                .mapping
                .reference_pitch_hz()
                .is_none_or(|hz| !hz.is_finite())
            {
                return Err(invalid(
                    "Pitched generated sources require finite reference_pitch_hz",
                ));
            }
            return Ok((
                PreparedSource::Generated(generated.clone()),
                self.playback.resolve_generated()?,
                None,
            ));
        };
        if self.random_phase {
            return Err(invalid("Random phase requires a generated sampler slot"));
        }
        let slice = slices
            .get(slice_name)
            .ok_or_else(|| invalid(format!("Unknown slice: {}", slice_name.as_str())))?;
        let traversal = self.playback.resolve(defaults)?;
        if self.stretch_beats.is_some_and(|duration| {
            duration <= 0.into()
                || self.predicate.trigger != Trigger::Start
                || self.predicate.control_trigger.is_some()
                || traversal.playback.mode != PlaybackMode::OneShot
                || traversal.playback.direction != Direction::Forward
                || slice.loop_settings().is_some()
                || traversal.additional_plays != 0
                || traversal.repeat_span_frames.is_some()
                || traversal.end_hold_release_time_constant_seconds.is_some()
                || self.source_window.is_some()
                || self.loop_point_controls.is_some()
                || self.alignment_frames != 0
                || self.variation.offset_frames != 0
                || self.preserve_attack_frames >= slice.end_frame() - slice.start_frame()
        }) {
            return Err(invalid(
                "Stretch requires a positive duration and forward one-shot note with a fixed slice and audio remaining after the attack",
            ));
        }
        if let Some(loop_points) = &self.loop_point_controls {
            if self.predicate.trigger != Trigger::Start
                || self
                    .source_window
                    .as_ref()
                    .is_some_and(|window| !window.preserves_playback_end())
            {
                return Err(invalid(
                    "Callback loop points require note-on slots and an unchanged end when using a source window",
                ));
            }
            loop_points.validate_slice(slice, traversal.playback.direction, controls)?;
        }
        if let Some(grid) = self.onset_grid {
            if grid.period_beats <= 0.into() || grid.offset_beats < 0.into() {
                return Err(invalid(
                    "Onset grid period must be positive and offset nonnegative",
                ));
            }
            if self.predicate.trigger != Trigger::Start
                || self.predicate.control_trigger.is_some()
                || self.playback.start_delay != 0.into()
                || self.variation.delay_seconds != 0.0
                || self.source_window.is_some()
            {
                return Err(invalid(
                    "Onset grids require note-on playback without start delay or \
                    controller-dependent source windows",
                ));
            }
        }
        let window = if let Some(window) = &self.source_window {
            if self.predicate.trigger != Trigger::Start
                || traversal.additional_plays != 0
                || traversal.end_hold_release_time_constant_seconds.is_some()
                || traversal.end_fade_seconds != 0.0
                || self.alignment_frames != 0
                || self.variation.offset_frames != 0
            {
                return Err(invalid(
                    "Source window controls require note-on slots without repeats, \
                    end processing or other onset offsets",
                ));
            }
            window.prepare(slice, traversal.playback.direction, controls)?
        } else {
            None
        };
        if !matches!(self.predicate.trigger, Trigger::Start | Trigger::Control)
            && traversal.playback.mode != PlaybackMode::OneShot
        {
            return Err(invalid("release/sustain slots require one_shot playback"));
        }
        if let Some(span) = traversal.repeat_span_frames {
            slice.validate_repeat_span(traversal.playback, span)?;
            if self.alignment_frames != 0 || self.variation.offset_frames != 0 {
                return Err(invalid("An explicit repeat span requires no onset offsets"));
            }
        } else {
            // Asset inventory checks that the authored slice fits the decoded asset.
            slice.validate_playback(
                traversal.playback,
                slice.end_frame(),
                traversal.additional_plays,
            )?;
            if traversal.end_hold_release_time_constant_seconds.is_some() {
                slice.validate_end_hold(traversal.playback)?;
            }
        }
        Ok((
            PreparedSource::File {
                slice: slice_name.clone(),
                asset: slice.asset().clone(),
                slice_start: slice.start_frame(),
                alignment_frames: self.alignment_frames,
            },
            traversal,
            window,
        ))
    }
}

fn unique_names<'a>(
    names: impl Iterator<Item = &'a Identifier>,
    category: &str,
) -> Result<BTreeSet<&'a Identifier>, Error> {
    let mut unique = BTreeSet::new();
    for name in names {
        if !unique.insert(name) {
            return Err(invalid(format!("duplicate {category}: {}", name.as_str())));
        }
    }
    Ok(unique)
}

fn decode<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|error| invalid(error.to_string()))
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
