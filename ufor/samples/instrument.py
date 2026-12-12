"""Portable sample instrument selection and document references."""

from itertools import chain
from math import isfinite
from typing import Annotated, ClassVar, Literal, Self

from pydantic import (
    Field,
    SerializationInfo,
    SerializerFunctionWrapHandler,
    ValidationInfo,
    field_validator,
    model_serializer,
    model_validator,
)
from reccy.configuration import units

from .. import base, control, envelfo_contract
from ..approach import ExponentialApproach
from ..assets import AudioAsset, is_finite_audio_source
from ..audio_effects import AttachmentScope, EffectGraph
from ..base import FiniteScalar, Identifier, Model, Text, unique
from ..envelfo import Envelope
from ..events import ControlChange, LFOChange, PerformanceEvent, Trigger
from ..interface import (
    AudioBinding,
    EventType,
    InterfaceScore,
    PerformanceBinding,
)
from ..segments import Segment
from ..streams import AudioType
from ..time import Timebase
from . import enums
from .controls import ControlDeclaration
from .crossfade import ControlCrossfade, LayerCrossfade
from .loop_points import CallbackLoopControls
from .onset import Beats, OnsetGrid
from .playback import Mapping, Playback, Slice, SlotPlayback
from .processing import (
    ChannelRoute,
    ControlBinding,
    EventBinding,
    PanLaw,
    SamplerSoundSettings,
    SoundSettings,
    spatial_bounds,
    spatial_pair_start,
)
from .selection import (
    Articulations,
    Choke,
    ControlCondition,
    ControlTrigger,
    KeyCondition,
    KeyLatch,
    KeyPressureRange,
    NoteVoicePool,
    RandomRange,
    Selection,
    SequencePosition,
    Sustain,
    VoicePolicy,
    VoicePool,
)
from .source import (
    GeneratedSource,
    GranularSource,
    OscillatorPairSource,
    PartialsSource,
    PitchedGeneratedSource,
    WavetableSource,
    generated_input_channels,
    source_slices,
)
from .variation import Variation
from .window import SourceWindowControls


class _SamplerLayer(SamplerSoundSettings):
    # Sampler layers count the settings that Rust prepares after normalization.
    _count_sound_records: ClassVar[bool] = False

    @model_validator(mode='after')
    def portable_layer_records(self, info: ValidationInfo) -> Self:
        if info.context and info.context.get('portable'):
            maximum = envelfo_contract.record_limit(
                info.context.get('max_records', 10000)
            )
            _check_layer_records(self, maximum)
        return self


class SampleSettings(_SamplerLayer):
    envelope: Envelope = Envelope(
        segments=[Segment(duration=0, to=1)],
        release=[Segment(duration=0, to=0)],
    )
    playback: Playback = Playback()
    selections: list[Selection] = Field(default_factory=list)
    voice_policy: VoicePolicy | None = None
    sustain: Sustain | None = None
    sostenuto: Sustain | None = Field(default=None, exclude_if=lambda v: v is None)
    articulations: Articulations | None = None
    controls: dict[base.Identifier, ControlDeclaration] = Field(default_factory=dict)
    key_pressure_control: Identifier | None = Field(
        default=None, exclude_if=lambda v: v is None
    )

    @model_validator(mode='after')
    def instrument_values(self) -> Self:
        if self.processing.modal_bank is not None:
            raise ValueError('Modal banks belong to sampler slots or groups')
        unique((s.name for s in self.selections), 'selection ID')
        if (
            self.key_pressure_control is not None
            and self.require_control(self.key_pressure_control) != ControlDeclaration()
        ):
            raise ValueError(
                'key pressure requires a unipolar control with zero default'
            )
        for parameter in self.modulation.parameters:
            target = parameter.target
            if target.name == 'processing' or target.name.startswith(
                ('eq-', 'filter-')
            ):
                if parameter.scope != control.Scope.voice:
                    raise ValueError(
                        'Instrument processing is per voice, before mixing'
                    )
        if self.sustain is not None:
            self.sustain.validate_control(self.require_control(self.sustain.control))
        if self.sostenuto is not None:
            self.sostenuto.validate_control(
                self.require_control(self.sostenuto.control)
            )
            if (
                self.sustain is not None
                and self.sustain.control == self.sostenuto.control
            ):
                raise ValueError('sustain and sostenuto require distinct controls')
        if self.articulations is not None:
            for switch in self.articulations.controls:
                declared = self.require_control(switch.control)
                declared.validate_value(switch.minimum_value)
                declared.validate_value(switch.maximum_value)
        return self

    def require_control(self, name: str) -> ControlDeclaration:
        if name not in self.controls:
            raise ValueError(f'Unknown control: {name}')
        return self.controls[name]


class SlotGroup(_SamplerLayer):
    """One non-nested shared selection and sound-settings layer."""

    name: Identifier
    selection: Identifier | None = None


