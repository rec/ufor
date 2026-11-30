"""A native event sequence has an explicit extent independent of event count."""

from typing import Annotated, Literal, Self

from pydantic import Field, ValidationInfo, model_validator
from reccy.configuration import units

from .base import Identifier, Model, unique
from .events import StoredEvent
from .interface import EventType, InterfaceScore, SequenceBinding
from .number import MAX_INTEGER, MIN_INTEGER
from .time import Timebase


class EventSequence(Model):
    timebase: Identifier
    start: Annotated[int, units.unit_validator('tick')] = Field(
        default=0, strict=True, ge=MIN_INTEGER, le=MAX_INTEGER
    )
    end: Annotated[int, units.unit_validator('tick')] = Field(
        strict=True, ge=MIN_INTEGER, le=MAX_INTEGER
    )
    events: list[StoredEvent] = Field(default_factory=list)

    @model_validator(mode='after')
    def event_order(self) -> Self:
        if self.end < self.start:
            raise ValueError('sequence end precedes its start')
        unique([str(e.ordinal) for e in self.events], 'event ordinals')
        order = [(e.tick, e.ordinal) for e in self.events]
        if order != sorted(order):
            raise ValueError('events must be in timestamp and ordinal order')
        if any(not self.start <= e.tick < self.end for e in self.events):
            raise ValueError('event is outside the sequence extent')
        return self


class SequenceScore(InterfaceScore):
    kind: Literal['sequence'] = 'sequence'
    timebases: list[Timebase] = Field(min_length=1)
    body: EventSequence

    @model_validator(mode='after')
    def clock_reference(self, info: ValidationInfo) -> Self:
        count = 1 + len(self.timebases) + len(self.outputs) + len(self.body.events)
        self._check_preparation_records(count, info)
        unique([t.name for t in self.timebases], 'timebase names')
        if self.body.timebase not in {t.name for t in self.timebases}:
            raise ValueError('sequence references an unknown timebase')
        if self.inputs:
            raise ValueError('this score has no inputs')
        if self.parameters:
            raise ValueError('sequences have no configurable parameters')
        for port in self.outputs:
            if (
                not isinstance(port.binding, SequenceBinding)
                or not isinstance(port.stream, EventType)
                or port.stream.timebase != self.body.timebase
                or any(e.kind not in port.stream.kinds for e in self.body.events)
            ):
                raise ValueError('sequence export must match its native event body')
        return self
