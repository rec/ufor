"""Authored sampler onset grids on the host's beat coordinate."""

from fractions import Fraction
from typing import Annotated

from pydantic import Field, field_validator
from reccy.configuration import units

from ..base import Model
from ..control import Rational
from ..number import bounded_number


class OnsetGrid(Model):
    period_beats: Annotated[Rational, units.unit_validator('beat', exact=True)] = Field(
        gt=0
    )
    offset_beats: Annotated[Rational, units.unit_validator('beat', exact=True)] = Field(
        default=Fraction(0), ge=0
    )

    @field_validator('period_beats', 'offset_beats')
    @classmethod
    def bounded_beats(cls, value: Fraction) -> Fraction:
        bounded_number(value)
        return value
