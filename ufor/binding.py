"""Portable contracts for realizing a score through a named host adapter."""

from enum import StrEnum, auto
from math import log10
from typing import Annotated, Literal, Self

from pydantic import Field, ValidationInfo, model_validator
from reccy.configuration import units

from .assets import Asset
from .base import Identifier, Model, UnitScalar, unique
from .control import Scope
from .interface import ScoreReference
from .modulation import Unit, unit_fields
from .score import Score


class Conversion(StrEnum):
    identity = auto()
    affine = auto()
    log_normalize = auto()
    gain_db = auto()
    piecewise = auto()
    enum_table = auto()


class RangePolicy(StrEnum):
    reject = auto()
    clamp = auto()


class StateOrder(StrEnum):
    opaque_then_canonical = auto()


class MappingPoint(Model):
    input: UnitScalar
    output: float


class EnumValue(Model):
    input: Identifier
    output: str = Field(min_length=1)


class StreamContract(Model):
    """Adapter capability summary, not a complete public-port contract."""

    name: Identifier
    direction: Literal['input', 'output']
    family: Literal['audio', 'event', 'control', 'light']
    channels: int | None = Field(default=None, ge=1, strict=True)
    rate: Annotated[int | None, units.unit_validator('hertz')] = Field(
        default=None, ge=1, strict=True
    )

    @model_validator(mode='after')
    def audio_shape(self) -> Self:
        if self.family == 'audio' and (self.channels is None or self.rate is None):
            raise ValueError('audio stream contracts require channels and rate')
        if self.family != 'audio' and (
            self.channels is not None or self.rate is not None
        ):
            raise ValueError('only audio stream contracts declare channels and rate')
        return self


class StreamMapping(Model):
    stream: Identifier
    native: Identifier
    direction: Literal['input', 'output']


class InputControl(Model):
    source: Identifier
    protocol: Identifier
    field: Identifier
    target: Identifier
    source_unit: Unit
    target_unit: Unit
    conversion: Conversion = Conversion.identity
    scope: Scope = Scope.instrument
    reset: Literal['hold', 'default', 'zero'] = 'hold'


class OpaqueState(Model):
    asset: Asset
    order: StateOrder = StateOrder.opaque_then_canonical


class ParameterMapping(Model):
    parameter: Identifier
    native_id: str = Field(min_length=1)
    unit: Unit
    conversion: Conversion = Conversion.identity
    input_min: UnitScalar | None = None
    input_max: UnitScalar | None = None
    output_min: float | None = None
    output_max: float | None = None
    update_ticks: Annotated[int, units.unit_validator('tick')] = Field(
        default=1, ge=1, strict=True
    )
    out_of_range: RangePolicy = RangePolicy.reject
    points: list[MappingPoint] = Field(default_factory=list)
    values: list[EnumValue] = Field(default_factory=list)

    @model_validator(mode='before')
    @classmethod
    def declared_units(cls, value: object) -> object:
        value = unit_fields(value, ['input_min', 'input_max'])
        if not isinstance(value, dict) or not isinstance(value.get('points'), list):
            return value
        return dict(value) | {
            'points': [
                {
                    k: v
                    for k, v in unit_fields(
                        dict(p) | {'unit': value.get('unit')}, ['input']
                    ).items()
                    if k != 'unit'
                }
                if isinstance(p, dict)
                else p
                for p in value['points']
            ]
        }

    @model_validator(mode='after')
    def ranges(self) -> Self:
        if self.conversion == Conversion.enum_table:
            if not self.values or self.points:
                raise ValueError('enum conversion requires one or more values')
            if any(
                v is not None
                for v in (
                    self.input_min,
                    self.input_max,
                    self.output_min,
                    self.output_max,
                )
            ):
                raise ValueError('enum conversion does not declare numeric bounds')
            unique((v.input for v in self.values), 'enum input')
            unique((v.output for v in self.values), 'enum output')
            return self
        if (
            self.input_min is None
            or self.input_max is None
            or self.output_min is None
            or self.output_max is None
        ):
            raise ValueError('numeric conversion requires input and output bounds')
        if self.input_max <= self.input_min or self.output_max <= self.output_min:
            raise ValueError('mapping ranges must increase')
        if self.conversion == Conversion.log_normalize and self.input_min <= 0:
            raise ValueError('log normalization requires positive input values')
        if self.conversion == Conversion.gain_db and (
            self.unit != Unit.ratio or self.input_min < 0
        ):
            raise ValueError('gain dB conversion requires a nonnegative ratio')
        if self.conversion == Conversion.piecewise:
            if len(self.points) < 2 or self.values:
                raise ValueError('piecewise conversion requires at least two points')
            if (
                self.points[0].input != self.input_min
                or self.points[-1].input != self.input_max
            ):
                raise ValueError('piecewise points must cover the input endpoints')
            if any(
                not self.output_min <= p.output <= self.output_max for p in self.points
            ):
                raise ValueError('piecewise points must stay within the output range')
            if any(
                b.input <= a.input
                for a, b in zip(self.points, self.points[1:], strict=False)
            ):
                raise ValueError('piecewise inputs must increase')
            if any(
                b.output < a.output
                for a, b in zip(self.points, self.points[1:], strict=False)
            ):
                raise ValueError('piecewise conversion must be monotone')
        elif self.points or self.values:
            raise ValueError('only table conversions may declare points or values')
        return self