class ResolvedSlotSettings(Model):
    settings: SamplerSoundSettings
    selection: Identifier | None


class EffectSend(Model):
    bus: Identifier
    gain: FiniteScalar = Field(ge=0)


class EffectBus(Model):
    """Process the sum of slot sends from an ordered pair of output channels."""

    name: Identifier
    input_channels: list[str] = Field(min_length=2, max_length=2)
    graph: EffectGraph
    returns: list[ChannelRoute] = Field(min_length=1)

    @model_validator(mode='after')
    def stereo_graph(self) -> Self:
        unique(self.input_channels, 'effect bus input channel')
        outputs = self.graph.output_channels()
        if (
            self.graph.scope != AttachmentScope.instrument
            or len(self.graph.inputs) != 1
            or len(self.graph.inputs[0].channels) != 2
            or len(outputs) != 2
        ):
            raise ValueError(
                'Effect bus requires a stereo instrument graph with one input'
            )
        unique(((r.input, r.output) for r in self.returns), 'effect bus return route')
        if any(r.input not in outputs for r in self.returns):
            raise ValueError('Effect bus return input must name a graph output channel')
        return self


class _Slot(_SamplerLayer):
    name: Identifier
    mapping: Mapping
    channels: list[ChannelRoute] = Field(min_length=1)
    direct_gain: FiniteScalar = Field(default=1.0, ge=0, exclude_if=lambda v: v == 1.0)
    sends: list[EffectSend] = Field(default_factory=list, exclude_if=lambda v: not v)
    title: Text | None = None
    description: str | None = None
    tags: list[Text] = Field(default_factory=list)
    playback: SlotPlayback = SlotPlayback()
    group: Identifier | None = None
    selection: Identifier | Literal[False] | None = None
    sequence: SequencePosition | None = None
    random_range: RandomRange | None = None
    key_pressure: KeyPressureRange | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    take: Identifier | None = None
    microphone: Identifier | None = None
    alignment_frames: Annotated[int, units.unit_validator('frame')] = Field(
        default=0, strict=True
    )
    choke_group: Identifier | None = None
    voice_pool: Identifier | None = None
    chokes: list[Choke] = Field(default_factory=list)
    crossfades: list[LayerCrossfade] = Field(default_factory=list)
    trigger: enums.TriggerKind = enums.TriggerKind.start
    logical_release_without_attack: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    articulations: list[Identifier] = Field(default_factory=list)
    control_conditions: list[ControlCondition] = Field(default_factory=list)
    key_conditions: list[KeyCondition] = Field(default_factory=list)
    key_latch: KeyLatch | None = Field(default=None, exclude_if=lambda v: v is None)
    previous_key: base.NoteKey | None = None
    control_trigger: ControlTrigger | None = None
    variation: Variation = Variation()

    @field_validator(
        'envelope',
        mode='before',
        json_schema_input_type=Envelope | Literal[False] | None,
    )
    @classmethod
    def no_envelope(cls, value: object) -> object:
        return None if value is False else value

    @model_serializer(mode='wrap')
    def authored_settings(
        self, handler: SerializerFunctionWrapHandler, info: SerializationInfo
    ) -> dict[str, object]:
        data = super().authored_settings(handler, info)
        if self.group is not None:
            for name in (
                'processing',
                'envelope',
                'envelfos',
                'modulation',
                'bindings',
                'event_connections',
                'selection',
            ):
                if name not in self.model_fields_set:
                    data.pop(name, None)
            if 'envelope' in self.model_fields_set and self.envelope is None:
                excluded = info.exclude
                if isinstance(excluded, dict):
                    excluded = {k for k, v in excluded.items() if v is True or v is ...}
                if (info.include is None or 'envelope' in info.include) and (
                    excluded is None or 'envelope' not in excluded
                ):
                    data['envelope'] = False
        return data

    @model_validator(mode='after')
    def slot_values(self) -> Self:
        if (
            self.logical_release_without_attack
            and self.trigger != enums.TriggerKind.logical_release
        ):
            raise ValueError(
                'release without attack requires a logical release trigger'
            )
        if self.key_pressure is not None and self.trigger not in (
            enums.TriggerKind.start,
            enums.TriggerKind.release,
            enums.TriggerKind.logical_release,
        ):
            raise ValueError('key pressure requires a note trigger')
        if self.sequence is not None and self.trigger not in (
            enums.TriggerKind.start,
            enums.TriggerKind.control,
        ):
            raise ValueError('sequence position requires a note-on or control trigger')
        unique(self.tags, 'tag')
        unique(self.articulations, 'articulation reference')
        unique((c.control for c in self.control_conditions), 'control condition')
        unique(((c.key, c.pressed) for c in self.key_conditions), 'key condition')
        if self.trigger == enums.TriggerKind.control and self.control_trigger is None:
            raise ValueError('control triggers require a control_trigger declaration')
        if self.control_trigger is not None and self.trigger not in (
            enums.TriggerKind.start,
            enums.TriggerKind.control,
        ):
            raise ValueError('control_trigger requires a note-on or control trigger')
        if (
            self.control_trigger is not None
            and self.crossfades
            and (
                self.trigger == enums.TriggerKind.control
                or any(isinstance(f, ControlCrossfade) for f in self.crossfades)
            )
        ):
            raise ValueError(
                'Controller-enabled slots support only note onset crossfades'
            )
        unique((c.group for c in self.chokes), 'choke target')
        unique(((c.input, c.output) for c in self.channels), 'channel route')
        unique(
            (
                (
                    c.input,
                    getattr(c, 'scope', None),
                    getattr(c, 'control', None),
                    c.direction,
                )
                for c in self.crossfades
            ),
            'crossfade',
        )
        for name, envelfo in self.envelfos.items():
            if envelfo.scope != control.Scope.voice:
                raise ValueError(f'Slot envelfo {name} must have voice scope')
        if self.control_trigger is None:
            for fade in self.crossfades:
                bounds = None
                if fade.input == enums.CrossfadeInput.key:
                    bounds = self.mapping.lowest_key, self.mapping.highest_key
                elif fade.input == enums.CrossfadeInput.velocity:
                    bounds = (
                        self.mapping.minimum_velocity,
                        self.mapping.maximum_velocity,
                    )
                if (
                    bounds is not None
                    and not bounds[0] <= fade.start < fade.end <= bounds[1]
                ):
                    raise ValueError(
                        f'Mapping must cover the {fade.input} crossfade interval'
                    )
        if self.trigger in (
            enums.TriggerKind.sustain_press,
            enums.TriggerKind.sustain_release,
        ):
            if (
                self.mapping.event_key is None
                or not self.mapping.lowest_key
                <= self.mapping.event_key
                <= self.mapping.highest_key
            ):
                raise ValueError('Sustain slot mapping must contain event_key')
            if self.mapping.pitch_tracking:
                raise ValueError('Sustain samples require pitch_tracking=false')
        elif self.mapping.event_key is not None:
            raise ValueError('event_key is only allowed for sustain samples')
        return self


