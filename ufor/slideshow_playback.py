"""Evaluate slideshow navigation and the logical presentation timeline."""

from collections.abc import Sequence
from enum import StrEnum, auto
from itertools import groupby
from typing import Literal, Self

from pydantic import Field, model_validator

from .base import Identifier, Model
from .number import MAX_INTEGER
from .slideshow import (
    Advance,
    RunEvent,
    Slideshow,
    SlideshowRun,
    Transition,
    VisualKind,
)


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


class PlaybackAction(StrEnum):
    next = auto()
    back = auto()
    hold = auto()
    cue = auto()


class PlaybackCommand(Model, frozen=True):
    tick: int = Field(strict=True, ge=0, le=MAX_INTEGER)
    action: PlaybackAction
    cue: Identifier | None = None

    @model_validator(mode='after')
    def cue_name(self) -> Self:
        if (self.action == PlaybackAction.cue) != (self.cue is not None):
            raise ValueError('a cue command requires exactly one cue name')
        return self


class TransitionPlayback(Model, frozen=True):
    kind: Literal['crossfade', 'wipe']
    outgoing: Identifier
    outgoing_tick: int
    elapsed: int
    duration: int


class SlideshowPlayback(StillPlayback):
    local_tick: int | None
    score_tick: int | None
    waiting: bool
    next_boundary: int | None
    transition: TransitionPlayback | None


def evaluate_still_run(
    show: Slideshow, commands: Sequence[StillCommand], through: int
) -> StillPlayback:
    """Evaluate from tick zero through an inclusive run tick."""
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

    result = _evaluate(show, commands, through)
    return StillPlayback(
        item=result.item, held=result.held, deadline=result.deadline, run=result.run
    )


def evaluate_slideshow(
    show: Slideshow, commands: Sequence[PlaybackCommand], through: int
) -> SlideshowPlayback:
    """Evaluate visual playback from tick zero through an inclusive run tick."""
    if not show.items:
        raise ValueError('playback requires at least one slide')
    timed = {
        t.outgoing: t for t in show.transitions if t.kind != 'cut' and t.duration > 0
    }
    incoming = 0
    origins: list[int] = []
    origin = 0
    for item in show.items:
        if item.visual_kind == VisualKind.video and (
            item.source_start is None
            or item.source_end is None
            or item.source_end - item.source_start != item.duration
        ):
            raise ValueError(
                f'{item.name}: video source range must span the slide duration'
            )
        transition = timed.get(item.name)
        outgoing = (
            transition.duration
            if transition is not None
            and (item.advance or show.default_advance) == Advance.automatic
            else 0
        )
        if incoming + outgoing > item.duration:
            raise ValueError(f'{item.name}: timed transitions overlap on this slide')
        end = origin + item.duration
        if end > MAX_INTEGER:
            raise ValueError(
                'authored slideshow position exceeds the signed 64-bit range'
            )
        origins.append(origin)
        origin = end - outgoing
        incoming = outgoing
    return _evaluate(show, commands, through, timed, origins)


def _evaluate(
    show: Slideshow,
    commands: Sequence[StillCommand | PlaybackCommand],
    through: int,
    transitions: dict[str, Transition] | None = None,
    origins: list[int] | None = None,
) -> SlideshowPlayback:
    if type(through) is not int or not 0 <= through <= MAX_INTEGER:
        raise ValueError('run tick must be a nonnegative signed 64-bit integer')
    timeline = _Timeline(show, transitions or {})
    previous = 0
    for tick, group in groupby(commands, key=lambda command: command.tick):
        if not previous <= tick <= through:
            raise ValueError('commands must be ordered within the run interval')
        timeline.expire(tick - 1)
        for command in group:
            timeline.apply(command)
        previous = tick
    timeline.expire(through)
    return timeline.snapshot(through, origins)


