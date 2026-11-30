"""Shared authored segments for envelopes and timeline curves."""

from enum import StrEnum, auto
from fractions import Fraction
from typing import Annotated, Literal, Self

import pydantic
from pydantic import Field, StrictBool, field_serializer, model_validator
from pydantic.functional_validators import BeforeValidator
from reccy.configuration import units

from . import control, envelfo_contract
from .base import FiniteScalar


def duration(value: object) -> Fraction:
    if isinstance(value, (int, Fraction)) and not isinstance(value, bool):
        return Fraction(value)
    if not isinstance(value, str):
        raise ValueError('segment duration must use an explicit unit')
    unit = units.quantity_unit(value)
    if unit is None:
        raise ValueError('segment duration must use an explicit unit')
    if unit == 'frame':
        raise ValueError('segment frames require a declared timebase')
    canonical = 'beat' if unit == 'beat' else 'second'
    return control.rational(units.magnitude(value, canonical, exact=True))


class DurationUnit(StrEnum):
    seconds = auto()
    beats = auto()


Duration = Annotated[Fraction, BeforeValidator(duration)]


class Segment(envelfo_contract.Definition):
    duration: Duration = Field(ge=0)
    to: FiniteScalar | StrictBool
    curve: float = 0
    progress_table: (
        list[Annotated[float, Field(strict=True, ge=0, le=1, allow_inf_nan=False)]]
        | None
    ) = Field(
        default=None, min_length=2, max_length=128, exclude_if=lambda v: v is None
    )
    duration_unit: DurationUnit = Field(default=DurationUnit.seconds, exclude=True)

    @model_validator(mode='before')
    @classmethod
    def authored_unit(cls, value: object, info: pydantic.ValidationInfo) -> object:
        if (
            info.context
            and info.context.get('portable')
            and isinstance(value, dict)
            and 'duration' in value
        ):
            authored, unit = envelfo_contract.duration_quantity(value['duration'])
            declared = value.get('duration_unit', unit)
            if declared != unit and isinstance(value['duration'], str):
                raise ValueError('segment duration unit conflicts with its suffix')
            return value | {'duration': authored, 'duration_unit': declared}
        if isinstance(value, dict) and isinstance(value.get('duration'), str):
            authored = value['duration']
            unit = (
                DurationUnit.beats
                if units.quantity_unit(authored) == 'beat'
                else DurationUnit.seconds
            )
            if 'duration_unit' in value and value['duration_unit'] != unit:
                raise ValueError('segment duration unit conflicts with its suffix')
            return value | {'duration_unit': unit}
        return value

    @field_serializer('duration')
    def serialized_duration(self, value: Fraction) -> str:
        unit = 'beat' if self.duration_unit == DurationUnit.beats else 's'
        return f'{value} {unit}'

    @model_validator(mode='after')
    def normalized_progress(self) -> Self:
        values = self.progress_table
        if values is not None:
            if self.curve != 0:
                raise ValueError(
                    'sampled progress cannot be combined with an exponential curve'
                )
            if (
                values[0] != 0
                or values[-1] != 1
                or any(a > b for a, b in zip(values, values[1:], strict=False))
            ):
                raise ValueError(
                    'sampled progress must increase monotonically from 0 to 1'
                )
        return self


class IndefiniteSegment(envelfo_contract.Definition):
    """Hold the incoming Envelope value until an explicit advance command."""

    duration: Literal[None] = None
