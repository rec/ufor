"""Elapsed performance coordinates, independent of host clocks and playback."""

from collections.abc import Sequence
from fractions import Fraction
from typing import Annotated

from pydantic import Field
from reccy.configuration import units

from .base import Model, unique
from .time import Timebase


class Observation(Model):
    tick: Annotated[int, units.unit_validator('tick')] = Field(ge=0, strict=True)
    ordinal: int = Field(ge=0, strict=True)

    def elapsed(self, timebase: Timebase) -> Fraction:
        rate = timebase.rate
        return Fraction(self.tick * rate.denominator, rate.numerator)


class PlaybackObservation(Observation):
    playback_tick: int = Field(strict=True)
    action: str


def validate_order(events: Sequence[Observation], label: str) -> None:
    coordinates = [(e.tick, e.ordinal) for e in events]
    if coordinates != sorted(coordinates):
        raise ValueError(f'{label} events must be ordered by tick and ordinal')
    unique((e.ordinal for e in events), f'{label} ordinal')
