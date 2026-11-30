"""Native-timed stored events. Transport and performance state live in hosts."""

import base64
import binascii
from typing import Annotated, Literal, Self

from pydantic import Field, ValidationInfo, field_validator, model_validator
from reccy.configuration import units

from .base import Identifier, Model, UnitInterval
from .control import Rational
from .number import MAX_INTEGER, MIN_INTEGER


class Event(Model):
    tick: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    ordinal: int = Field(strict=True, ge=0)

    @model_validator(mode='after')
    def portable_coordinates(self, info: ValidationInfo) -> Self:
        if info.context and info.context.get('portable'):
            if not MIN_INTEGER <= self.tick <= MAX_INTEGER:
                raise ValueError('portable event tick exceeds the signed 64-bit range')
            if self.ordinal > 2**64 - 1:
                raise ValueError(
                    'portable event ordinal exceeds the unsigned 64-bit range'
                )
        return self


class MidiEvent(Event):
    kind: Literal['midi'] = 'midi'
    data: list[Annotated[int, Field(strict=True)]] = Field(min_length=1)

    @field_validator('data')
    @classmethod
    def bytes_only(cls, value: list[int]) -> list[int]:
        if any(not 0 <= v <= 255 for v in value):
            raise ValueError('MIDI data must contain bytes')
        return value


class UmpEvent(Event):
    """One complete Universal MIDI Packet, stored as unsigned 32-bit words."""

    kind: Literal['ump'] = 'ump'
    words: list[Annotated[int, Field(strict=True, ge=0, le=0xFFFFFFFF)]] = Field(
        min_length=1, max_length=4
    )

    @model_validator(mode='after')
    def packet_length(self) -> Self:
        if len(self.words) != _UMP_WORD_COUNTS[self.message_type]:
            raise ValueError('UMP word count does not match message type')
        return self

    @property
    def message_type(self) -> int:
        return self.words[0] >> 28

    @property
    def group(self) -> int | None:
        """Zero-based wire group for known grouped types; unknown types stay opaque."""
        return (
            (self.words[0] >> 24) & 15
            if self.message_type in (1, 2, 3, 4, 5, 13)
            else None
        )

    @property
    def sysex_format(self) -> Literal['sysex7', 'sysex8'] | None:
        if (self.words[0] >> 20) & 15 <= 3:
            if self.message_type == 3:
                return 'sysex7'
            if self.message_type == 5:
                return 'sysex8'
        return None


class OscMessage(Model):
    path: str
    types: str
    args: list[str | int | float | bool | None]

    @field_validator('args')
    @classmethod
    def bounded_integers(
        cls, value: list[str | int | float | bool | None]
    ) -> list[str | int | float | bool | None]:
        if any(type(v) is int and not MIN_INTEGER <= v <= MAX_INTEGER for v in value):
            raise ValueError('OSC integer argument exceeds the signed 64-bit domain')
        return value


class OscDecodeError(Model):
    error: str


class Endpoint(Model):
    host: str
    port: int = Field(ge=0, le=65535)


class OscEvent(Event):
    kind: Literal['osc'] = 'osc'
    data_b64: str
    direction: Literal['in', 'out']
    source_time: str | None = None
    endpoint: Endpoint | None = None
    decoded: list[OscMessage | OscDecodeError] = Field(default_factory=list)
    reason: str | None = None

    @field_validator('data_b64')
    @classmethod
    def packet_bytes(cls, value: str) -> str:
        try:
            base64.b64decode(value, validate=True)
        except binascii.Error as error:
            raise ValueError('OSC packet must be valid base64') from error
        return value


class KeyEvent(Event):
    kind: Literal['key'] = 'key'
    key: str = Field(min_length=1)
    action: Literal['press', 'release']
    text: str | None = None
    modifiers: list[str] = Field(default_factory=list)
    repeat: bool = False