class SampleSlot(_Slot):
    slice: Identifier
    stretch_beats: Annotated[Beats, Field(gt=0)] | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    preserve_attack_frames: base.Frame = Field(default=0, exclude_if=lambda v: not v)
    onset_grid: OnsetGrid | None = Field(default=None, exclude_if=lambda v: v is None)
    source_window: SourceWindowControls | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    loop_point_controls: CallbackLoopControls | None = Field(
        default=None, exclude_if=lambda v: v is None
    )

    @model_validator(mode='after')
    def timing_compatibility(self) -> Self:
        if self.preserve_attack_frames and self.stretch_beats is None:
            raise ValueError('Preserving an attack requires stretch_beats')
        if self.onset_grid is not None and (
            self.trigger != enums.TriggerKind.start
            or self.control_trigger is not None
            or self.playback.start_delay_seconds
            or self.variation.delay_seconds
            or self.source_window is not None
        ):
            raise ValueError(
                'Onset grids require note-on playback without start delay or '
                'controller-dependent source windows'
            )
        return self


class GeneratedSampleSlot(_Slot):
    source: GeneratedSource
    random_phase: bool = Field(default=False, strict=True, exclude_if=lambda v: not v)

    @model_validator(mode='after')
    def generated_source(self) -> Self:
        if self.trigger != enums.TriggerKind.start or self.control_trigger is not None:
            raise ValueError('Generated sources require a note-on slot')
        inputs = generated_input_channels(self.source)
        if any(c.input not in inputs for c in self.channels):
            raise ValueError(
                f'Generated source routes must use inputs {", ".join(inputs)}'
            )
        playback = self.playback
        if (
            playback.direction is not None
            or playback.mode is not None
            or playback.play_count is not None
            or playback.repeat_span_frames is not None
            or playback.end_fade_seconds
            or playback.end_hold_release_time_constant_seconds is not None
            or self.alignment_frames
            or self.variation.offset_frames
        ):
            raise ValueError('Generated sources do not use file traversal or offsets')
        pitch = self.mapping.reference_pitch_hz
        if self.random_phase and not (
            isinstance(self.source, PitchedGeneratedSource)
            and self.source.phase_cycles == 0
        ):
            raise ValueError('Random phase requires a zero-phase periodic source')
        if isinstance(
            self.source, PitchedGeneratedSource | GranularSource | PartialsSource
        ) and (pitch is None or not isfinite(pitch)):
            raise ValueError(
                'Pitched generated sources require finite reference_pitch_hz'
            )
        return self


Slot = SampleSlot | GeneratedSampleSlot


