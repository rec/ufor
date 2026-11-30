"""Shared semantic lifecycle state for prepared instrument performances."""

from enum import StrEnum, auto
from typing import Annotated, Literal, Self

from pydantic import Field, model_validator
from reccy.configuration import units

from .base import Bipolar, Identifier, Model, Seconds, UnitInterval, unique
from .samples import enums


class RetirementCause(StrEnum):
    physical_release = auto()
    logical_release = auto()
    choke = auto()
    same_key = auto()
    voice_limit = auto()
    transport_stop = auto()


class TraceAction(Model):
    tick: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    ordinal: int = Field(ge=0, strict=True)


class TriggerContext(TraceAction):
    """Initialize one onset's controls before any of its voice starts."""

    kind: Literal['trigger_context'] = 'trigger_context'
    part: Identifier
    trigger_id: Identifier
    velocity: UnitInterval
    controls: dict[Identifier, Bipolar]
    key: int | None = Field(default=None, strict=True, exclude_if=lambda v: v is None)


class TriggerRelease(TraceAction):
    """Observe physical release independently of voice retirement or sustain."""

    kind: Literal['trigger_release'] = 'trigger_release'
    part: Identifier
    trigger_id: Identifier


class VoiceStart(TraceAction):
    kind: Literal['voice_start'] = 'voice_start'
    voice_id: Identifier
    part: Identifier
    trigger_id: Identifier | None
    template: Identifier
    key: int | None
    pitch_hz: Annotated[float | None, units.unit_validator('hertz')] = None
    envelfo_key: int = Field(
        default=0, strict=True, ge=0, lt=2**64, exclude_if=lambda v: v == 0
    )


class VoiceRetirement(TraceAction):
    kind: Literal['voice_retirement'] = 'voice_retirement'
    voice_id: Identifier
    cause: RetirementCause
    action: Literal['release', 'stop', 'fade']
    fade_seconds: Annotated[float | None, units.unit_validator('second')] = Field(
        default=None, strict=True, gt=0
    )
    release_time_constant_seconds: Seconds | None = Field(
        default=None, allow_inf_nan=False, exclude_if=lambda v: v is None
    )

    @model_validator(mode='after')
    def fade_duration(self) -> Self:
        if (self.action == 'fade') != (self.fade_seconds is not None):
            raise ValueError('only fade retirement requires fade_seconds')
        if self.release_time_constant_seconds is not None and (
            self.cause != RetirementCause.choke or self.action != 'release'
        ):
            raise ValueError(
                'release_time_constant_seconds is only allowed for choke releases'
            )
        return self


class ControlObservation(TraceAction):
    kind: Literal['control'] = 'control'
    control: Identifier
    value: float
    scope: Literal['instrument', 'part', 'trigger']
    part: Identifier | None = None
    trigger_id: Identifier | None = None


class KeyPressureObservation(TraceAction):
    """Update a trigger control for voices belonging to one part and key."""

    kind: Literal['key_pressure'] = 'key_pressure'
    part: Identifier
    key: int = Field(strict=True)
    control: Identifier
    value: UnitInterval


class LFOObservation(TraceAction):
    kind: Literal['lfo'] = 'lfo'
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


class EnvelfoObservation(TraceAction):
    kind: Literal['envelfo'] = 'envelfo'
    target: Literal['envelfo', 'envelope'] = 'envelfo'
    name: Identifier | None = None
    op: Identifier | None = None
    part: Identifier
    trigger_id: Identifier
    action: Literal['pause', 'resume', 'reverse', 'seek', 'shift', 'advance']
    position: float | None = Field(default=None, ge=0, le=1)
    offset: float | None = Field(default=None, allow_inf_nan=False)

    @model_validator(mode='after')
    def seek_payload(self) -> Self:
        if self.target == 'envelfo' and (self.name is None or self.op is not None):
            raise ValueError('named Envelfo commands require name and forbid op')
        if self.target == 'envelope' and self.name is not None:
            raise ValueError('envelope commands use optional op, not name')
        if (self.action == 'seek') != (self.position is not None):
            raise ValueError('only Envelfo seek observations require a position')
        if (self.action == 'shift') != (self.offset is not None):
            raise ValueError('only Envelfo shift observations require an offset')
        return self


class Diagnostic(TraceAction):
    kind: Literal['diagnostic'] = 'diagnostic'
    code: Identifier
    message: str


class ActiveVoice(Model):
    voice_id: Identifier
    part: Identifier
    trigger_id: Identifier | None
    template: Identifier
    key: int | None
    template_trigger: enums.TriggerKind = enums.TriggerKind.start
    choke_group: Identifier | None = None


class ActiveTrigger(Model):
    part: Identifier
    trigger_id: Identifier
    key: int
    velocity: float
    pitch_hz: Annotated[float | None, units.unit_validator('hertz')] = None
    templates: list[Identifier] = Field(default_factory=list)
    logical_release_templates: list[Identifier] = Field(
        default_factory=list, exclude_if=lambda v: not v
    )
    release_velocity: float | None = Field(
        default=None, strict=True, ge=0, le=1, exclude_if=lambda v: v is None
    )
    physically_released: bool = False
    logical_released: bool = False


class LifecycleSnapshot(Model):
    tick: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    ordinal: int = Field(ge=0, strict=True)
    voices: list[ActiveVoice] = Field(default_factory=list)
    triggers: list[ActiveTrigger] = Field(default_factory=list)

    @model_validator(mode='after')
    def unique_voice_ids(self) -> Self:
        unique((v.voice_id for v in self.voices), 'active voice ID')
        return self