class _Timeline:
    def __init__(self, show: Slideshow, transitions: dict[str, Transition]) -> None:
        self.show = show
        self.transitions = transitions
        self.index: int | None = None
        self.started = 0
        self.held_at: int | None = None
        self.deadline: int | None = None
        self.remaining: int | None = None
        self.overlap: Transition | None = None
        self.events: list[RunEvent] = []
        self.enter(0, 0)

    def enter(self, index: int, tick: int, overlap: Transition | None = None) -> None:
        self.index = index
        self.started = tick
        self.held_at = None
        self.remaining = None
        self.overlap = overlap
        item = self.show.items[index]
        outgoing = self.transitions.get(item.name)
        self.deadline = (
            _deadline(tick, item.duration - (outgoing.duration if outgoing else 0))
            if (item.advance or self.show.default_advance) == Advance.automatic
            else None
        )
        self.observe(tick, 'enter', index)

    def observe(
        self,
        tick: int,
        action: Literal['enter', 'advance', 'back', 'hold', 'cue', 'transition'],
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
        self, index: int, tick: int, detail: Literal['automatic', 'next', 'cue']
    ) -> None:
        target = index + 1
        if target == len(self.show.items):
            self.observe(tick, 'advance', index, detail)
            self.index = None
            self.deadline = None
            self.held_at = None
            self.remaining = None
        else:
            self.observe(tick, 'advance', target, detail)
            overlap = (
                self.transitions.get(self.show.items[index].name)
                if detail == 'automatic'
                else None
            )
            self.enter(target, tick, overlap)
            if overlap is not None:
                self.observe(tick, 'transition', target, overlap.kind)

    def expire(self, through: int) -> None:
        while self.deadline is not None and self.deadline <= through:
            assert self.index is not None
            self.advance(self.index, self.deadline, 'automatic')

    def apply(self, command: StillCommand | PlaybackCommand) -> None:
        if (index := self.index) is None:
            return
        tick = command.tick
        match command.action:
            case PlaybackAction.next:
                self.advance(index, tick, 'next')
            case PlaybackAction.back:
                if index > 0:
                    self.observe(tick, 'back', index - 1)
                    self.enter(index - 1, tick)
            case PlaybackAction.hold:
                if self.held_at is not None:
                    self.started += tick - self.held_at
                    self.held_at = None
                    if self.remaining is not None:
                        self.deadline = _deadline(tick, self.remaining)
                    self.remaining = None
                else:
                    self.held_at = tick
                    if self.deadline is not None:
                        self.remaining = self.deadline - tick
                        self.deadline = None
                self.observe(
                    tick, 'hold', index, 'on' if self.held_at is not None else 'off'
                )
            case PlaybackAction.cue:
                assert isinstance(command, PlaybackCommand)
                item = self.show.items[index]
                if command.cue == item.cue:
                    self.observe(tick, 'cue', index, command.cue)
                    self.advance(index, tick, 'cue')

    def snapshot(self, tick: int, origins: list[int] | None) -> SlideshowPlayback:
        item = self.show.items[self.index] if self.index is not None else None
        local_tick = None
        score_tick = None
        waiting = False
        next_boundary = self.deadline
        transition = None
        if item is not None:
            position = self.held_at if self.held_at is not None else tick
            local_tick = min(position - self.started, item.duration)
            if origins is not None:
                assert self.index is not None
                score_tick = origins[self.index] + local_tick
            manual = (item.advance or self.show.default_advance) != Advance.automatic
            waiting = manual and local_tick == item.duration
            boundaries = [next_boundary] if next_boundary is not None else []
            if self.held_at is None and manual and not waiting:
                wait_at = self.started + item.duration
                if wait_at <= MAX_INTEGER:
                    boundaries.append(wait_at)
            if (
                (overlap := self.overlap) is not None
                and overlap.kind != 'cut'
                and local_tick < overlap.duration
            ):
                assert self.index is not None
                outgoing = self.show.items[self.index - 1]
                transition = TransitionPlayback(
                    kind=overlap.kind,
                    outgoing=outgoing.name,
                    outgoing_tick=outgoing.duration - overlap.duration + local_tick,
                    elapsed=local_tick,
                    duration=overlap.duration,
                )
                if self.held_at is None:
                    boundaries.append(_deadline(self.started, overlap.duration))
            next_boundary = min(boundaries, default=None)
        return SlideshowPlayback(
            item=item.name if item is not None else None,
            held=self.held_at is not None,
            deadline=self.deadline,
            local_tick=local_tick,
            score_tick=score_tick,
            waiting=waiting,
            next_boundary=next_boundary,
            transition=transition,
            run=SlideshowRun(events=self.events),
        )


def _deadline(tick: int, duration: int) -> int:
    deadline = tick + duration
    if deadline > MAX_INTEGER:
        raise ValueError('slideshow deadline exceeds the signed 64-bit tick range')
    return deadline
