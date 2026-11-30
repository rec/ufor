"""Clock units, instance ownership, and ordered scalar-control events."""

from enum import StrEnum, auto
from fractions import Fraction
from math import ceil
from typing import Annotated, Self

from pydantic import BeforeValidator, Field, field_validator, model_validator
from reccy.configuration import units

from . import number
from .base import Model


class Clock(StrEnum):
    seconds = auto()
    beats = auto()


class Scope(StrEnum):
    voice = auto()
    instrument = auto()
    part = auto()


class Polarity(StrEnum):
    unipolar = auto()
    bipolar = auto()


def rational(value: object) -> Fraction:
    if isinstance(value, bool) or not isinstance(value, (str, int, Fraction)):
        raise ValueError('use a rational string or integer, not a floating-point time')
    try:
        return Fraction(value)
    except ZeroDivisionError as error:
        raise ValueError('rational denominator must not be zero') from error


Rational = Annotated[Fraction, BeforeValidator(rational)]


def clock_fields(value: object, clock: Clock | str = Clock.seconds) -> object:
    """Normalize authored durations and cycle rates in an explicitly chosen clock."""
    if not isinstance(value, dict):
        return value
    duration_unit = 'beat' if clock == Clock.beats else 'second'
    rate_unit = '1/beat' if clock == Clock.beats else 'hertz'
    return dict(value) | {
        f: units.magnitude(
            value[f], rate_unit if f == 'rate' else duration_unit, exact=True
        )
        for f in ['rate', 'delay', 'fade_in']
        if f in value and isinstance(value[f], str)
    }


class TempoPoint(Model):
    at_seconds: Annotated[Rational, units.unit_validator('second', exact=True)] = Field(
        ge=0
    )
    beat: Annotated[Rational, units.unit_validator('beat', exact=True)]
    bpm: Annotated[Rational, units.unit_validator('beats_per_minute', exact=True)] = (
        Field(gt=0)
    )
    running: bool = True

    @field_validator('at_seconds', 'beat', 'bpm')
    @classmethod
    def bounded_coordinate(cls, value: Fraction) -> Fraction:
        number.bounded_number(value)
        return value

    def _beat_at(self, seconds: Fraction) -> Fraction:
        if not self.running:
            return self.beat
        return number.checked_add(
            self.beat, self._elapsed(number.checked_subtract(seconds, self.at_seconds))
        )

    def _elapsed(self, seconds: Fraction) -> Fraction:
        return number.checked_divide(number.checked_multiply(seconds, self.bpm), 60)

    def _duration(self, beats: Fraction) -> Fraction:
        return number.checked_divide(number.checked_multiply(beats, 60), self.bpm)


class TransportSeekError(ValueError):
    """A queued musical target was invalidated by a host transport jump."""