class Capability(Model):
    name: Identifier
    live: bool
    offline: bool
    deterministic: bool
    state_restore: bool
    latency_ticks: Annotated[int, units.unit_validator('tick')] = Field(
        ge=0, strict=True
    )


class Binding(Model):
    definition: ScoreReference
    adapter: str = Field(min_length=1)
    implementation: str = Field(min_length=1)
    implementation_revision: str = Field(min_length=1)
    capabilities: list[Capability] = Field(min_length=1)
    parameters: list[ParameterMapping] = Field(default_factory=list)
    streams: list[StreamContract] = Field(default_factory=list)
    stream_mappings: list[StreamMapping] = Field(default_factory=list)
    controls: list[InputControl] = Field(default_factory=list)
    opaque_state: OpaqueState | None = None

    @model_validator(mode='after')
    def distinct(self) -> Self:
        unique((c.name for c in self.capabilities), 'capability')
        unique((p.parameter for p in self.parameters), 'mapped parameter')
        unique((p.native_id for p in self.parameters), 'native parameter')
        unique((s.name for s in self.streams), 'stream')
        unique((c.stream for c in self.stream_mappings), 'logical stream')
        unique((c.native for c in self.stream_mappings), 'native stream')
        for mapping in self.stream_mappings:
            if mapping.stream not in {
                s.name for s in self.streams if s.direction == mapping.direction
            }:
                raise ValueError('stream mapping references an unknown logical stream')
        return self


class BindingScore(Score):
    kind: Literal['binding'] = 'binding'
    body: Binding

    @model_validator(mode='after')
    def preparation_records(self, info: ValidationInfo) -> Self:
        body = self.body
        count = (
            3
            + len(body.capabilities)
            + sum(1 + len(p.points) + len(p.values) for p in body.parameters)
            + len(body.streams)
            + len(body.stream_mappings)
            + len(body.controls)
            + 2 * int(body.opaque_state is not None)
        )
        self._check_preparation_records(count, info)
        return self


def map_parameter(mapping: ParameterMapping, value: float) -> float | None:
    """Convert one canonical value, returning None only for ratio silence in dB."""
    if mapping.conversion == Conversion.enum_table:
        raise ValueError('enum-table mappings require map_enum_parameter')
    assert mapping.input_min is not None and mapping.input_max is not None
    assert mapping.output_min is not None and mapping.output_max is not None
    if not mapping.input_min <= value <= mapping.input_max:
        if mapping.out_of_range == RangePolicy.reject:
            raise ValueError(f'{mapping.parameter}: value is outside the binding range')
        value = min(max(value, mapping.input_min), mapping.input_max)
    if mapping.conversion == Conversion.identity:
        result = value
    elif mapping.conversion == Conversion.affine:
        result = mapping.output_min + (value - mapping.input_min) * (
            mapping.output_max - mapping.output_min
        ) / (mapping.input_max - mapping.input_min)
    elif mapping.conversion == Conversion.log_normalize:
        result = mapping.output_min + log10(value / mapping.input_min) * (
            mapping.output_max - mapping.output_min
        ) / log10(mapping.input_max / mapping.input_min)
    elif mapping.conversion == Conversion.gain_db:
        if value == 0:
            return None
        result = 20 * log10(value)
    elif mapping.conversion == Conversion.piecewise:
        for first, second in zip(mapping.points, mapping.points[1:], strict=False):
            if value <= second.input:
                result = first.output + (value - first.input) * (
                    second.output - first.output
                ) / (second.input - first.input)
                break
        else:
            result = mapping.points[-1].output
    else:
        raise ValueError('enum-table mappings require map_enum_parameter')
    if not mapping.output_min <= result <= mapping.output_max:
        raise ValueError(f'{mapping.parameter}: mapped value is outside native range')
    return result


def map_enum_parameter(mapping: ParameterMapping, value: Identifier) -> str:
    """Map an authored discrete value through an explicit native table."""
    if mapping.conversion != Conversion.enum_table:
        raise ValueError('mapping is not an enum table')
    for item in mapping.values:
        if item.input == value:
            return item.output
    raise ValueError(f'{mapping.parameter}: value is outside the binding table')
