"""Authored sampler onset grids on the host's beat coordinate."""

from fractions import Fraction
from typing import Annotated

from pydantic import AfterValidator, Field
from reccy.configuration import units

from ..base import Model
from ..control import Rational
from ..number import bounded_number


def _bounded_beats(value: Fraction) -> Fraction:
    bounded_number(value)
    return value


Beats = Annotated[
    Rational, units.unit_validator('beat', exact=True), AfterValidator(_bounded_beats)
]


class OnsetGrid(Model):
    period_beats: Beats = Field(gt=0)
    offset_beats: Beats = Field(default=Fraction(0), ge=0)
