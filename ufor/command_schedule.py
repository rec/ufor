"""Quantized command coordinates on an exact host tempo map."""

from collections.abc import Callable
from fractions import Fraction
from math import ceil

from .base import unique
from .control import TempoMap, TransportSeekError
from .number import MAX_INTEGER, MIN_INTEGER, checked_multiply

ScheduleCommands = Callable[
    [TempoMap, int, list[tuple[int, int, Fraction | None]]],
    list[tuple[int, int, int]],
]
_MAX_ORDINAL = 2**64 - 1


def quantized_tick(
    tempo_map: TempoMap,
    sample_rate: int,
    tick: int,
    division: Fraction,
    offset: Fraction = Fraction(0),
) -> int | None:
    """Resolve a host beat grid, dropping targets skipped by transport seeks."""
    at = Fraction(tick, sample_rate)
    target = tempo_map.quantized_beat(at, division, offset)
    try:
        dispatch = tempo_map.time_for_beat(target, at)
    except TransportSeekError:
        return None
    return None if dispatch is None else ceil(checked_multiply(dispatch, sample_rate))


def schedule_commands(
    tempo_map: TempoMap,
    sample_rate: int,
    events: list[tuple[int, int, Fraction | None]],
) -> list[tuple[int, int, int]]:
    """Return original event indices with their scheduled ticks and ordinals."""
    if type(sample_rate) is not int or not 0 < sample_rate <= MAX_INTEGER:
        raise ValueError('sample rate must be a positive signed 64-bit integer')
    if any(
        type(t) is not int
        or not MIN_INTEGER <= t <= MAX_INTEGER
        or type(o) is not int
        or not 0 <= o <= _MAX_ORDINAL
        for t, o, _ in events
    ):
        raise ValueError('event coordinates require signed ticks and unsigned ordinals')
    ordered = sorted(enumerate(events), key=lambda e: e[1][:2])
    unique(((t, o) for _, (t, o, _) in ordered), 'event coordinate')
    occupied = {t: o for _, (t, o, _) in ordered}
    scheduled: list[tuple[int, int, int]] = []
    for index, (tick, ordinal, division) in ordered:
        if division is not None:
            dispatch_tick = quantized_tick(tempo_map, sample_rate, tick, division)
            if dispatch_tick is None:
                continue
            if dispatch_tick != tick:
                tick = dispatch_tick
                ordinal = occupied.get(tick, -1) + 1
                if ordinal > _MAX_ORDINAL:
                    raise ValueError(
                        'scheduled event ordinal exceeds the unsigned 64-bit range'
                    )
                occupied[tick] = ordinal
        scheduled.append((index, tick, ordinal))
    return sorted(scheduled, key=lambda e: e[1:])