def effective_settings(slot: Slot, group: SlotGroup | None) -> SamplerSoundSettings:
    """Resolve whole sound-setting categories from slot, group, then defaults."""
    values = {}
    for name in _SOUND_FIELDS:
        layer = slot if group is None or name in slot.model_fields_set else group
        if not envelfo_contract.omits_default_record(layer, name):
            values[name] = getattr(layer, name)
    return SamplerSoundSettings.model_validate(values)


def effective_selection(slot: Slot, group: SlotGroup | None) -> Identifier | None:
    if slot.selection is False:
        return None
    if slot.selection is not None:
        return slot.selection
    return group.selection if group is not None else None


class SampleInstrument(Model):
    """Sample instrument body. Slice frames belong to each referenced native asset."""

    kind: Literal['sample_instrument'] = 'sample_instrument'
    maximum_grains: int = Field(
        default=128, ge=1, le=4096, strict=True, exclude_if=lambda v: v == 128
    )
    pan_law: PanLaw = PanLaw.native
    logical_release_at_note_off: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    logical_release_checks_callback_attacks: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    suppress_delayed_release_chokes: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    release_attacks_by_key: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    release_choked_attacks: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    physical_release_without_attack: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    release_velocity_from_latest_key: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    slices: list[Slice]
    settings: SampleSettings
    effect_buses: list[EffectBus] = Field(
        default_factory=list, exclude_if=lambda v: not v
    )
    groups: list[SlotGroup] = Field(default_factory=list)
    voice_pools: list[VoicePool] = Field(default_factory=list)
    note_voice_pools: list[NoteVoicePool] = Field(
        default_factory=list, exclude_if=lambda v: not v
    )
    slots: list[Slot] = Field(min_length=1)

    @model_validator(mode='after')
    def instrument_references(self, info: ValidationInfo) -> Self:
        if (
            self.release_attacks_by_key
            and not self.logical_release_checks_callback_attacks
        ):
            raise ValueError(
                'key-based attack release requires callback attack eligibility'
            )
        if (
            self.release_choked_attacks
            and not self.logical_release_checks_callback_attacks
        ):
            raise ValueError('choke release requires callback attack eligibility')
        if (
            self.settings.sostenuto is not None
            and not self.logical_release_checks_callback_attacks
        ):
            raise ValueError('sostenuto requires callback attack eligibility')
        if (
            self.logical_release_checks_callback_attacks
            and not self.logical_release_at_note_off
        ):
            raise ValueError(
                'callback attack eligibility requires note-off release selection'
            )
        maximum = None
        if info.context and info.context.get('portable'):
            maximum = envelfo_contract.record_limit(
                info.context.get('max_records', 10000)
            )
            records = len(self.slots)
            for slot in self.slots:
                if isinstance(slot, GeneratedSampleSlot):
                    records += len(source_slices(slot.source))
                    if isinstance(slot.source, PartialsSource):
                        records += sum(
                            1 + len(p.amplitude) for p in slot.source.partials
                        )
            envelfo_contract.check_records(records, maximum)
            if self.effect_buses:
                envelfo_contract.check_records(
                    sum(1 + len(b.returns) for b in self.effect_buses)
                    + sum(len(s.sends) for s in self.slots),
                    maximum,
                )
        unique((s.name for s in self.slots), 'slot ID')
        unique((s.name for s in self.slices), 'slice ID')
        unique((g.name for g in self.groups), 'slot group ID')
        unique((p.name for p in self.voice_pools), 'voice pool ID')
        unique((p.name for p in self.note_voice_pools), 'note voice pool ID')
        unique((b.name for b in self.effect_buses), 'effect bus ID')
        bus_names = {b.name for b in self.effect_buses}
        for slot in self.slots:
            unique((s.bus for s in slot.sends), 'slot effect send')
            if any(s.bus not in bus_names for s in slot.sends):
                raise ValueError(f'Slot {slot.name}: unknown effect bus')
        unique(
            (n for p in self.note_voice_pools for n in p.templates), 'note voice slot'
        )
        start_slots = {
            s.name for s in self.slots if s.trigger == enums.TriggerKind.start
        }
        if any(
            n not in start_slots for p in self.note_voice_pools for n in p.templates
        ):
            raise ValueError('Note voice pools require note-on slots')
        slices = {s.name: s for s in self.slices}
        selections = {s.name for s in self.settings.selections}
        slot_groups = {g.name: g for g in self.groups}
        voice_pools = {p.name for p in self.voice_pools}
        choke_groups = {s.choke_group for s in self.slots if s.choke_group is not None}
        timed_choke_groups = {
            c.group
            for s in self.slots
            for c in s.chokes
            if c.release_time_constant_seconds is not None
        }
        articulations = (
            set(self.settings.articulations.ids)
            if self.settings.articulations
            else set()
        )
        sustain_keys: dict[tuple[str, enums.TriggerKind], int] = {}
        microphone_sets: dict[tuple[str, enums.TriggerKind], set[str]] = {}
        linked_takes: dict[tuple[str, enums.TriggerKind, str], list[str]] = {}
        take_modes: dict[tuple[str, enums.TriggerKind], set[bool]] = {}
        self.settings.validate_controls(
            self.settings.controls, allow_stage_controls=True
        )
        if any(
            p.target.name in ('oscillator-pair', 'wavetable', 'granular')
            for p in self.settings.modulation.parameters
        ):
            raise ValueError('Source modulation belongs to sampler slots')
        for group in self.groups:
            group.validate_controls(self.settings.controls, allow_stage_controls=True)
            if group.selection is not None and group.selection not in selections:
                raise ValueError(
                    f'Slot group {group.name}: unknown selection {group.selection}'
                )
        for slot in self.slots:
            if isinstance(slot, SampleSlot) and slot.slice not in slices:
                raise ValueError(f'Unknown slice: {slot.slice}')
            if slot.group is not None and slot.group not in slot_groups:
                raise ValueError(f'Slot {slot.name}: unknown group {slot.group}')
            if slot.voice_pool is not None and slot.voice_pool not in voice_pools:
                raise ValueError(
                    f'Slot {slot.name}: unknown voice pool {slot.voice_pool}'
                )
            group = slot_groups.get(slot.group) if slot.group is not None else None
            effective = effective_settings(slot, group)
            if isinstance(slot, GeneratedSampleSlot):
                length = None
                for name in source_slices(slot.source):
                    if name not in slices:
                        raise ValueError(f'Unknown source slice: {name}')
                    region = slices[name]
                    span = region.end_frame - region.start_frame
                    if isinstance(slot.source, WavetableSource):
                        if span < 2 or length is not None and span != length:
                            raise ValueError(
                                'Cycles must be equal and at least two frames long'
                            )
                        length = span
            for parameter in effective.modulation.parameters:
                target = parameter.target
                if target.name in ('wavetable', 'granular') and (
                    not isinstance(slot, GeneratedSampleSlot)
                    or slot.source.kind != target.name
                    or getattr(slot.source, target.parameter) != parameter.default
                ):
                    raise ValueError(
                        'Source target must match the slot source and its default'
                    )
            if any(
                p.target.name == 'oscillator-pair'
                for p in effective.modulation.parameters
            ) and not (
                isinstance(slot, GeneratedSampleSlot)
                and isinstance(slot.source, OscillatorPairSource)
            ):
                raise ValueError(
                    'Oscillator pair modulation requires an oscillator pair source'
                )
            envelope = effective.envelope or self.settings.envelope
            if envelope.stage_controls and slot.trigger != enums.TriggerKind.start:
                raise ValueError(
                    'Stage-controlled amplitude requires a note-on sampler slot'
                )
            if slot.trigger != enums.TriggerKind.start and (
                any(effective.modulation_stage_controls())
                or any(self.settings.modulation_stage_controls())
            ):
                raise ValueError(
                    'Stage-controlled modulation requires a note-on sampler slot'
                )
            end_hold = slot.playback.end_hold_release_time_constant_seconds is not None
            if end_hold or slot.choke_group in timed_choke_groups:
                release = envelope.release
                if not release or not isinstance(release[0], ExponentialApproach):
                    reason = 'Held sample end' if end_hold else 'Choke release override'
                    raise ValueError(
                        f'{reason} requires a captured exponential release'
                    )
            if maximum is not None:
                _check_layer_records(effective, maximum)
            effective.validate_controls(
                self.settings.controls, allow_stage_controls=True
            )
            if (
                effective.processing.filters
                and self.settings.processing.filters
                and effective.processing.filter_order
                != self.settings.processing.filter_order
            ):
                raise ValueError(
                    f'Slot {slot.name}: active filter chains require the same order'
                )
            for sound_settings in (self.settings, effective):
                sources = {s.name: s for s in sound_settings.modulation.sources}
                for binding in sound_settings.bindings:
                    if (
                        isinstance(binding, ControlBinding)
                        and binding.callback is not None
                        and sources[binding.name].scope == 'trigger'
                        and (
                            binding.control != self.settings.key_pressure_control
                            or slot.trigger != enums.TriggerKind.start
                        )
                    ):
                        raise ValueError(
                            'Callback key pressure requires the key pressure control '
                            'and a note-on sampler slot'
                        )
                    if isinstance(binding, EventBinding) and binding.kind == 'key':
                        if slot.control_trigger is not None:
                            raise ValueError(
                                'Control-triggered voices have no note key'
                            )
                        source = sources[binding.name]
                        if (
                            not source.minimum
                            <= slot.mapping.lowest_key
                            <= slot.mapping.highest_key
                            <= source.maximum
                        ):
                            raise ValueError(
                                'NoteKey source domain must cover the slot mapping'
                            )
            for fade in slot.crossfades:
                if isinstance(fade, ControlCrossfade):
                    declared = self.settings.require_control(fade.control)
                    declared.validate_value(fade.start)
                    declared.validate_value(fade.end)
            if any(g.scope != control.Scope.voice for g in effective.envelfos.values()):
                raise ValueError('Slot envelfos must have voice scope')
            if any(
                p.scope != control.Scope.voice for p in effective.modulation.parameters
            ):
                raise ValueError('Slot parameters must have voice scope')
            for target, neutral in (
                ('pan', 0),
                ('stereo_balance', 0),
                ('stereo_width', 1),
                ('stereo_position', 0),
            ):
                instrument_bounds = spatial_bounds(self.settings, target)
                slot_bounds = spatial_bounds(effective, target)
                low = instrument_bounds[0] - neutral + slot_bounds[0]
                high = instrument_bounds[1] - neutral + slot_bounds[1]
                if not isfinite(low) or not isfinite(high):
                    raise ValueError(
                        f'Slot {slot.name}: combined {target} must be finite'
                    )
                if self.pan_law == PanLaw.native and (low < -1 or high > 1):
                    raise ValueError(
                        f'Slot {slot.name}: combined {target} range [{low}, {high}] '
                        'exceeds [-1, 1]'
                    )
            selection = effective_selection(slot, group)
            if slot.control_trigger is not None:
                for condition in slot.control_trigger.ranges:
                    declared = self.settings.require_control(condition.control)
                    declared.validate_value(condition.minimum_value)
                    declared.validate_value(condition.maximum_value)
                if selection is not None:
                    raise ValueError(
                        'control triggers do not support alternate selections'
                    )
            if selection is not None and selection not in selections:
                raise ValueError(f'Slot {slot.name}: unknown selection {selection}')
            if slot.take is not None:
                if selection is None or slot.microphone is None:
                    raise ValueError(
                        'Linked takes require a selection and microphone identity'
                    )
                key = selection, slot.trigger
                take_modes.setdefault(key, set()).add(True)
                linked_takes.setdefault(
                    (selection, slot.trigger, slot.take), []
                ).append(slot.microphone)
            elif slot.microphone is not None or slot.alignment_frames:
                raise ValueError('microphone and alignment_frames require take')
            elif selection is not None:
                take_modes.setdefault((selection, slot.trigger), set()).add(False)
            required_articulations = set(slot.articulations)
            if slot.key_latch is not None:
                required_articulations.update(slot.key_latch.articulations)
            if missing := required_articulations - articulations:
                raise ValueError(
                    f'Slot {slot.name}: unknown articulations {sorted(missing)}'
                )
            for condition in slot.control_conditions:
                declared = self.settings.require_control(condition.control)
                declared.validate_value(condition.minimum_value)
                declared.validate_value(condition.maximum_value)
            for choke in slot.chokes:
                if choke.group not in choke_groups:
                    raise ValueError(
                        f'Slot {slot.name}: unknown choke group {choke.group}'
                    )
            if isinstance(slot, SampleSlot):
                sample_slice = slices[slot.slice]
                mode = (
                    slot.playback.mode
                    if slot.playback.mode is not None
                    else self.settings.playback.mode
                )
                direction = (
                    slot.playback.direction
                    if slot.playback.direction is not None
                    else self.settings.playback.direction
                )
                if (
                    slot.trigger
                    not in (enums.TriggerKind.start, enums.TriggerKind.control)
                ) and mode != enums.PlaybackMode.one_shot:
                    raise ValueError(
                        f'Slot {slot.name}: release/sustain triggers require one_shot'
                    )
                if (
                    slot.playback.play_count is not None
                    and mode != enums.PlaybackMode.one_shot
                    and slot.playback.repeat_span_frames is None
                ):
                    raise ValueError(f'Slot {slot.name}: play_count requires one_shot')
                repeat_span = slot.playback.repeat_span_frames
                if slot.stretch_beats is not None and (
                    slot.trigger != enums.TriggerKind.start
                    or slot.control_trigger is not None
                    or mode != enums.PlaybackMode.one_shot
                    or direction != enums.Direction.forward
                    or sample_slice.loop is not None
                    or slot.playback.play_count not in (None, 1)
                    or repeat_span is not None
                    or end_hold
                    or slot.source_window is not None
                    or slot.loop_point_controls is not None
                    or slot.alignment_frames
                    or slot.variation.offset_frames
                    or slot.preserve_attack_frames
                    >= sample_slice.end_frame - sample_slice.start_frame
                ):
                    raise ValueError(
                        'Stretch requires a forward one-shot note with a fixed '
                        'slice and audio remaining after the attack'
                    )
                if slot.source_window is not None:
                    if (
                        slot.trigger != enums.TriggerKind.start
                        or slot.playback.play_count not in (None, 1)
                        or end_hold
                        or slot.playback.end_fade_seconds
                        or slot.alignment_frames
                        or slot.variation.offset_frames
                    ):
                        raise ValueError(
                            'Source window controls require note-on slots without '
                            'repeats, end processing or other onset offsets'
                        )
                    slot.source_window.validate_slice(
                        sample_slice, self.settings.controls, direction
                    )
                if slot.loop_point_controls is not None:
                    if slot.trigger != enums.TriggerKind.start or (
                        slot.source_window is not None
                        and not slot.source_window.preserves_playback_end
                    ):
                        raise ValueError(
                            'Callback loop points require note-on slots and '
                            'an unchanged end when using a source window'
                        )
                    slot.loop_point_controls.validate_slice(
                        sample_slice, direction, self.settings.controls
                    )
                if repeat_span is not None and (
                    repeat_span >= sample_slice.end_frame - sample_slice.start_frame
                    or direction == enums.Direction.mirror
                    or sample_slice.loop is not None
                    or slot.alignment_frames
                    or slot.variation.offset_frames
                ):
                    raise ValueError(
                        'An explicit repeat span requires a shorter directional '
                        'slice span without loops or onset offsets'
                    )
                if end_hold and (
                    (repeat_span is None and mode != enums.PlaybackMode.one_shot)
                    or direction == enums.Direction.mirror
                    or sample_slice.loop is not None
                    or sample_slice.end_frame - sample_slice.start_frame < 2
                ):
                    raise ValueError(
                        'Held sample end requires a non-mirrored one_shot '
                        'with at least two frames and no loop'
                    )
                if sample_slice.loop is not None:
                    if mode != enums.PlaybackMode.while_held:
                        raise ValueError(f'Slot {slot.name}: loops require while_held')
                    if (
                        direction == enums.Direction.mirror
                        and sample_slice.loop.crossfade_frames
                    ):
                        raise ValueError(
                            f'Slot {slot.name}: mirror loops cannot crossfade'
                        )
            if slot.trigger in (
                enums.TriggerKind.sustain_press,
                enums.TriggerKind.sustain_release,
            ):
                if self.settings.sustain is None:
                    raise ValueError(
                        f'Slot {slot.name}: sustain triggers require a sustain control'
                    )
                if selection is not None:
                    key = selection, slot.trigger
                    if (
                        key in sustain_keys
                        and sustain_keys[key] != slot.mapping.event_key
                    ):
                        raise ValueError(
                            f'Selection {selection}: '
                            'sustain alternatives must share event_key'
                        )
                    if slot.mapping.event_key is not None:
                        sustain_keys[key] = slot.mapping.event_key
        for key, modes in take_modes.items():
            if len(modes) > 1:
                raise ValueError(f'Selection {key[0]} mixes linked and ordinary takes')
        for (selection, trigger, take), microphones in linked_takes.items():
            unique(microphones, 'microphone identity')
            key = selection, trigger
            names = set(microphones)
            if key in microphone_sets and microphone_sets[key] != names:
                raise ValueError(
                    f'Selection {selection}: take {take} has different microphones'
                )
            microphone_sets[key] = names
        return self

    def validate_event(self, event: PerformanceEvent) -> None:
        """Check event payloads against the sampler's prepared target domains."""
        if isinstance(event, Trigger):
            for name, value in event.controls.items():
                self.settings.require_control(name).validate_value(value)
        elif isinstance(event, ControlChange):
            self.settings.require_control(event.control).validate_value(event.value)
        elif isinstance(event, LFOChange):
            target = f'envelfo-{event.name}'
            groups = {g.name: g for g in self.groups}
            if any(
                p.target.name == target and p.target.is_lfo_parameter()
                for settings in chain(
                    (self.settings,),
                    (effective_settings(s, groups.get(s.group)) for s in self.slots),
                )
                for p in settings.modulation.parameters
            ):
                raise ValueError(
                    'LFO commands cannot address a rate- or depth-modulated LFO'
                )


