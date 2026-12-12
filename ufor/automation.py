"""Portable scalar timeline automation, evaluated in one resolved scope."""

from enum import StrEnum, auto
from fractions import Fraction
from math import fsum, prod, sqrt
from typing import Annotated, Literal, Self

from pydantic import Field, StrictBool, ValidationInfo, model_validator
from reccy.configuration import units

from .base import Identifier, Model, UnitScalar, unique
from .control import Scope
from .interface import ControlBinding, ControlType, InterfaceScore, Output
from .modulation import Operation, Target, Unit, unit_fields
from .time import Timebase


class Quantity(StrEnum):
    pan = auto()
    effect = auto()
    gain = auto()
    frequency = auto()
    gate = auto()


class Interpolation(StrEnum):
    hold = auto()
    linear = auto()
    equal_power = auto()


class ArrangementGainTarget(Model):
    """A gain owned directly by the containing arrangement."""

    kind: Literal['clip', 'bus', 'route']
    name: Identifier
    destination: Identifier | None = None

    @model_validator(mode='after')
    def destination_matches_kind(self) -> Self:
        if (self.kind == 'route') != (self.destination is not None):
            raise ValueError('only route targets require destination')
        return self


class PanTarget(Model):
    kind: Literal['pan'] = 'pan'
    name: Identifier


class EffectTarget(Model):
    kind: Literal['effect'] = 'effect'
    name: Identifier
    processor: Identifier
    parameter: Identifier


class TimelineSegment(Model):
    duration: Annotated[int, units.unit_validator('tick')] = Field(ge=0, strict=True)
    to: UnitScalar | StrictBool


class TimelineCurve(Model):
    name: Identifier
    unit: Unit
    interpolation: Interpolation = Interpolation.linear
    at: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    initial: UnitScalar | StrictBool
    segments: list[TimelineSegment] = Field(default_factory=list)
    operation: Operation | None = None

    @model_validator(mode='before')
    @classmethod
    def declared_units(cls, value: object) -> object:
        value = unit_fields(value, ['initial'])
        if not isinstance(value, dict) or not isinstance(value.get('segments'), list):
            return value
        return dict(value) | {
            'segments': [
                {
                    k: v
                    for k, v in unit_fields(
                        dict(s) | {'unit': value.get('unit')}, ['to']
                    ).items()
                    if k != 'unit'
                }
                if isinstance(s, dict)
                else s
                for s in value['segments']
            ]
        }


class Automation(Model):
    """One parameter's base value and explicitly combined timeline writers."""

    target: Target | ArrangementGainTarget | PanTarget | EffectTarget
    scope: Scope
    quantity: Quantity
    unit: Unit
    default: UnitScalar | StrictBool
    curves: list[TimelineCurve] = Field(default_factory=list)

    @model_validator(mode='before')
    @classmethod
    def declared_units(cls, value: object) -> object:
        return unit_fields(value, ['default'])

    @model_validator(mode='after')
    def contracts(self) -> Self:
        required = {
            Quantity.pan: Unit.normalized,
            Quantity.effect: self.unit,
            Quantity.gain: Unit.ratio,
            Quantity.frequency: Unit.hz,
            Quantity.gate: Unit.logical,
        }[self.quantity]
        if self.unit != required or (
            self.quantity == Quantity.effect and self.unit == Unit.logical
        ):
            raise ValueError(f'{self.quantity} requires unit {required}')
        if (self.quantity == Quantity.pan) != isinstance(self.target, PanTarget) or (
            self.quantity == Quantity.effect
        ) != isinstance(self.target, EffectTarget):
            raise ValueError('pan and effect quantities require matching targets')
        if (
            isinstance(self.target, ArrangementGainTarget)
            and self.quantity != Quantity.gain
        ):
            raise ValueError('arrangement targets support gain only')
        check_value(self.quantity, self.default)
        unique([c.name for c in self.curves], 'curve names')
        if sum(c.operation is None for c in self.curves) > 1:
            raise ValueError('competing direct writers require explicit operations')
        for curve in self.curves:
            expected = (
                Unit.ratio if curve.operation == Operation.multiply else self.unit
            )
            if curve.unit != expected:
                raise ValueError(f'curve {curve.name} requires unit {expected}')
            if self.quantity == Quantity.gate:
                if curve.operation is not None:
                    raise ValueError('gates do not support arithmetic combination')
                if curve.interpolation != Interpolation.hold:
                    raise ValueError('gates require hold interpolation')
            if curve.interpolation == Interpolation.equal_power and (
                self.quantity != Quantity.gain or curve.operation is not None
            ):
                raise ValueError(
                    'equal-power interpolation requires a direct gain curve'
                )
            for value in [curve.initial, *(segment.to for segment in curve.segments)]:
                if curve.operation is None:
                    check_value(self.quantity, value)
                elif isinstance(value, bool):
                    raise ValueError('arithmetic contributions must be numeric')
        return self


