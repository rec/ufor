"""Portable definitions for reusable control envelfos."""

from collections.abc import Iterable, Mapping
from enum import StrEnum, auto
from fractions import Fraction
from functools import cached_property
from graphlib import CycleError, TopologicalSorter
from math import floor, isfinite
from typing import Annotated, Literal, Self

import pydantic
from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    SerializerFunctionWrapHandler,
    field_validator,
    model_serializer,
    model_validator,
)
from reccy.configuration import units

from . import control, envelfo_contract, modulation_contract, number
from .approach import ExponentialApproach
from .base import FiniteScalar, Identifier, Model, UnitInterval, UnitScalar, unique
from .envelope import Retrigger
from .interface import ScoreReference
from .lfo import Reset
from .modulation import Unit, unit_fields, unit_number
from .oscillator import Waveform
from .score import Score
from .segments import DurationUnit, IndefiniteSegment, Segment


class ParameterReference(envelfo_contract.Definition):
    parameter: modulation_contract.Identifier


class EnvelfoParameter(envelfo_contract.Definition):
    unit: Unit
    default: UnitScalar
    minimum: UnitScalar
    maximum: UnitScalar
    description: str | None = None

    @model_validator(mode='before')
    @classmethod
    def declared_units(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if (
            info.context
            and info.context.get('portable')
            and isinstance(value, dict)
            and value.get('unit') == Unit.hz
        ):
            return value | {
                f: modulation_contract.scalar_rate(value[f])
                for f in ('minimum', 'maximum', 'default')
                if f in value
            }
        return unit_fields(value, ['minimum', 'maximum', 'default'], info)

    @model_validator(mode='after')
    def domain(self) -> Self:
        if not 0 <= self.minimum <= self.default <= self.maximum:
            raise ValueError('envelfo parameter has an invalid domain or default')
        if self.unit == Unit.hz and self.minimum == 0:
            raise ValueError('Hz envelfo parameters require a positive minimum')
        return self


class EnvelfoOrigin(envelfo_contract.Definition):
    identity: Annotated[str, pydantic.AfterValidator(envelfo_contract.text)]
    sha256: str | None = Field(default=None, pattern=r'^[0-9a-f]{64}$')


class Marker(envelfo_contract.Definition):
    name: modulation_contract.Identifier
    position: control.Rational = Field(ge=0, le=1)


class PlaybackMode(StrEnum):
    once = auto()
    loop = auto()
    ping_pong = auto()


class PositionDriver(StrEnum):
    elapsed = auto()
    transport = auto()


class EnveLFO(envelfo_contract.Definition):
    """Common clock and ownership settings for concrete control generators."""

    kind: str
    scope: control.Scope = control.Scope.voice
    clock: control.Clock = control.Clock.seconds
    position_driver: PositionDriver = PositionDriver.elapsed
    origin: EnvelfoOrigin | None = None

    @model_validator(mode='before')
    @classmethod
    def inherited_settings(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if not isinstance(value, dict):
            return value
        clock = value.get('clock', control.Clock.seconds)
        scope = value.get('scope', control.Scope.voice)
        result = dict(value)
        if value.get('kind', cls.model_fields['kind'].default) == 'lfo':
            if info.context and info.context.get('portable'):
                for field, unit in (
                    ('rate', 'per_beat' if clock == control.Clock.beats else 'hz'),
                    ('phase', 'phase'),
                    ('duty_cycle', 'ratio'),
                    ('delay', str(clock)),
                    ('fade_in', str(clock)),
                ):
                    if field in result and not (
                        field == 'rate'
                        and isinstance(result[field], (dict, ParameterReference))
                    ):
                        result[field] = modulation_contract.exact_quantity(
                            result[field], unit
                        )
            else:
                result = control.clock_fields(result, clock)
        assert isinstance(result, dict)
        if isinstance(result.get('envelfos'), dict):
            result['envelfos'] = {
                n: _inherit_child(v, clock, scope)
                for n, v in result['envelfos'].items()
            }
        if isinstance(result.get('stages'), (list, tuple)):
            stages: list[object] = []
            for stage in result['stages']:
                data = (
                    envelfo_contract.definition_data(stage)
                    if isinstance(stage, BaseModel)
                    else stage
                )
                if isinstance(data, dict) and 'envelfo' in data:
                    data = data | {
                        'envelfo': _inherit_child(data['envelfo'], clock, scope)
                    }
                stages.append(data)
            result['stages'] = stages
        return result

    @model_serializer(mode='wrap')
    def inherited_serialization(
        self, handler: SerializerFunctionWrapHandler
    ) -> dict[str, object]:
        data = handler(self)
        children = (
            data.get('envelfos', {}).values()
            if isinstance(self, Patch)
            else [s['envelfo'] for s in data.get('stages', [])]
            if isinstance(self, Stages)
            else []
        )
        for child in children:
            if child.get('kind') not in (
                'lfo',
                'envelope',
                'stages',
                'sample_hold',
                'patch',
            ):
                continue
            for field in ('clock', 'scope', 'position_driver', 'origin'):
                child.pop(field, None)
        return data

    @model_validator(mode='after')
    def generator_profile(self) -> Self:
        if type(self) is EnveLFO:
            raise ValueError(
                'EnveLFO is a shared base; instantiate a concrete generator'
            )
        if self.position_driver == PositionDriver.transport and (
            self.clock != control.Clock.beats
            or not isinstance(self, (LFO, EnveLFOReference))
            or isinstance(self, LFO)
            and (self.reset != Reset.transport or self.delay != 0 or self.fade_in != 0)
        ):
            raise ValueError(
                'transport position requires a beat-clock LFO with '
                'transport reset and no onset fade'
            )
        if isinstance(self, SampleHold) and self.scope != control.Scope.voice:
            raise ValueError('sample-and-hold requires voice scope')
        if isinstance(self, Envelope) and any(
            isinstance(s, Segment) and s.duration_unit.value != self.clock.value
            for s in [*self.segments, *self.release]
        ):
            raise ValueError('envelope segment units must match its clock')
        if isinstance(self, Stages) and any(
            isinstance(segment, Segment)
            and segment.duration_unit.value != self.clock.value
            for stage in self.stages
            if isinstance(stage.envelfo, Envelope)
            for segment in stage.envelfo.segments
        ):
            raise ValueError('stage envelope segment units must match its clock')
        if isinstance(self, Patch):
            if (
                any(isinstance(b, Latch) for b in self.envelfos.values())
                and self.scope != control.Scope.voice
            ):
                raise ValueError('latch requires voice scope')
            if (
                any(isinstance(b, Slew) for b in self.envelfos.values())
                and self.scope != control.Scope.voice
            ):
                raise ValueError('slew requires voice scope')
            if (
                any(isinstance(b, Threshold) for b in self.envelfos.values())
                and self.scope != control.Scope.voice
            ):
                raise ValueError('threshold requires voice scope')
            if (
                any(isinstance(b, SampleHold) for b in self.envelfos.values())
                and self.scope != control.Scope.voice
            ):
                raise ValueError('sample-and-hold requires voice scope')
            lfo_sources = {
                name
                for connection in self.events
                if isinstance(
                    self.envelfos.get(name := connection.source.partition('.')[0]),
                    LFO,
                )
            } | {
                source.partition('.')[0]
                for source in self.event_outputs.values()
                if isinstance(self.envelfos.get(source.partition('.')[0]), LFO)
            }
            if (self.events or lfo_sources) and self.scope != control.Scope.voice:
                raise ValueError('patch event connections require voice scope')
            if lfo_sources and self.clock != control.Clock.seconds:
                raise ValueError(
                    'patch marker connections require simple voice seconds LFOs'
                )
            for child_name in lfo_sources:
                child = self.envelfos[child_name]
                assert isinstance(child, LFO)
                if (
                    child.rate == 0
                    or child.reset != Reset.trigger
                    or child.delay
                    or child.fade_in
                ):
                    raise ValueError(
                        'patch marker connections require simple voice seconds LFOs'
                    )
            for child in self.envelfos.values():
                envelopes = (
                    [child]
                    if isinstance(child, Envelope)
                    else [
                        s.envelfo
                        for s in child.stages
                        if isinstance(s.envelfo, Envelope)
                    ]
                    if isinstance(child, Stages)
                    else []
                )
                if any(
                    isinstance(segment, Segment)
                    and segment.duration_unit.value != self.clock.value
                    for envelope in envelopes
                    for segment in [*envelope.segments, *envelope.release]
                ):
                    raise ValueError(
                        'patch envelope segment units must match its clock'
                    )
        return self


class LFO(EnveLFO):
    kind: Literal['lfo'] = 'lfo'
    shape: Waveform = Waveform.sine
    rate: ParameterReference | Annotated[control.Rational, Field(ge=0)]
    stopped_rate_hz: Annotated[control.Rational, Field(ge=0)] | None = Field(
        default=None, exclude_if=lambda value: value is None
    )
    phase: Annotated[control.Rational, units.unit_validator('turn', exact=True)] = (
        Field(default=Fraction(0), ge=0, lt=1)
    )
    duty_cycle: control.Rational = Field(default=Fraction(1, 2), ge=0, le=1)
    reset: Reset = Reset.trigger
    delay: control.Rational = Field(default=Fraction(0), ge=0)
    fade_in: control.Rational = Field(default=Fraction(0), ge=0)
    center: FiniteScalar = 0.0
    depth: FiniteScalar = Field(default=1.0, ge=0)
    markers: list[Marker] = Field(default_factory=list)

    @field_validator('stopped_rate_hz', mode='before')
    @classmethod
    def exact_stopped_rate(cls, value: object) -> Fraction | None:
        return (
            None if value is None else modulation_contract.exact_quantity(value, 'hz')
        )

    @model_validator(mode='after')
    def output_and_markers(self) -> Self:
        if self.stopped_rate_hz is not None and (
            self.position_driver != PositionDriver.transport
            or self.scope != control.Scope.voice
            or not isinstance(self.rate, Fraction)
            or self.rate <= 0
            or self.markers
        ):
            raise ValueError(
                'Stopped LFO rate requires a voice transport LFO '
                'with a fixed positive beat rate and no markers'
            )
        if not -1 <= self.center - self.depth <= self.center + self.depth <= 1:
            raise ValueError('LFO output must remain within [-1, 1]')
        if any(m.position == 1 for m in self.markers):
            raise ValueError('LFO marker positions must be less than one')
        unique((m.name for m in self.markers), 'LFO marker')
        return self


class EnvelopeStageControls(envelfo_contract.Definition):
    """Signed additions from normalized part controls to stage duration and target."""

    phase: Literal['on', 'release']
    segment_index: int = Field(strict=True, ge=0, le=number.MAX_INTEGER)
    duration_depths: dict[modulation_contract.Identifier, Fraction] = Field(
        default_factory=dict, exclude_if=lambda v: not v
    )
    target_depths: dict[modulation_contract.Identifier, FiniteScalar] = Field(
        default_factory=dict, exclude_if=lambda v: not v
    )

    @field_validator('duration_depths', mode='before')
    @classmethod
    def exact_seconds(cls, value: object) -> object:
        if not isinstance(value, dict):
            return value
        result = {}
        for name, depth in value.items():
            if isinstance(depth, Fraction):
                result[name] = number.checked_fraction(*depth.as_integer_ratio())
            else:
                duration, unit = envelfo_contract.duration_quantity(depth)
                if unit != 'seconds':
                    raise ValueError('Stage control duration depths must use seconds')
                result[name] = duration
        return result

    @pydantic.field_serializer('duration_depths')
    def seconds_text(self, value: dict[str, Fraction]) -> dict[str, str]:
        return {k: f'{v} s' for k, v in value.items()}

    @model_validator(mode='after')
    def has_depths(self) -> Self:
        if not (self.duration_depths or self.target_depths):
            raise ValueError('Stage controls require at least one control depth')
        return self


class Envelope(EnveLFO):
    kind: Literal['envelope'] = 'envelope'
    initial: FiniteScalar | Literal['current'] = 0.0
    start: Literal['activation', 'event'] = 'activation'
    segments: list[Segment | IndefiniteSegment | ExponentialApproach] = Field(
        min_length=1
    )
    release: list[Segment | IndefiniteSegment | ExponentialApproach] = Field(
        default_factory=list
    )
    polarity: control.Polarity = control.Polarity.unipolar
    hold: bool = True
    retrigger: Retrigger = Retrigger.current
    playback: PlaybackMode = PlaybackMode.once
    markers: list[Marker] = Field(default_factory=list)
    loop_start: modulation_contract.Identifier | None = None
    loop_end: modulation_contract.Identifier | None = None
    repeat_count: int | None = Field(default=None, ge=1)
    stage_controls: list[EnvelopeStageControls] = Field(
        default_factory=list, exclude_if=lambda v: not v
    )
    dynamic_stage_controls: bool = Field(
        default=False, strict=True, exclude_if=lambda v: not v
    )
    stage_control_timing: Literal['portable', 'callback'] = Field(
        default='portable', exclude_if=lambda v: v == 'portable'
    )

    @model_validator(mode='after')
    def levels_match_polarity(self) -> Self:
        approaches = [
            s
            for s in [*self.segments, *self.release]
            if isinstance(s, ExponentialApproach)
        ]
        if approaches and (
            self.markers
            or self.playback != PlaybackMode.once
            or self.clock != control.Clock.seconds
            or any(
                isinstance(s, IndefiniteSegment)
                for s in [*self.segments, *self.release]
            )
        ):
            raise ValueError(
                'captured envelopes require one-shot playback '
                'without markers or indefinite holds'
            )
        levels = [
            *(v for v in [self.initial] if isinstance(v, float)),
            *(s.to for s in [*self.segments, *self.release] if isinstance(s, Segment)),
            *(
                v
                for s in approaches
                for v in [s.asymptote, s.threshold, s.transition_to]
            ),
        ]
        if any(not -1 <= value <= 1 for value in levels):
            raise ValueError('envelope levels must be in [-1, 1]')
        if self.polarity == control.Polarity.unipolar and any(v < 0 for v in levels):
            raise ValueError('unipolar envelope levels must be in [0, 1]')
        unique((m.name for m in self.markers), 'envelope marker')
        if any(
            isinstance(s, IndefiniteSegment) for s in [*self.segments, *self.release]
        ) and (self.markers or self.playback != PlaybackMode.once):
            raise ValueError(
                'indefinite envelopes cannot use normalized markers '
                'or repeated playback'
            )
        if (self.loop_start is None) != (self.loop_end is None):
            raise ValueError('envelope loop boundaries must be named together')
        if self.loop_start is not None:
            if self.playback == PlaybackMode.once:
                raise ValueError('once envelopes cannot name loop boundaries')
            positions = {m.name: m.position for m in self.markers}
            if self.loop_start not in positions or self.loop_end not in positions:
                raise ValueError('envelope loop boundary marker is unknown')
            if positions[self.loop_start] >= positions[self.loop_end]:
                raise ValueError('envelope loop start must precede its end')
            if any(m.position > positions[self.loop_end] for m in self.markers):
                raise ValueError('envelope markers cannot follow its loop end')
        if self.repeat_count is not None and self.playback == PlaybackMode.once:
            raise ValueError('repeat count requires loop or ping-pong playback')
        return self

    @model_validator(mode='after')
    def bounded_stage_controls(self) -> Self:
        if not self.stage_controls:
            if self.dynamic_stage_controls:
                raise ValueError('Dynamic stage controls require stage control depths')
            if self.stage_control_timing == 'callback':
                raise ValueError(
                    'Callback envelope timing requires stage control depths'
                )
            return self
        if (
            self.scope != control.Scope.voice
            or self.clock != control.Clock.seconds
            or self.polarity != control.Polarity.unipolar
            or self.start != 'activation'
            or not isinstance(self.initial, float)
            or not self.hold
            or self.playback != PlaybackMode.once
            or self.markers
            or not self.release
            or any(
                not isinstance(s, Segment)
                or s.duration_unit != DurationUnit.seconds
                or type(s.to) is bool
                for s in [*self.segments, *self.release]
            )
        ):
            raise ValueError(
                'Stage controls require a finite, held, unipolar voice '
                'envelope on the seconds clock with explicit release'
            )
        if self.stage_control_timing == 'callback' and (
            self.initial != 0
            or any(
                isinstance(s, Segment)
                and (
                    s.curve != 0
                    or (s.progress_table is not None and len(s.progress_table) != 128)
                )
                for s in [*self.segments, *self.release]
            )
        ):
            raise ValueError(
                'Callback envelope timing requires a zero initial level and '
                'linear or 128-knot segments'
            )
        unique(
            ((s.phase, s.segment_index) for s in self.stage_controls), 'stage controls'
        )
        last = self.release[-1]
        assert isinstance(last, Segment)
        if last.to != 0:
            raise ValueError('Stage-controlled envelope release must end at zero')
        for depths in self.stage_controls:
            parts = self.segments if depths.phase == 'on' else self.release
            if depths.segment_index >= len(parts):
                raise ValueError('Stage control segment index is out of range')
            part = parts[depths.segment_index]
            assert isinstance(part, Segment)
            low_time = high_time = part.duration
            for name in sorted(depths.duration_depths):
                depth = depths.duration_depths[name]
                if depth < 0:
                    low_time = number.checked_add(low_time, depth)
                else:
                    high_time = number.checked_add(high_time, depth)
            if low_time < 0:
                raise ValueError('Stage controls can produce a negative duration')
            low_level = high_level = float(part.to)
            for name in sorted(depths.target_depths):
                depth = depths.target_depths[name]
                if depth < 0:
                    low_level += depth
                else:
                    high_level += depth
            if not 0 <= low_level <= high_level <= 1:
                raise ValueError('Stage controls can produce a target outside [0, 1]')
            if depths.phase == 'release' and depths.segment_index == len(parts) - 1:
                if low_level != 0 or high_level != 0:
                    raise ValueError(
                        'Stage-controlled envelope release must end at zero'
                    )
        return self


class Stage(envelfo_contract.Definition):
    name: modulation_contract.Identifier
    envelfo: Annotated[LFO | Envelope, Field(discriminator='kind')]


class EnterStage(envelfo_contract.Definition):
    kind: Literal['enter'] = 'enter'
    stage: modulation_contract.Identifier


class FinishStage(envelfo_contract.Definition):
    kind: Literal['finish'] = 'finish'


class StageTransition(envelfo_contract.Definition):
    from_stages: list[modulation_contract.Identifier] = Field(
        min_length=1, validation_alias='from', serialization_alias='from'
    )
    event: Annotated[str, pydantic.AfterValidator(envelfo_contract.text)] = Field(
        min_length=1
    )
    action: Annotated[EnterStage | FinishStage, Field(discriminator='kind')]

    model_config = ConfigDict(serialize_by_alias=True, validate_by_name=True)


class Stages(EnveLFO):
    kind: Literal['stages'] = 'stages'
    initial_stage: Identifier
    stages: list[Stage] = Field(min_length=1)
    transitions: list[StageTransition] = Field(default_factory=list)

    @model_validator(mode='after')
    def references(self) -> Self:
        names = {s.name for s in self.stages}
        unique((s.name for s in self.stages), 'stage')
        if self.initial_stage not in names:
            raise ValueError('initial stage is unknown')
        initial = next(s.envelfo for s in self.stages if s.name == self.initial_stage)
        if isinstance(initial, Envelope) and initial.initial == 'current':
            raise ValueError('initial stage cannot capture a current value')
        for stage in self.stages:
            body = stage.envelfo
            if isinstance(body, (LFO, Envelope)) and any(
                m.name == 'done' for m in body.markers
            ):
                raise ValueError('stage marker name done is reserved for completion')
            if isinstance(body, LFO) and isinstance(body.rate, ParameterReference):
                raise ValueError('stage LFO rate must be a literal')
            if isinstance(body, Envelope) and body.start == 'event':
                raise ValueError('stage envelopes start on stage entry')
            if isinstance(body, Envelope) and any(
                isinstance(s, ExponentialApproach) for s in body.segments
            ):
                raise ValueError('captured envelopes cannot be nested in Stages')
            if isinstance(body, Envelope) and (
                body.release
                or not any(
                    not isinstance(s, Segment) or s.duration > 0 for s in body.segments
                )
            ):
                raise ValueError(
                    'stage envelopes need positive duration and no release'
                )
            if isinstance(body, Envelope) and body.playback != PlaybackMode.once:
                if any(m.position in (0, 1) for m in body.markers):
                    raise ValueError('looping envelope markers must be interior')
                if any(m.name in ('turned', 'cycle') for m in body.markers):
                    raise ValueError('looping envelope marker names are reserved')
        for transition in self.transitions:
            if any(n not in names for n in transition.from_stages):
                raise ValueError('transition references an unknown source stage')
            if (
                isinstance(transition.action, EnterStage)
                and transition.action.stage not in names
            ):
                raise ValueError('transition references an unknown destination stage')
            if transition.event not in (
                'note_on',
                'note_off',
                'stage.done',
            ) and not transition.event.startswith(('cue.', 'stage.')):
                raise ValueError('transition event is unsupported')
            if transition.event.startswith('stage.'):
                port = transition.event.removeprefix('stage.')
                for name in transition.from_stages:
                    body = next(s.envelfo for s in self.stages if s.name == name)
                    ports = (
                        {m.name for m in body.markers}
                        if isinstance(body, (LFO, Envelope))
                        else set()
                    )
                    if (
                        not isinstance(body, Envelope)
                        or body.playback == PlaybackMode.once
                        or body.repeat_count is not None
                    ):
                        ports.add('done')
                    if isinstance(body, Envelope):
                        if body.playback != PlaybackMode.once:
                            ports.add('cycle')
                            if body.playback == PlaybackMode.ping_pong:
                                ports.add('turned')
                    if port not in ports:
                        raise ValueError(
                            'transition references an unknown stage marker'
                        )
        return self


def stage_event_ports(body: Stages) -> set[str]:
    ports = {'done', 'stage.done'} | {
        marker.name
        for stage in body.stages
        for marker in getattr(stage.envelfo, 'markers', [])
    }
    if any(
        isinstance(stage.envelfo, Envelope)
        and stage.envelfo.playback != PlaybackMode.once
        for stage in body.stages
    ):
        ports.add('cycle')
    if any(
        isinstance(stage.envelfo, Envelope)
        and stage.envelfo.playback == PlaybackMode.ping_pong
        for stage in body.stages
    ):
        ports.add('turned')
    return ports


class PatchEventConnection(envelfo_contract.Definition):
    source: Annotated[str, pydantic.AfterValidator(envelfo_contract.text)] = Field(
        min_length=3
    )
    target: modulation_contract.Identifier
    action: Literal['start', 'cue', 'sample', 'capture'] = 'start'
    cue: modulation_contract.Identifier | None = None
    every: int = Field(default=1, ge=1, strict=True)
    offset: int = Field(default=0, ge=0, strict=True)
    probability: UnitInterval = 1.0
    delay: Annotated[control.Rational, units.unit_validator('second', exact=True)] = (
        Field(default=Fraction(0), ge=0)
    )

    @property
    def source_endpoint(self) -> tuple[str, str]:
        """Return the source child and full local event port."""
        child, separator, port = self.source.partition('.')
        if not separator or not child or not port:
            raise ValueError('event must name child.port')
        return child, port

    @model_validator(mode='before')
    @classmethod
    def portable_delay(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if (
            info.context
            and info.context.get('portable')
            and isinstance(value, dict)
            and 'delay' in value
        ):
            return value | {
                'delay': modulation_contract.exact_quantity(value['delay'], 'seconds')
            }
        return value

    @model_validator(mode='after')
    def cue_payload(self) -> Self:
        if (self.action == 'cue') != (self.cue is not None):
            raise ValueError('only cue connections require a cue name')
        return self


class SampleHold(EnveLFO, frozen=True):
    kind: Literal['sample_hold'] = 'sample_hold'
    minimum: FiniteScalar = Field(default=-1.0, ge=-1, le=1)
    maximum: FiniteScalar = Field(default=1.0, ge=-1, le=1)

    @model_validator(mode='after')
    def output_range(self) -> Self:
        if self.minimum > self.maximum:
            raise ValueError('sample-and-hold minimum must not exceed maximum')
        return self


class Sum(envelfo_contract.Definition, frozen=True):
    kind: Literal['sum'] = 'sum'
    inputs: list[modulation_contract.Identifier] = Field(min_length=2)


class Product(envelfo_contract.Definition, frozen=True):
    kind: Literal['product'] = 'product'
    inputs: list[modulation_contract.Identifier] = Field(min_length=2)


class Affine(envelfo_contract.Definition, frozen=True):
    kind: Literal['affine'] = 'affine'
    input: modulation_contract.Identifier
    scale: FiniteScalar = 1.0
    offset: FiniteScalar = 0.0


class Latch(envelfo_contract.Definition, frozen=True):
    kind: Literal['latch'] = 'latch'
    input: modulation_contract.Identifier


class Quantize(envelfo_contract.Definition, frozen=True):
    kind: Literal['quantize'] = 'quantize'
    input: modulation_contract.Identifier
    step: FiniteScalar = Field(gt=0)
    origin: FiniteScalar = 0.0


def quantize_value(body: Quantize, value: float) -> float:
    """Round to the nearest grid point, choosing the higher point at a tie."""
    value = modulation_contract.finite(value)
    modulation_contract.finite(body.origin)
    if modulation_contract.finite(body.step) <= 0:
        raise ValueError('quantizer step must be positive')
    position = modulation_contract.finite(value - body.origin) / body.step
    if not isfinite(position):
        raise ValueError('quantizer grid coordinate is not finite')
    lower = floor(position)
    return modulation_contract.finite(
        body.origin
        + modulation_contract.finite((lower + (position - lower >= 0.5)) * body.step)
    )


class Threshold(envelfo_contract.Definition, frozen=True):
    kind: Literal['threshold'] = 'threshold'
    input: modulation_contract.Identifier
    lower: FiniteScalar
    upper: FiniteScalar

    @model_validator(mode='after')
    def hysteresis_window(self) -> Self:
        if self.lower >= self.upper:
            raise ValueError('threshold lower must be less than upper')
        return self


class Slew(envelfo_contract.Definition, frozen=True):
    kind: Literal['slew'] = 'slew'
    input: modulation_contract.Identifier
    rise: Annotated[FiniteScalar, units.unit_validator('1/second')] = Field(ge=0)
    fall: Annotated[FiniteScalar, units.unit_validator('1/second')] = Field(ge=0)
    initial: FiniteScalar | None = None

    @model_validator(mode='before')
    @classmethod
    def portable_rates(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if info.context and info.context.get('portable') and isinstance(value, dict):
            return value | {
                f: modulation_contract.scalar_rate(value[f])
                for f in ('rise', 'fall')
                if f in value
            }
        return value


class Patch(EnveLFO):
    kind: Literal['patch'] = 'patch'
    envelfos: dict[
        modulation_contract.Identifier,
        Annotated[
            LFO
            | Envelope
            | Stages
            | SampleHold
            | Sum
            | Product
            | Affine
            | Quantize
            | Latch
            | Threshold
            | Slew,
            Field(discriminator='kind'),
        ],
    ] = Field(min_length=1)
    outputs: dict[modulation_contract.Identifier, modulation_contract.Identifier] = (
        Field(min_length=1)
    )
    event_outputs: dict[
        modulation_contract.Identifier,
        Annotated[str, pydantic.AfterValidator(envelfo_contract.text)],
    ] = Field(default_factory=dict)
    events: list[PatchEventConnection] = Field(default_factory=list)

    def event_output_source(self, name: str) -> tuple[str, str]:
        """Resolve a named Patch event output to its child and full event port."""
        if name not in self.event_outputs:
            raise ValueError(f'unknown patch event output: {name}')
        child, _, port = self.event_outputs[name].partition('.')
        return child, port

    @cached_property
    def _signal_inputs(self) -> dict[str, list[str]]:
        return {
            n: b.inputs
            if isinstance(b, (Sum, Product))
            else [b.input]
            if isinstance(b, (Affine, Quantize, Latch, Threshold, Slew))
            else []
            for n, b in self.envelfos.items()
        }

    @cached_property
    def signal_order(self) -> list[str]:
        graph = self._signal_inputs
        if any(i not in graph for d in graph.values() for i in d):
            raise ValueError('patch signal input references an unknown child')
        try:
            return list(TopologicalSorter(graph).static_order())
        except CycleError:
            raise ValueError('patch signal dependencies contain a cycle') from None

    def generator_dependencies(self, outputs: Iterable[str]) -> list[str]:
        """Return literal generators needed by selected outputs and all event wiring."""
        pending = []
        for output in outputs:
            if output not in self.outputs:
                raise ValueError(f'unknown patch output: {output}')
            pending.append(self.outputs[output])
        pending.extend(self.event_output_source(n)[0] for n in self.event_outputs)
        for event in self.events:
            pending.extend((event.source_endpoint[0], event.target))
        visited: set[str] = set()
        while pending:
            name = pending.pop()
            if name not in visited:
                visited.add(name)
                pending.extend(self._signal_inputs[name])
        return [
            n
            for n, b in self.envelfos.items()
            if n in visited and isinstance(b, (LFO, Envelope, Stages, SampleHold))
        ]

    @cached_property
    def signal_ranges(self) -> dict[str, tuple[float, float]]:
        ranges: dict[str, tuple[float, float]] = {}
        for name in self.signal_order:
            body = self.envelfos[name]
            if isinstance(body, Sum):
                minimum, maximum = 0.0, 0.0
                for source in body.inputs:
                    lower, upper = ranges[source]
                    minimum += lower
                    maximum += upper
            elif isinstance(body, Product):
                minimum, maximum = 1.0, 1.0
                for source in body.inputs:
                    lower, upper = ranges[source]
                    values = [
                        minimum * lower,
                        minimum * upper,
                        maximum * lower,
                        maximum * upper,
                    ]
                    minimum, maximum = min(values), max(values)
            elif isinstance(body, Quantize):
                minimum, maximum = (quantize_value(body, v) for v in ranges[body.input])
            elif isinstance(body, Latch):
                minimum, maximum = ranges[body.input]
            elif isinstance(body, Threshold):
                minimum, maximum = 0.0, 1.0
            elif isinstance(body, Slew):
                minimum, maximum = ranges[body.input]
                if body.initial is not None:
                    minimum, maximum = (
                        min(minimum, body.initial),
                        max(maximum, body.initial),
                    )
            elif isinstance(body, Affine):
                values = [body.offset + body.scale * v for v in ranges[body.input]]
                minimum, maximum = min(values), max(values)
            else:
                minimum, maximum = (
                    (0.0, 1.0)
                    if isinstance(body, Envelope)
                    and body.polarity == control.Polarity.unipolar
                    else (-1.0, 1.0)
                )
            if not isfinite(minimum) or not isfinite(maximum):
                raise ValueError('patch signal range is not finite')
            ranges[name] = minimum, maximum
        return ranges

    @model_validator(mode='after')
    def selected_envelfos(self) -> Self:
        _ = self.signal_ranges
        if any(name not in self.envelfos for name in self.outputs.values()):
            raise ValueError('patch output references an unknown child Envelfo')
        for source in self.event_outputs.values():
            child, separator, port = source.partition('.')
            body = self.envelfos.get(child)
            if not separator or not port:
                raise ValueError('patch event output must name a child event')
            if isinstance(body, LFO):
                ports = {marker.name for marker in body.markers}
            elif isinstance(body, Stages):
                ports = stage_event_ports(body)
            elif isinstance(body, Threshold):
                ports = {'rising', 'falling'}
            else:
                ports = set()
            if port not in ports:
                raise ValueError('patch event output references an unknown child event')
        if any(
            isinstance(body, LFO) and isinstance(body.rate, ParameterReference)
            for body in self.envelfos.values()
        ):
            raise ValueError('patch LFO rates must be literals')
        if any(
            isinstance(body, Envelope) and body.initial == 'current'
            for body in self.envelfos.values()
        ):
            raise ValueError('patch envelopes need explicit initial values')
        for connection in self.events:
            source, separator, port = connection.source.partition('.')
            origin = self.envelfos.get(source)
            target = self.envelfos.get(connection.target)
            if not separator or not port:
                raise ValueError('patch event source must name a child event')
            if isinstance(origin, LFO):
                ports = {marker.name for marker in origin.markers}
            elif isinstance(origin, Stages):
                ports = stage_event_ports(origin)
            elif isinstance(origin, Threshold):
                ports = {'rising', 'falling'}
            else:
                raise ValueError('patch event source cannot emit this command')
            if port not in ports:
                raise ValueError(
                    'patch event source references an unknown '
                    + ('marker' if isinstance(origin, LFO) else 'stage event')
                )
            if connection.action == 'capture':
                if not isinstance(target, Latch):
                    raise ValueError('patch capture target must be a Latch')
            elif connection.action == 'sample':
                if not isinstance(target, SampleHold):
                    raise ValueError('patch sample target must be a SampleHold')
            elif connection.action == 'start':
                if (
                    not isinstance(target, Envelope)
                    or target.start != 'event'
                    or target.release
                    or target.playback != PlaybackMode.once
                    or target.retrigger != Retrigger.current
                ):
                    raise ValueError(
                        'patch start target must be an event-start Envelope'
                    )
            elif not isinstance(target, Stages) or not any(
                transition.event == f'cue.{connection.cue}'
                for transition in target.transitions
            ):
                raise ValueError('patch cue target has no matching stage transition')
        return self


class EnveLFOReference(EnveLFO):
    kind: Literal['reference'] = 'reference'
    score: ScoreReference
    parameters: dict[modulation_contract.Identifier, float | str] = Field(
        default_factory=dict
    )

    @pydantic.field_validator('parameters', mode='before')
    @classmethod
    def portable_overrides(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if info.context and info.context.get('portable') and isinstance(value, dict):
            return {
                n: envelfo_contract.text(v, info)
                if isinstance(v, str)
                else modulation_contract.scalar(v, info)
                for n, v in value.items()
            }
        return value

    @pydantic.field_validator('score', mode='before')
    @classmethod
    def portable_reference(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if info.context and info.context.get('portable'):
            if isinstance(value, ScoreReference):
                value = value.model_dump()
            if isinstance(value, dict):
                for field in ('path', 'selector'):
                    if isinstance(value.get(field), str):
                        envelfo_contract.text(value[field], info)
            reference = ScoreReference.model_validate(value)
            for field in (reference.path, reference.selector):
                if field is not None:
                    envelfo_contract.text(field, info)
            return reference
        return value

    @model_validator(mode='after')
    def unresolved_origin(self) -> Self:
        if self.origin is not None:
            raise ValueError('unresolved envelfos cannot claim a materialized origin')
        return self


Generator = Annotated[
    LFO | Envelope | Stages | SampleHold | Patch | EnveLFOReference,
    Field(discriminator='kind'),
]


def _inherit_child(value: object, clock: object, scope: object) -> object:
    executable = (
        isinstance(value, EnveLFO)
        or isinstance(value, dict)
        and value.get('kind') in ('lfo', 'envelope', 'stages', 'sample_hold', 'patch')
    )
    if not executable:
        return value
    fields = value.model_fields_set if isinstance(value, EnveLFO) else value.keys()
    if any(f in fields for f in ('clock', 'scope', 'position_driver', 'origin')):
        raise ValueError(
            'child generators inherit clock and scope; overrides are not allowed'
        )
    data = (
        envelfo_contract.definition_data(value)
        if isinstance(value, EnveLFO)
        else dict(value)
    )
    if data.get('stage_controls'):
        raise ValueError('Stage controls require a top-level sampler envelope')
    return data | {'clock': clock, 'scope': scope}


class EnvelfoEvent(control.ControlEvent):
    action: Literal[
        'start',
        'advance',
        'sample',
        'note_on',
        'note_off',
        'reset',
        'rate',
        'transport',
        'cue',
        'pause',
        'resume',
        'reverse',
        'seek',
        'shift',
    ]
    rate: control.Rational | None = Field(default=None, ge=0)
    cue: Identifier | None = None
    position: control.Rational | None = Field(default=None, ge=0, le=1)
    offset: control.Rational | None = None

    @model_validator(mode='after')
    def rate_payload(self) -> Self:
        if (self.action == 'rate') != (self.rate is not None):
            raise ValueError('only rate events require a rate')
        if (self.action == 'cue') != (self.cue is not None):
            raise ValueError('only cue events require a cue name')
        if (self.action == 'seek') != (self.position is not None):
            raise ValueError('only seek events require a position')
        if (self.action == 'shift') != (self.offset is not None):
            raise ValueError('only shift events require an offset')
        return self


class EnvelfoPosition(Model):
    at: control.Rational
    coordinate: control.Rational
    rate: control.Rational = Field(ge=0)
    direction: Literal[-1, 1] = 1
    paused: bool = False
    age: control.Rational = Field(default=Fraction(0), ge=0)


class LFOState(Model):
    at: control.Rational
    ordinal: int = -1
    position: EnvelfoPosition


class EnvelopeState(Model):
    at: control.Rational
    ordinal: int = -1
    phase: Literal['idle', 'on', 'release'] = 'idle'
    start_value: FiniteScalar
    position: EnvelfoPosition
    traversals: int = 0
    complete_coordinate: control.Rational | None = None
    segment_index: int = Field(default=0, ge=0)
    resolved_segments: list[Segment] | None = None


class StageState(Model):
    at: control.Rational
    ordinal: int = -1
    stage: Identifier
    entry_value: FiniteScalar
    position: EnvelfoPosition
    activation: int = 0
    cursor_order: int = -1
    completed: bool = False
    complete_value: FiniteScalar | None = None
    traversals: int = 0
    segment_index: int = Field(default=0, ge=0)
    stage_done: bool = False


class SampleHoldState(Model):
    at: control.Rational
    ordinal: int = -1
    value: FiniteScalar
    random_state: int = Field(ge=0, lt=2**64)


class EnvelfoState(Model):
    runtime: LFOState | EnvelopeState | StageState | SampleHoldState


class EnvelfoValue(Model):
    value: float
    weight: float
    status: Literal['idle', 'running', 'held', 'complete']


class EnvelfoOutputEvent(Model):
    at: control.Rational
    port: str
    stage: Identifier
    activation: int


class EnvelfoAdvance(Model):
    state: EnvelfoState
    value: EnvelfoValue
    events: list[EnvelfoOutputEvent] = Field(default_factory=list)


class EnvelfoScore(Score, envelfo_contract.Definition):
    kind: Literal['envelfo'] = 'envelfo'
    parameters: dict[modulation_contract.Identifier, EnvelfoParameter] = Field(
        default_factory=dict
    )
    body: Annotated[
        LFO | Envelope | Stages | SampleHold | Patch, Field(discriminator='kind')
    ]

    @model_validator(mode='after')
    def public_parameters(self) -> Self:
        rate = self.body.rate if isinstance(self.body, LFO) else None
        used = {rate.parameter} if isinstance(rate, ParameterReference) else set()
        if used != self.parameters.keys():
            raise ValueError('envelfo parameters must each bind to a supported field')
        if (
            isinstance(rate, ParameterReference)
            and self.parameters[rate.parameter].unit != Unit.hz
        ):
            raise ValueError('LFO rate requires a Hz parameter')
        if (
            isinstance(rate, ParameterReference)
            and self.body.clock == control.Clock.beats
        ):
            raise ValueError('Hz parameters require a seconds-clock LFO')
        return self


def instantiate_envelfo(
    score: EnvelfoScore,
    parameters: Mapping[str, float | str] | None = None,
    scope: control.Scope = control.Scope.voice,
    clock: control.Clock = control.Clock.seconds,
    origin: EnvelfoOrigin | None = None,
    position_driver: PositionDriver = PositionDriver.elapsed,
    *,
    context: dict[str, object] | None = None,
) -> EnveLFO:
    values = parameters or {}
    if context and context.get('portable'):
        maximum = envelfo_contract.record_limit(context.get('max_records', 10000))
        count = envelfo_contract.preparation_records(score, maximum)
        envelfo_contract.check_records(count + len(values), maximum)
    score = EnvelfoScore.model_validate(score, context=context)
    if values.keys() - score.parameters.keys():
        raise ValueError('unknown public envelfo parameters')
    body = score.body
    if isinstance(body, LFO) and isinstance(body.rate, ParameterReference):
        if clock == control.Clock.beats:
            raise ValueError('Hz parameters require a seconds-clock LFO')
        declared = score.parameters[body.rate.parameter]
        authored = values.get(body.rate.parameter, declared.default)
        value = (
            modulation_contract.scalar_rate(authored)
            if context and context.get('portable')
            else modulation_contract.finite(unit_number(authored, declared.unit))
        )
        if not declared.minimum <= value <= declared.maximum:
            raise ValueError(
                f'envelfo parameter {body.rate.parameter} is outside its range'
            )
        body = LFO.model_validate(
            body.model_dump()
            | {'rate': modulation_contract.exact_quantity(str(value), 'ratio')},
            context=context,
        )
    return type(body).model_validate(
        body.model_dump()
        | {
            'scope': scope,
            'clock': clock,
            'position_driver': position_driver,
            'origin': origin,
        },
        context=context,
    )
