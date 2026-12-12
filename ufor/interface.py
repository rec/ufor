"""Public composition interfaces and direct references, without file access."""

from enum import StrEnum, auto
from pathlib import PurePosixPath, PureWindowsPath
from typing import TYPE_CHECKING, Annotated, Literal, Self
from urllib.parse import urlsplit

from pydantic import Field, StrictInt, field_validator, model_validator
from reccy.configuration import units

from .base import Identifier, Model, unique
from .control import Scope
from .lights import LightType
from .modulation import Target, Unit
from .recursive import RecursiveModel
from .score import Score
from .selector import parse_selector
from .streams import AudioType
from .time import Timebase

if TYPE_CHECKING:
    from .score_types import ScoreValue


class ScoreReference(Model):
    path: str | None = Field(default=None, min_length=1)
    selector: str | None = None
    sha256: str | None = Field(default=None, pattern=r'^[0-9a-f]{64}$')

    @field_validator('path')
    @classmethod
    def relative_path(cls, value: str | None) -> str | None:
        if value is None:
            return value
        if (
            PurePosixPath(value).is_absolute()
            or PureWindowsPath(value).drive
            or urlsplit(value).scheme
            or '\\' in value
            or str(PurePosixPath(value)) == '.'
        ):
            raise ValueError('score path must be a relative POSIX score path')
        return value

    @field_validator('selector')
    @classmethod
    def canonical_selector(cls, value: str | None) -> str | None:
        return None if value is None else str(parse_selector(value))

    @model_validator(mode='after')
    def one_selection(self) -> Self:
        if (self.path is None) == (self.selector is None):
            raise ValueError('ScoreReference requires exactly one path or selector')
        return self

    @property
    def key(self) -> str:
        return self.path if self.path is not None else f'selector:{self.selector}'


class OutputSelection(Model):
    part: Identifier
    output: Identifier


class InputSelection(Model):
    part: Identifier
    input: Identifier


class Part(RecursiveModel):
    name: Identifier
    score: 'ScoreReference | ScoreValue'
    parameters: dict[Identifier, float | str] = Field(default_factory=dict)


class Connection(Model):
    source: OutputSelection
    destination: InputSelection


class EventType(Model):
    family: Literal['event'] = 'event'
    timebase: Identifier
    kinds: list[
        Literal[
            'midi',
            'ump',
            'osc',
            'key',
            'trigger',
            'release',
            'key_pressure',
            'control_change',
            'lfo_change',
            'envelfo_change',
        ]
    ] = Field(min_length=1)

    @model_validator(mode='after')
    def distinct_kinds(self) -> Self:
        unique(self.kinds, 'event kind')
        return self


class ControlType(Model):
    """A scalar control curve expressed at an exact native tick rate."""

    family: Literal['control'] = 'control'
    timebase: Identifier
    quantity: Literal['gain', 'frequency', 'gate', 'pan', 'effect']
    unit: Unit
    scope: Scope


class NormalizeMode(StrEnum):
    none = auto()
    limit = auto()
    normalize = auto()


class StreamBinding(Model):
    stream: Identifier
    channels: list[StrictInt] | None = None

    @model_validator(mode='after')
    def ordered_channels(self) -> Self:
        if self.channels is not None and (
            not self.channels
            or self.channels[0] < 0
            or self.channels != list(range(self.channels[0], self.channels[-1] + 1))
        ):
            raise ValueError(
                'selected channels must be nonempty, consecutive and nonnegative'
            )
        return self


class SequenceBinding(Model):
    sequence: Literal[True] = True


class PerformanceBinding(Model):
    performance: Literal[True] = True


class AudioBinding(Model):
    audio: Literal[True] = True


class LightBinding(Model):
    light: Literal[True] = True


class ControlBinding(Model):
    control: Literal[True] = True


class MixBinding(Model):
    track: Identifier | None = None
    bus: Identifier | None = None
    route: Identifier | None = None
    tap: Literal['pre_effect', 'post_effect'] = 'post_effect'
    start: Annotated[int | None, units.unit_validator('tick')] = Field(
        default=None, ge=0, strict=True
    )
    end: Annotated[int | None, units.unit_validator('tick')] = Field(
        default=None, gt=0, strict=True
    )
    gain: float = 1.0
    normalize: NormalizeMode = NormalizeMode.none

    @model_validator(mode='after')
    def source_and_extent(self) -> Self:
        if (self.track is None) == (self.bus is None):
            raise ValueError('mix binding requires exactly one track or bus')
        if self.route is not None and (self.bus is None or self.tap != 'post_effect'):
            raise ValueError(
                'route outputs require their destination bus and no tap override'
            )
        if self.end is not None and self.end <= (self.start or 0):
            raise ValueError('output end must exceed start')
        return self


class Input(Model):
    name: Identifier
    stream: AudioType | EventType | LightType
    binding: PerformanceBinding | InputSelection


class Output(Model):
    name: Identifier
    stream: AudioType | EventType | LightType | ControlType
    binding: (
        StreamBinding
        | SequenceBinding
        | AudioBinding
        | LightBinding
        | ControlBinding
        | MixBinding
        | OutputSelection
    )


class ParameterExport(Model):
    name: Identifier
    binding: Target
    minimum: float | str | None = None
    maximum: float | str | None = None
    default: float | str | None = None

    @model_validator(mode='after')
    def ordered_range(self) -> Self:
        if (
            self.minimum is not None
            and self.maximum is not None
            and not isinstance(self.minimum, str)
            and not isinstance(self.maximum, str)
            and self.minimum > self.maximum
        ):
            raise ValueError('parameter minimum exceeds maximum')
        return self


class InterfaceScore(Score):
    timebases: list[Timebase] = Field(default_factory=list)
    inputs: list[Input] = Field(default_factory=list)
    outputs: list[Output] = Field(default_factory=list)
    parameters: list[ParameterExport] = Field(default_factory=list)

    @model_validator(mode='after')
    def public_interface(self) -> Self:
        unique((t.name for t in self.timebases), 'timebase name')
        unique((p.name for p in self.inputs), 'input name')
        unique((p.name for p in self.outputs), 'output name')
        unique((p.name for p in self.parameters), 'parameter name')
        unique((p.binding for p in self.parameters), 'parameter binding')
        clocks = {t.name for t in self.timebases}
        if any(p.stream.timebase not in clocks for p in [*self.inputs, *self.outputs]):
            raise ValueError('public input/output references an unknown timebase')
        return self
