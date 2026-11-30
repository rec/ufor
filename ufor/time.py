"""Exact native ticks; converting positions never resamples quantity data."""

from fractions import Fraction
from typing import Annotated, Literal, Self

from pydantic import Field, model_validator
from reccy.configuration import units

from .base import Identifier, Model
from .number import MAX_INTEGER, MIN_INTEGER


class Rate(Model):
    numerator: Annotated[int, units.unit_validator('hertz')] = Field(
        strict=True, gt=0, le=MAX_INTEGER
    )
    denominator: int = Field(default=1, strict=True, gt=0, le=MAX_INTEGER)


class Timebase(Model):
    name: Identifier
    kind: Literal['physical'] = 'physical'
    rate: Rate


class Position(Model):
    timebase: Identifier
    tick: Annotated[int, units.unit_validator('tick')] = Field(
        strict=True, ge=MIN_INTEGER, le=MAX_INTEGER
    )


class ClockObservation(Model):
    source: Position
    session: Position
    uncertainty_ticks: Annotated[int | None, units.unit_validator('tick')] = Field(
        default=None, strict=True, ge=0, le=2**64 - 1
    )
    timing_source: str = Field(min_length=1)
    segment: int = Field(default=0, strict=True, ge=0, le=2**64 - 1)


class TickRange(Model):
    start: Annotated[int, units.unit_validator('tick')] = Field(
        strict=True, ge=MIN_INTEGER, le=MAX_INTEGER
    )
    end: Annotated[int, units.unit_validator('tick')] = Field(
        strict=True, ge=MIN_INTEGER, le=MAX_INTEGER
    )

    @model_validator(mode='after')
    def ordered(self) -> Self:
        if self.end <= self.start:
            raise ValueError('end must be greater than start')
        return self


def convert_tick(tick: int, source: Timebase, destination: Timebase) -> int:
    """Round an absolute converted position once, with ties to even."""
    if type(tick) is not int or not MIN_INTEGER <= tick <= MAX_INTEGER:
        raise ValueError('source position must be a signed 64-bit integer tick')
    converted = round(
        Fraction(tick * source.rate.denominator, source.rate.numerator)
        * Fraction(destination.rate.numerator, destination.rate.denominator)
    )
    if not MIN_INTEGER <= converted <= MAX_INTEGER:
        raise ValueError('converted position exceeds the signed 64-bit tick range')
    return converted
