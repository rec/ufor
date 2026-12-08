"""Evaluate the logical timeline of a still-image slideshow."""

from collections.abc import Sequence
from enum import StrEnum, auto
from itertools import groupby
from typing import Literal

from pydantic import Field

from .base import Identifier, Model
from .number import MAX_INTEGER
from .slideshow import Advance, RunEvent, Slideshow, SlideshowRun, VisualKind


class StillAction(StrEnum):
    next = auto()
    back = auto()
    hold = auto()


class StillCommand(Model, frozen=True):
    tick: int = Field(strict=True, ge=0, le=MAX_INTEGER)
    action: StillAction


class StillPlayback(Model, frozen=True):
    item: Identifier | None
    held: bool
    deadline: int | None
    run: SlideshowRun


def evaluate_still_run(
    show: Slideshow, commands: Sequence[StillCommand], through: int
) -> StillPlayback:
    """Evaluate from tick zero through an inclusive run tick."""
    if type(through) is not int or not 0 <= through <= MAX_INTEGER:
        raise ValueError('run tick must be a nonnegative signed 64-bit integer')
    if (
        not show.items
        or show.accompaniment is not None
        or show.captions
        or any(t.kind != 'cut' for t in show.transitions)
        or any(
            i.visual_kind != VisualKind.image
            or i.duration <= 0
            or (i.advance or show.default_advance) == Advance.cue
            for i in show.items
        )
    ):
        raise ValueError(
            'still playback requires images, cuts, and automatic or manual advance'
        )

    timeline = _Timeline(show)
    previous = 0
    for tick, group in groupby(commands, key=lambda command: command.tick):
        if not previous <= tick <= through:
            raise ValueError('commands must be ordered within the run interval')
        timeline.expire(tick - 1)
        for command in group:
            timeline.apply(command)
        previous = tick
    timeline.expire(through)
    return StillPlayback(
        item=show.items[timeline.index].name if timeline.index is not None else None,
        held=timeline.held,
        deadline=timeline.deadline,
        run=SlideshowRun(events=timeline.events),
    )


class _Timeline:
    def __init__(self, show: Slideshow) -> None:
        self.show = show
        self.index: int | None = None
        self.held = False
        self.deadline: int | None = None
        self.remaining: int | None = None
        self.events: list[RunEvent] = []
        self.enter(0, 0)

    def enter(self, index: int, tick: int) -> None:
        self.index = index
        self.held = False
        self.remaining = None
        item = self.show.items[index]
        self.deadline = (
            _deadline(tick, item.duration)
            if (item.advance or self.show.default_advance) == Advance.automatic
            else None
        )
        self.observe(tick, 'enter', index)

    def observe(
        self,
        tick: int,
        action: Literal['enter', 'advance', 'back', 'hold'],
        index: int,
        detail: str | None = None,
    ) -> None:
        self.events.append(
            RunEvent(
                tick=tick,
                ordinal=len(self.events),
                action=action,
                item=self.show.items[index].name,
                detail=detail,
            )
        )

    def advance(
        self, index: int, tick: int, detail: Literal['automatic', 'next']
    ) -> None:
        target = index + 1
        if target == len(self.show.items):
            self.observe(tick, 'advance', index, detail)
            self.index = None
            self.deadline = None
            self.held = False
            self.remaining = None
        else:
            self.observe(tick, 'advance', target, detail)
            self.enter(target, tick)

    def expire(self, through: int) -> None:
        while self.deadline is not None and self.deadline <= through:
            assert self.index is not None
            self.advance(self.index, self.deadline, 'automatic')

    def apply(self, command: StillCommand) -> None:
        if (index := self.index) is None:
            return
        tick = command.tick
        match command.action:
            case StillAction.next:
                self.advance(index, tick, 'next')
            case StillAction.back:
                if index > 0:
                    self.observe(tick, 'back', index - 1)
                    self.enter(index - 1, tick)
            case StillAction.hold:
                if self.held:
                    if self.remaining is not None:
                        self.deadline = _deadline(tick, self.remaining)
                    self.remaining = None
                elif self.deadline is not None:
                    self.remaining = self.deadline - tick
                    self.deadline = None
                self.held = not self.held
                self.observe(tick, 'hold', index, 'on' if self.held else 'off')


def _deadline(tick: int, duration: int) -> int:
    deadline = tick + duration
    if deadline > MAX_INTEGER:
        raise ValueError('slideshow deadline exceeds the signed 64-bit tick range')
    return deadline
