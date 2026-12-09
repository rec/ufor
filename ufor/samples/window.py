"""Resolve the file interval captured by a sampler note-on."""

from typing import Annotated, Literal, Self

from pydantic import Field, model_validator

from ..base import Frame, Identifier, Model, PositiveSeconds
from ..control import Polarity
from ..number import MAX_INTEGER
from .controls import ControlDeclaration
from .enums import Direction, LoopMode
from .playback import Slice


class SourceWindow(Model):
    """An absolute half-open playback interval and optional held loop exit."""

    start_frame: Frame
    end_frame: Frame
    terminal_frame: Frame | None = Field(default=None, exclude_if=lambda v: v is None)

    @model_validator(mode='after')
    def ordered(self) -> Self:
        if self.start_frame >= self.end_frame:
            raise ValueError('Source window end must exceed its start')
        return self


class SourceWindowControls(Model):
    """Offset and end depths in playback-order frames, relative to the slice."""

    offset_frames: Frame = Field(default=0, le=MAX_INTEGER)
    offset_depths: dict[
        Identifier, Annotated[int, Field(strict=True, ge=-(2**53), le=2**53)]
    ] = Field(default_factory=dict)
    end_depths: dict[
        Identifier, Annotated[int, Field(strict=True, ge=-(2**53), le=2**53)]
    ] = Field(default_factory=dict)
    empty_policy: Literal['reject', 'choke_only'] = Field(
        default='reject', exclude_if=lambda v: v == 'reject'
    )
    loop_policy: Literal[
        'unlooped', 'preserve_continuous', 'capture_containing_loop'
    ] = Field(default='unlooped', exclude_if=lambda v: v == 'unlooped')
    loop_exit_release_time_constant_seconds: PositiveSeconds | None = Field(
        default=None, exclude_if=lambda v: v is None
    )

    @property
    def captures_onset(self) -> bool:
        """Whether the renderer needs a captured file interval at each onset."""
        return (
            self.loop_policy != 'preserve_continuous'
            or self.offset_frames != 0
            or bool(self.offset_depths)
        )

    @property
    def preserves_playback_end(self) -> bool:
        """Whether the onset window preserves the authored end while looping."""
        return (
            self.loop_policy == 'preserve_continuous'
            or self.loop_exit_release_time_constant_seconds is not None
        )

    def validate_slice(
        self,
        source: Slice,
        declarations: dict[Identifier, ControlDeclaration],
        direction: Direction = Direction.forward,
    ) -> None:
        for name in self.offset_depths.keys() | self.end_depths.keys():
            if name not in declarations:
                raise ValueError(f'Unknown source window control: {name}')
        loop = source.loop
        hold_on_exit = self.loop_exit_release_time_constant_seconds is not None
        if hold_on_exit and (
            self.loop_policy != 'capture_containing_loop'
            or loop is None
            or (loop.mode == LoopMode.through_release and loop.repeat_count is None)
        ):
            raise ValueError(
                'A held loop exit requires a sustain or finite loop window'
            )
        if self.loop_policy == 'unlooped' and (
            loop is not None or direction == Direction.mirror
        ):
            raise ValueError(
                'Source window controls require directional unlooped '
                'playback when capturing an onset interval'
            )
        preserve_end = self.loop_policy == 'preserve_continuous'
        if preserve_end:
            if (
                loop is None
                or direction == Direction.mirror
                or loop.direction != direction
                or loop.mode != LoopMode.through_release
                or loop.repeat_count is not None
                or not (self.captures_onset or self.end_depths)
                or self.empty_policy != 'reject'
            ):
                raise ValueError(
                    'Continuous source windows require bounds and '
                    'an indefinite directional loop matching playback through release'
                )
            if not self.captures_onset:
                return
        extent = source.end_frame - source.start_frame
        latest_start = self.offset_frames + sum(
            max(0, d) for d in self.offset_depths.values()
        )
        earliest_end = extent + sum(min(0, d) for d in self.end_depths.values())
        if self.loop_policy != 'unlooped':
            if (
                loop is None
                or direction == Direction.mirror
                or loop.direction != direction
            ):
                raise ValueError(
                    'Captured loop windows require a directional loop matching playback'
                )
            if self.empty_policy != 'reject':
                raise ValueError(
                    'Captured loop windows require the reject empty policy'
                )
            if direction == Direction.backward:
                loop_start = source.end_frame - loop.end_frame
                loop_end = source.end_frame - loop.start_frame
            else:
                loop_start = loop.start_frame - source.start_frame
                loop_end = loop.end_frame - source.start_frame
            if hold_on_exit and earliest_end < 1:
                raise ValueError(
                    'A held loop exit requires a terminal frame in the slice'
                )
            if latest_start > loop_start or (
                not (preserve_end or hold_on_exit) and earliest_end < loop_end
            ):
                raise ValueError('Source window controls can exclude part of the loop')
        elif self.empty_policy == 'reject' and latest_start >= earliest_end:
            raise ValueError('Source window controls can produce an empty interval')

    def capture(
        self,
        source: Slice,
        direction: Direction,
        declarations: dict[Identifier, ControlDeclaration],
        controls: dict[Identifier, float],
    ) -> SourceWindow | None:
        """Capture the onset interval, or no playable source if it is empty."""
        if not self.captures_onset:
            raise ValueError(
                'Continuous source window policy retains the authored slice'
            )

        def contribution(name: Identifier, depth: int) -> int:
            value = controls[name]
            if declarations[name].polarity == Polarity.bipolar:
                value = (value + 1) / 2
            return int(depth * value)

        extent = source.end_frame - source.start_frame
        start = max(
            0,
            self.offset_frames
            + sum(contribution(n, d) for n, d in self.offset_depths.items()),
        )
        end = extent
        if self.loop_policy != 'preserve_continuous':
            end = min(
                extent,
                extent + sum(contribution(n, d) for n, d in self.end_depths.items()),
            )
        terminal_frame = None
        if self.loop_exit_release_time_constant_seconds is not None:
            if direction == Direction.backward:
                terminal_frame = source.end_frame - end
            else:
                terminal_frame = source.start_frame + end - 1
            end = extent
        if start >= end:
            return None
        if direction == Direction.backward:
            return SourceWindow(
                start_frame=source.end_frame - end,
                end_frame=source.end_frame - start,
                terminal_frame=terminal_frame,
            )
        return SourceWindow(
            start_frame=source.start_frame + start,
            end_frame=source.start_frame + end,
            terminal_frame=terminal_frame,
        )