class AutomationScore(InterfaceScore):
    kind: Literal['automation'] = 'automation'
    timebases: list[Timebase] = Field(min_length=1, max_length=1)
    outputs: list[Output] = Field(min_length=1, max_length=1)
    body: Automation

    @model_validator(mode='after')
    def control_export(self, info: ValidationInfo) -> Self:
        # The score, timebase, output, and automation body precede the curves.
        count = 4 + sum(1 + len(c.segments) for c in self.body.curves)
        self._check_preparation_records(count, info)
        if self.inputs:
            raise ValueError('automation scores have no inputs')
        if self.parameters:
            raise ValueError('automation scores have no configurable parameters')
        output = self.outputs[0]
        if not isinstance(output.binding, ControlBinding) or not isinstance(
            output.stream, ControlType
        ):
            raise ValueError('automation scores export one control stream')
        timebase = self.timebases[0]
        if (
            output.stream.timebase != timebase.name
            or output.stream.quantity != self.body.quantity
            or output.stream.unit != self.body.unit
            or output.stream.scope != self.body.scope
        ):
            raise ValueError('automation output must match its curve contract')
        return self


def evaluate(
    score: AutomationScore, tick: int, override: float | bool | None = None
) -> float | bool:
    """Before a curve starts, use the base or the operation's neutral value."""
    if isinstance(tick, bool) or not isinstance(tick, int):
        raise ValueError('query tick must be an integer')
    body = score.body
    base = body.default if override is None else override
    check_value(body.quantity, base)
    additions: list[float] = []
    multipliers: list[float] = []
    for curve in sorted(body.curves, key=lambda c: c.name):
        if tick < curve.at:
            continue
        value = curve_value(curve, tick)
        if curve.operation is None:
            base = value
        elif curve.operation == Operation.add:
            additions.append(float(value))
        else:
            multipliers.append(float(value))
    if body.quantity == Quantity.gate:
        return base
    result = (float(base) + fsum(additions)) * prod(multipliers)
    check_value(body.quantity, result)
    return result


def curve_value(curve: TimelineCurve, tick: int) -> float | bool:
    """Read an active curve; callers handle its pre-start base value."""
    if tick < curve.at:
        raise ValueError('curve has not started')
    value = curve.initial
    elapsed = Fraction(tick - curve.at)
    for segment in curve.segments:
        if elapsed < segment.duration:
            if curve.interpolation == Interpolation.hold:
                return value
            progress = elapsed / segment.duration
            if curve.interpolation == Interpolation.equal_power:
                start, end = abs(float(value)), abs(float(segment.to))
                scale = max(start, end)
                if progress == 0 or scale == 0:
                    return start
                a, b = start / scale, end / scale
                return scale * sqrt(
                    float(1 - progress) * (a * a) + float(progress) * (b * b)
                )
            position = float(progress)
            return (1 - position) * float(value) + position * float(segment.to)
        elapsed -= segment.duration
        value = segment.to
    return value


def check_value(quantity: Quantity, value: float | bool) -> None:
    if quantity == Quantity.gate:
        if not isinstance(value, bool):
            raise ValueError('gate values must be booleans')
        return
    if isinstance(value, bool) or not isinstance(value, (float, int)):
        raise ValueError('control values must be numbers')
    if quantity == Quantity.pan and not -1 <= value <= 1:
        raise ValueError('pan must be between -1 and 1')
    if not float('-inf') < value < float('inf'):
        raise ValueError('control values must be finite')
    if quantity == Quantity.gain and value < 0:
        raise ValueError('gain must be nonnegative')
    if quantity == Quantity.frequency and value <= 0:
        raise ValueError('frequency must be positive')
