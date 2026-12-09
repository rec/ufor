"""Resolve directional file loop points from a render callback's controls."""

from struct import pack, unpack
from typing import Annotated, Self

from pydantic import Field, model_validator

from ..base import Frame, Identifier, Model
from ..control import Polarity
from ..number import MAX_INTEGER
from .controls import ControlDeclaration
from .enums import Direction, LoopCrossfadeMode
from .playback import Loop, Slice


class ResolvedLoopPoints(Model):
    """A physical half-open loop and pre-entry fade for one callback."""

    start_frame: Frame
    end_frame: Frame
    pre_entry_fade_frames: Frame

    @model_validator(mode='after')
    def nonempty(self) -> Self:
        if self.end_frame <= self.start_frame:
            raise ValueError('Resolved loop end must exceed its start')
        return self


class CallbackLoopControls(Model):
    """Scale loop points by the final values retained in a render callback."""

    start_depths: dict[
        Identifier, Annotated[int, Field(strict=True, ge=-(2**53), le=2**53)]
    ] = Field(default_factory=dict)
    end_depths: dict[
        Identifier, Annotated[int, Field(strict=True, ge=-(2**53), le=2**53)]
    ] = Field(default_factory=dict)
    pre_entry_fade_frames: Frame = Field(default=0, le=MAX_INTEGER)

    @model_validator(mode='after')
    def has_controls(self) -> Self:
        if not (self.start_depths or self.end_depths):
            raise ValueError('Callback loop points require at least one control')
        return self

    def validate_slice(
        self,
        source: Slice,
        direction: Direction,
        declarations: dict[Identifier, ControlDeclaration],
    ) -> None:
        _directional_loop(source, direction)
        for name in self.start_depths.keys() | self.end_depths.keys():
            if (
                name not in declarations
                or declarations[name].polarity != Polarity.unipolar
            ):
                raise ValueError(
                    f'Callback loop points require a declared unipolar control: {name}'
                )

    def resolve(
        self,
        source: Slice,
        direction: Direction,
        asset_frames: int,
        values: dict[Identifier, float],
    ) -> ResolvedLoopPoints:
        """Resolve bounds without changing the voice's position."""
        loop = _directional_loop(source, direction)
        if asset_frames < source.end_frame:
            raise ValueError('Loop source exceeds decoded audio')

        def contribution(depths: dict[Identifier, int]) -> int:
            total = 0
            for name, depth in depths.items():
                value = values.get(name)
                if value is None or not 0 <= value <= 1:
                    raise ValueError(
                        f'Missing or out-of-range loop point control: {name}'
                    )
                total += int(_single(_single(depth) * _single(value)))
            return total

        backward = direction == Direction.backward
        if backward:
            start = asset_frames - loop.end_frame
            last = asset_frames - loop.start_frame - 1
            cap = asset_frames - source.start_frame - 1
        else:
            start = loop.start_frame
            last = loop.end_frame - 1
            cap = source.end_frame - 1
        start = min(cap, max(0, start + contribution(self.start_depths)))
        last = min(cap, max(start, last + contribution(self.end_depths)))
        fade = min(start, self.pre_entry_fade_frames)
        if backward:
            return ResolvedLoopPoints(
                start_frame=asset_frames - last - 1,
                end_frame=asset_frames - start,
                pre_entry_fade_frames=fade,
            )
        return ResolvedLoopPoints(
            start_frame=start, end_frame=last + 1, pre_entry_fade_frames=fade
        )


def _directional_loop(source: Slice, direction: Direction) -> Loop:
    loop = source.loop
    if (
        loop is None
        or direction == Direction.mirror
        or loop.direction != direction
        or (
            loop.crossfade_frames and loop.crossfade_mode != LoopCrossfadeMode.pre_entry
        )
    ):
        raise ValueError(
            'Callback loop points require matching directional traversal '
            'and a pre-entry fade'
        )
    return loop


def _single(value: float) -> float:
    return unpack('f', pack('f', value))[0]
