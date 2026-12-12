"""Pure sequence selection and replay planning; never dispatches external actions."""

from bisect import bisect_left
from collections.abc import Iterator
from itertools import chain
from operator import attrgetter
from typing import Annotated, Literal

from pydantic import Field
from reccy.configuration import units

from .base import MAX_IDENTIFIER_CHARACTERS, Identifier, Model
from .events import (
    ControlChange,
    KeyPressure,
    PerformanceEvent,
    Release,
    StoredEvent,
    Trigger,
)
from .number import MAX_INTEGER, MAX_UNSIGNED, MIN_INTEGER
from .sequence import EventSequence
from .time import TickRange


class SequenceSelection(Model):
    name: Identifier
    interval: TickRange
    start: Annotated[int, units.unit_validator('tick')] = Field(default=0, strict=True)
    repetitions: int = Field(default=1, strict=True, ge=1, le=MAX_UNSIGNED)
    active_notes: Literal['retrigger_active', 'omit_active'] = 'retrigger_active'


class SequenceState(Model):
    """State immediately before a tick; absent controls retain declared defaults."""

    triggers: list[Trigger] = Field(default_factory=list)
    controls: list[ControlChange | KeyPressure] = Field(default_factory=list)


class PlaybackIteration(Model):
    """Apply controls, events, then cleanup in order, even at a shared boundary."""

    name: Identifier
    iteration: int = Field(ge=0, strict=True)
    timebase: Identifier
    start: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    end: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    controls: list[ControlChange | KeyPressure]
    events: list[PerformanceEvent]
    captured: list[StoredEvent]
    cleanup: list[Release]


def state_at(sequence: EventSequence, tick: int) -> SequenceState:
    """Reconstruct semantic state before tick without replaying raw messages."""
    if type(tick) is not int or not sequence.start <= tick <= sequence.end:
        raise ValueError('seek tick must be an integer within the sequence extent')
    ledger = _Ledger()
    for event in sequence.events:
        if event.tick >= tick:
            break
        ledger.observe(event)
    return ledger.snapshot()


type _ControlKey = tuple[str, str | None, str | None, str | int]


class _Ledger:
    def __init__(self) -> None:
        self.triggers: dict[tuple[str, str], Trigger] = {}
        self.controls: dict[_ControlKey, ControlChange | KeyPressure] = {}
        self.owned: dict[tuple[str, str], set[_ControlKey]] = {}

    def observe(self, event: StoredEvent) -> None:
        if isinstance(event, Trigger):
            key = (event.part, event.trigger_id)
            if key in self.triggers:
                raise ValueError('trigger ID is already active in this part')
            self.triggers[key] = event
        elif isinstance(event, Release):
            key = (event.part, event.trigger_id)
            if self.triggers.pop(key, None) is None:
                raise ValueError('release has no active trigger')
            for control in self.owned.pop(key, set()):
                del self.controls[control]
        elif isinstance(event, ControlChange):
            control = (event.scope, event.part, event.trigger_id, event.control)
            if event.scope == 'trigger':
                assert event.part is not None and event.trigger_id is not None
                key = (event.part, event.trigger_id)
                if key not in self.triggers:
                    raise ValueError('control change has no active trigger')
                self.owned.setdefault(key, set()).add(control)
            self.controls[control] = event
        elif isinstance(event, KeyPressure):
            self.controls[('key_pressure', event.part, None, event.key)] = event

    def snapshot(self) -> SequenceState:
        return SequenceState(
            triggers=list(self.triggers.values()), controls=list(self.controls.values())
        )


def plan_playback(
    sequence: EventSequence, selection: SequenceSelection
) -> Iterator[PlaybackIteration]:
    """Validate a selection, then yield repetitions with explicit note cleanup."""
    left, right = selection.interval.start, selection.interval.end
    if not sequence.start <= left < right <= sequence.end:
        raise ValueError('selection must lie within the sequence extent')
    end = selection.start + (right - left) * selection.repetitions
    if selection.start < MIN_INTEGER or end > MAX_INTEGER:
        raise ValueError('playback destination must fit in signed 64-bit ticks')
    first = bisect_left(sequence.events, left, key=attrgetter('tick'))
    stop = bisect_left(sequence.events, right, lo=first, key=attrgetter('tick'))
    ledger = _Ledger()
    for i in range(first):
        ledger.observe(sequence.events[i])
    initial = ledger.snapshot()
    selected = sequence.events[first:stop]
    for event in selected:
        ledger.observe(event)
    prefix = _prefix(selection.name, selection.repetitions - 1)
    retriggered = (
        initial.triggers if selection.active_notes == 'retrigger_active' else []
    )
    for event in chain(retriggered, selected):
        if (
            isinstance(event, Trigger)
            and len(prefix) + len(event.trigger_id) > MAX_IDENTIFIER_CHARACTERS
        ):
            raise ValueError('playback trigger ID exceeds 4096 characters')
    return _playback_iterations(sequence, selection, initial, selected)


def _prefix(name: str, iteration: int) -> str:
    return f'clip-{len(name)}-{name}-{iteration}-'


def _playback_iterations(
    sequence: EventSequence,
    selection: SequenceSelection,
    initial: SequenceState,
    selected: list[StoredEvent],
) -> Iterator[PlaybackIteration]:
    left, right = selection.interval.start, selection.interval.end
    for iteration in range(selection.repetitions):
        start = selection.start + iteration * (right - left)
        end = start + right - left
        prefix = _prefix(selection.name, iteration)
        active: dict[tuple[str, str], Trigger] = {}
        events: list[PerformanceEvent] = []
        captured: list[StoredEvent] = []
        controls = [
            c.model_copy(update={'tick': start, 'ordinal': i})
            for i, c in enumerate(initial.controls)
            if not isinstance(c, ControlChange) or c.scope != 'trigger'
        ]

        if selection.active_notes == 'retrigger_active':
            for trigger in initial.triggers:
                active[(trigger.part, trigger.trigger_id)] = trigger
                _append_event(events, trigger, start, prefix)
            for control in initial.controls:
                if isinstance(control, ControlChange) and control.scope == 'trigger':
                    _append_event(events, control, start, prefix)
        for event in selected:
            tick = start + event.tick - left
            if isinstance(event, Trigger):
                active[(event.part, event.trigger_id)] = event
            elif isinstance(event, Release):
                if active.pop((event.part, event.trigger_id), None) is None:
                    continue  # Release of an intentionally omitted initial note.
            elif isinstance(event, ControlChange):
                if (
                    event.scope == 'trigger'
                    and (event.part, event.trigger_id) not in active
                ):
                    continue
            elif not isinstance(event, KeyPressure):
                captured.append(event.model_copy(update={'tick': tick}))
                continue
            _append_event(events, event, tick, prefix)
        cleanup = [
            Release(
                tick=end,
                ordinal=len(events) + i,
                part=t.part,
                trigger_id=prefix + t.trigger_id,
            )
            for i, t in enumerate(active.values())
        ]
        yield PlaybackIteration(
            name=selection.name,
            iteration=iteration,
            timebase=sequence.timebase,
            start=start,
            end=end,
            controls=controls,
            events=events,
            captured=captured,
            cleanup=cleanup,
        )


def _append_event(
    events: list[PerformanceEvent], event: PerformanceEvent, tick: int, prefix: str
) -> None:
    updates: dict[str, object] = {'tick': tick, 'ordinal': len(events)}
    if isinstance(event, (Trigger, Release)) or (
        isinstance(event, ControlChange) and event.scope == 'trigger'
    ):
        updates['trigger_id'] = prefix + str(event.trigger_id)
    events.append(event.model_copy(update=updates))