class Trigger(Event):
    kind: Literal['trigger'] = 'trigger'
    part: Identifier
    trigger_id: Identifier
    key: int = Field(strict=True)
    velocity: float = Field(default=1, strict=True, ge=0, le=1)
    pitch_hz: Annotated[float | None, units.unit_validator('hertz')] = Field(
        default=None, strict=True, gt=0
    )
    controls: dict[Identifier, Annotated[float, Field(strict=True, ge=-1, le=1)]] = (
        Field(default_factory=dict)
    )


class Release(Event):
    kind: Literal['release'] = 'release'
    part: Identifier
    trigger_id: Identifier


class KeyPressure(Event):
    """Set the normalized pressure of a key in one part."""

    kind: Literal['key_pressure'] = 'key_pressure'
    part: Identifier
    key: int = Field(strict=True)
    value: UnitInterval


class ControlChange(Event):
    kind: Literal['control_change'] = 'control_change'
    control: Identifier
    value: float = Field(strict=True, ge=-1, le=1)
    scope: Literal['instrument', 'part', 'trigger']
    part: Identifier | None = None
    trigger_id: Identifier | None = None

    @model_validator(mode='after')
    def addressed_scope(self) -> Self:
        if self.scope == 'instrument':
            if self.part is not None or self.trigger_id is not None:
                raise ValueError('Instrument controls have no part or trigger_id')
        elif self.part is None:
            raise ValueError('Part and trigger controls require part')
        if self.scope == 'trigger':
            if self.trigger_id is None:
                raise ValueError('Trigger controls require trigger_id')
        elif self.trigger_id is not None:
            raise ValueError('trigger_id is only allowed for trigger controls')
        return self


class LFOChange(Event):
    """Change one instrument-scoped named LFO at an exact performance tick."""

    kind: Literal['lfo_change'] = 'lfo_change'
    name: Identifier
    action: Literal['reset', 'rate', 'pause', 'resume', 'reverse', 'seek', 'shift']
    rate: float | None = Field(default=None, ge=0)
    position: float | None = Field(default=None, ge=0, le=1)
    offset: float | None = Field(default=None, allow_inf_nan=False)

    @model_validator(mode='after')
    def rate_payload(self) -> Self:
        if (self.action == 'rate') != (self.rate is not None):
            raise ValueError('only LFO rate changes require a rate')
        if (self.action == 'seek') != (self.position is not None):
            raise ValueError('only LFO seek changes require a position')
        if (self.action == 'shift') != (self.offset is not None):
            raise ValueError('only LFO shift changes require an offset')
        return self


class EnvelfoChange(Event):
    """Control named Envelfos or amplitude envelopes owned by one trigger."""

    kind: Literal['envelfo_change'] = 'envelfo_change'
    target: Literal['envelfo', 'envelope'] = 'envelfo'
    name: Identifier | None = None
    op: Identifier | None = None
    part: Identifier
    trigger_id: Identifier
    action: Literal['pause', 'resume', 'reverse', 'seek', 'shift', 'advance']
    position: float | None = Field(default=None, ge=0, le=1)
    offset: float | None = Field(default=None, allow_inf_nan=False)
    quantize_beats: Annotated[
        Rational | None, units.unit_validator('beat', exact=True)
    ] = Field(default=None, gt=0)

    @model_validator(mode='after')
    def seek_payload(self) -> Self:
        if self.target == 'envelfo' and (self.name is None or self.op is not None):
            raise ValueError('named Envelfo commands require name and forbid op')
        if self.target == 'envelope' and self.name is not None:
            raise ValueError('envelope commands use optional op, not name')
        if (self.action == 'seek') != (self.position is not None):
            raise ValueError('only Envelfo seek changes require a position')
        if (self.action == 'shift') != (self.offset is not None):
            raise ValueError('only Envelfo shift changes require an offset')
        return self


PerformanceEvent = Annotated[
    Trigger | Release | KeyPressure | ControlChange | LFOChange | EnvelfoChange,
    Field(discriminator='kind'),
]
StoredEvent = Annotated[
    MidiEvent
    | UmpEvent
    | OscEvent
    | KeyEvent
    | Trigger
    | Release
    | KeyPressure
    | ControlChange
    | LFOChange
    | EnvelfoChange,
    Field(discriminator='kind'),
]


_UMP_WORD_COUNTS = (1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4)
