"""Portable descriptions of one host's contribution to a performance."""

from typing import Literal, Self

from pydantic import Field, field_validator, model_validator

from .assets import ContentIdentity, RelativeFileLocation
from .base import Identifier, Model, Text, unique
from .observations import PlaybackObservation, validate_order
from .time import ClockObservation, Timebase, convert_tick


class ContributionFile(Model):
    """A session directory or a single file relative to the contribution."""

    path: str
    role: Literal['session', 'score', 'asset', 'observation', 'capture', 'render']
    content: ContentIdentity | None = None

    @field_validator('path')
    @classmethod
    def relative(cls, value: str) -> str:
        return RelativeFileLocation(path=value).path

    @model_validator(mode='after')
    def file_identity(self) -> Self:
        if self.role == 'session' and self.content is not None:
            raise ValueError('a session directory has no single content identity')
        return self


class PlaybackSegment(Model):
    """Elapsed events in one clock segment, with an optional measured anchor."""

    timebase: Timebase
    events: list[PlaybackObservation]
    anchor: ClockObservation | None = None
    session_timebase: Timebase | None = None

    @model_validator(mode='after')
    def coordinates(self) -> Self:
        validate_order(self.events, 'playback')
        if self.anchor is None:
            if self.session_timebase is not None:
                raise ValueError('session timebase requires an anchor')
        elif (
            self.anchor.source.timebase != self.timebase.name
            or self.session_timebase is None
            or self.anchor.session.timebase != self.session_timebase.name
        ):
            raise ValueError('anchor timebases must match the segment')
        return self

    def session_ticks(self) -> list[int] | None:
        """Map elapsed positions within this segment if anchored."""
        if self.anchor is None or self.session_timebase is None:
            return None
        return [
            self.anchor.session.tick
            + convert_tick(
                e.tick - self.anchor.source.tick, self.timebase, self.session_timebase
            )
            for e in self.events
        ]


class Contribution(Model):
    """One host run. External dependencies are labels, never connection details."""

    version: Literal[1]
    host: Identifier
    run: Text
    files: list[ContributionFile] = Field(default_factory=list)
    playback: list[PlaybackSegment] = Field(default_factory=list)
    external: list[Text] = Field(default_factory=list)

    @field_validator('version', mode='before')
    @classmethod
    def integer_version(cls, value: object) -> int:
        if type(value) is not int:
            raise ValueError('version must be integer 1')
        return value

    @model_validator(mode='after')
    def check_entries(self) -> Self:
        if not (self.files or self.playback or self.external):
            raise ValueError('empty contribution')
        unique((f.path for f in self.files), 'contribution path')
        return self