def resolve_slots(
    instrument: SampleInstrument,
) -> dict[Identifier, ResolvedSlotSettings]:
    """Resolve the settings and take-set selection for each authored slot."""
    groups = {g.name: g for g in instrument.groups}
    resolved: dict[Identifier, ResolvedSlotSettings] = {}
    for slot in instrument.slots:
        group = groups.get(slot.group)
        resolved[slot.name] = ResolvedSlotSettings(
            settings=effective_settings(slot, group),
            selection=effective_selection(slot, group),
        )
    return resolved


class SampleInstrumentScore(InterfaceScore):
    kind: Literal['instrument'] = 'instrument'
    description: str | None = None
    timebases: list[Timebase] = Field(min_length=1)
    assets: list[AudioAsset]
    body: SampleInstrument

    @model_validator(mode='after')
    def asset_references(self, info: ValidationInfo) -> Self:
        self._check_preparation_records(
            1 + len(self.timebases) + len(self.assets) + len(self.body.slices),
            info,
        )
        unique((t.name for t in self.timebases), 'timebase name')
        unique((a.name for a in self.assets), 'asset ID')
        clocks = {t.name for t in self.timebases}
        assets = {a.name: a for a in self.assets}
        if any(not is_finite_audio_source(a.location) for a in self.assets):
            raise ValueError('sample instruments require finite, seekable assets')
        audio = [p for p in self.outputs if isinstance(p.binding, AudioBinding)]
        performance = [
            p for p in self.inputs if isinstance(p.binding, PerformanceBinding)
        ]
        if (
            len(audio) != 1
            or len(performance) != 1
            or len(self.outputs) != 1
            or len(self.inputs) != 1
        ):
            raise ValueError(
                'sample instrument requires one audio and one performance port'
            )
        output = audio[0].stream
        if not isinstance(output, AudioType):
            raise ValueError('instrument audio must be an audio output')
        for bus in self.body.effect_buses:
            if bus.graph.owner != self.name:
                raise ValueError(
                    f'Effect bus {bus.name}: graph must be owned by the sampler'
                )
            if any(c not in output.channels for c in bus.input_channels):
                raise ValueError(f'Effect bus {bus.name}: unknown input channel')
            if any(r.output not in output.channels for r in bus.returns):
                raise ValueError(f'Effect bus {bus.name}: unknown return channel')
        events = performance[0].stream
        standard_events = {
            'trigger',
            'release',
            'control_change',
        }
        if not isinstance(events, EventType) or set(events.kinds) not in (
            standard_events,
            standard_events | {'key_pressure'},
        ):
            raise ValueError('instrument input must accept native performance events')
        if 'key_pressure' not in events.kinds:
            if any(s.key_pressure is not None for s in self.body.slots):
                raise ValueError('key pressure conditions require a key_pressure input')
            if self.body.settings.key_pressure_control is not None:
                raise ValueError('key pressure control requires a key_pressure input')
        if output.timebase not in clocks or any(
            a.audio.timebase not in clocks for a in self.assets
        ):
            raise ValueError('Unknown audio timebase')
        for sample_slice in self.body.slices:
            if sample_slice.asset not in assets:
                raise ValueError(f'Unknown slice asset: {sample_slice.asset}')
            frames = assets[sample_slice.asset].audio.frames
            if frames is None or sample_slice.end_frame > frames:
                raise ValueError('Slice exceeds native asset frames')
        slices = {s.name: s for s in self.body.slices}
        groups = {g.name: g for g in self.body.groups}
        for slot in self.body.slots:
            effective = effective_settings(slot, groups.get(slot.group))
            if isinstance(slot, GeneratedSampleSlot) and any(
                len(assets[slices[n].asset].audio.channels) != 1
                for n in source_slices(slot.source)
            ):
                raise ValueError('Generated source slices must be mono')
            channels = (
                assets[slices[slot.slice].asset].audio.channels
                if isinstance(slot, SampleSlot)
                else list(generated_input_channels(slot.source))
            )
            if any(
                c.input not in channels or c.output not in output.channels
                for c in slot.channels
            ):
                raise ValueError('Unknown channel in slot channel map')
            for target, neutral in (
                ('pan', 0),
                ('stereo_balance', 0),
                ('stereo_width', 1),
                ('stereo_position', 0),
            ):
                stereo = target != 'pan'
                layout = ['left', 'right'] if stereo else ['mono']
                active = any(
                    getattr(s.processing, target) != neutral
                    or any(
                        r.target.name == 'processing' and r.target.parameter == target
                        for r in s.modulation.routes
                    )
                    for s in (
                        self.body.settings,
                        effective,
                    )
                )
                if active:
                    stereo_output = (
                        len(output.channels) >= 2 and len(output.channels) % 2 == 0
                    )
                    if channels != layout or not stereo_output:
                        raise ValueError(
                            f'{target} requires its native layout and stereo output'
                        )
                    if (
                        spatial_pair_start(
                            output.channels,
                            slot.channels,
                            stereo=stereo,
                        )
                        is None
                    ):
                        raise ValueError(f'{target} requires the canonical channel map')
        return self


def _check_layer_records(settings: SoundSettings, maximum: int) -> None:
    data = {name: getattr(settings, name) for name in _SOUND_FIELDS}
    if envelfo_contract.omits_default_record(settings, 'processing'):
        del data['processing']
    definition = settings.modulation
    if not (definition.parameters or definition.sources or definition.routes):
        del data['modulation']
    envelfo_contract.preparation_records(data, maximum)


_SOUND_FIELDS = (
    'processing',
    'envelope',
    'envelfos',
    'modulation',
    'bindings',
    'event_connections',
)