class TempoMap(Model):
    """Host-resolved quarter-note positions, including stops and transport seeks."""

    points: list[TempoPoint] = Field(min_length=1)

    @model_validator(mode='after')
    def ordered_points(self) -> Self:
        if self.points[0].at_seconds != 0 or any(
            b.at_seconds <= a.at_seconds
            for a, b in zip(self.points, self.points[1:], strict=False)
        ):
            raise ValueError('tempo points must start at zero and increase in time')
        return self

    def beat_at(self, seconds: Fraction) -> Fraction:
        return self._point_at(seconds)._beat_at(seconds)

    def running_at(self, seconds: Fraction) -> bool:
        """Return the host playback state at this exact time."""
        return self._point_at(seconds).running

    def elapsed_beats(self, start: Fraction, end: Fraction) -> Fraction:
        """Integrate running musical time without counting transport jumps."""
        return self._elapsed(start, end, running=True)

    def stopped_duration(self, start: Fraction, end: Fraction) -> Fraction:
        """Measure seconds spent stopped, independently of tempo and seeks."""
        return self._elapsed(start, end, running=False)

    def time_for_elapsed_beat(self, beat: Fraction) -> Fraction | None:
        """Find the first host time reaching a local running-beat position."""
        number.bounded_number(beat)
        if beat < 0:
            raise ValueError('elapsed beat must be nonnegative')
        elapsed = Fraction(0)
        for index, point in enumerate(self.points):
            following = self.points[index + 1] if index + 1 < len(self.points) else None
            if beat == elapsed:
                return point.at_seconds
            if point.running:
                duration = (
                    number.checked_subtract(following.at_seconds, point.at_seconds)
                    if following
                    else None
                )
                reached = point._duration(number.checked_subtract(beat, elapsed))
                if duration is None or reached <= duration:
                    return number.checked_add(point.at_seconds, reached)
                elapsed = number.checked_add(elapsed, point._elapsed(duration))
        return None

    def quantized_beat(
        self, seconds: Fraction, division: Fraction, offset: Fraction = Fraction(0)
    ) -> Fraction:
        if division <= 0:
            raise ValueError('beat division must be positive')
        beat = number.checked_subtract(self.beat_at(seconds), offset)
        return number.checked_add(
            offset,
            number.checked_multiply(
                ceil(number.checked_divide(beat, division)), division
            ),
        )

    def time_for_beat(self, beat: Fraction, after: Fraction) -> Fraction | None:
        """Resolve a pending target beat, or cancel it at the first host seek."""
        number.bounded_number(beat)
        number.bounded_number(after)
        if after < 0:
            raise ValueError('clock time must be nonnegative')
        for index, point in enumerate(self.points):
            following = self.points[index + 1] if index + 1 < len(self.points) else None
            if following is not None and following.at_seconds <= after:
                continue
            start = max(after, point.at_seconds)
            if beat < point._beat_at(start):
                raise ValueError('pending beat precedes the clock position')
            reached = (
                number.checked_add(
                    point.at_seconds,
                    point._duration(number.checked_subtract(beat, point.beat)),
                )
                if point.running
                else None
            )
            if (
                reached is not None
                and reached >= start
                and (following is None or reached < following.at_seconds)
            ):
                return reached
            if following is None:
                return None
            if following.beat != point._beat_at(following.at_seconds):
                raise TransportSeekError('pending beat cancelled by transport seek')
            if reached == following.at_seconds:
                return reached
        return None

    def _point_at(self, seconds: Fraction) -> TempoPoint:
        number.bounded_number(seconds)
        if seconds < 0:
            raise ValueError('clock time must be nonnegative')
        point = self.points[0]
        for candidate in self.points[1:]:
            if candidate.at_seconds > seconds:
                break
            point = candidate
        return point

    def _elapsed(self, start: Fraction, end: Fraction, *, running: bool) -> Fraction:
        number.bounded_number(start)
        number.bounded_number(end)
        if start < 0 or end < start:
            raise ValueError('clock interval must be ordered and nonnegative')
        elapsed = Fraction(0)
        for index, point in enumerate(self.points):
            following = self.points[index + 1] if index + 1 < len(self.points) else None
            left = max(start, point.at_seconds)
            right = min(end, following.at_seconds) if following else end
            if point.running == running and right > left:
                duration = number.checked_subtract(right, left)
                elapsed = number.checked_add(
                    elapsed, point._elapsed(duration) if running else duration
                )
            if following is None or following.at_seconds >= end:
                break
        return elapsed


class ControlEvent(Model):
    at: Rational
    ordinal: int = Field(ge=0, strict=True)


def check_order(at: Fraction, ordinal: int, event: ControlEvent) -> None:
    if event.at < at or (event.at == at and event.ordinal <= ordinal):
        raise ValueError('control events must increase in (at, ordinal) order')


def elapsed(at: Fraction, since: Fraction) -> Fraction:
    if at < since:
        raise ValueError('query precedes current state; replay events to seek')
    return at - since
