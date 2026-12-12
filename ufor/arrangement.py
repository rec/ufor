from graphlib import CycleError, TopologicalSorter
from typing import Annotated, Literal, Self

from pydantic import Field, ValidationInfo, model_validator
from reccy.configuration import units

from . import audio_effects
from .base import Frame, Identifier, Model, unique
from .interface import (
    Connection,
    Input,
    InputSelection,
    InterfaceScore,
    MixBinding,
    OutputSelection,
    Part,
)
from .recursive import RecursiveModel
from .streams import AudioType, FileDestination
from .time import Timebase


class Track(Model):
    name: Identifier
    stream: AudioType
    effects: audio_effects.EffectGraph | None = None
    pan: float = Field(default=0, ge=-1, le=1)


class Bus(Track):
    gain: float = 1.0
    is_return: bool = False


class Cue(Model):
    name: Identifier
    start: Frame
    end: Frame

    @model_validator(mode='after')
    def ordered(self) -> Self:
        if self.start < 0 or self.end <= self.start:
            raise ValueError('cue requires a nonnegative start and later end')
        return self


class Clip(Model):
    name: Identifier
    source: OutputSelection
    track: Identifier
    source_start: Annotated[int, units.unit_validator('tick')] = Field(
        ge=0, strict=True
    )
    source_end: Annotated[int, units.unit_validator('tick')] = Field(gt=0, strict=True)
    timeline_start: Annotated[int, units.unit_validator('tick')] = Field(
        ge=0, strict=True
    )
    gain: float = 1.0

    @model_validator(mode='after')
    def validate_interval(self) -> Self:
        if self.source_end <= self.source_start:
            raise ValueError('source_end must be greater than source_start')
        return self


class BusRoute(Model):
    name: Identifier | None = None
    source: Identifier
    destination: Identifier
    gain: float = 1.0


class ControlClip(Model):
    """Place a reusable automation score on this arrangement's timeline."""

    name: Identifier
    source: OutputSelection
    source_start: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    source_end: Annotated[int, units.unit_validator('tick')] = Field(strict=True)
    timeline_start: Annotated[int, units.unit_validator('tick')] = Field(
        ge=0, strict=True
    )

    @model_validator(mode='after')
    def validate_interval(self) -> Self:
        if self.source_end <= self.source_start:
            raise ValueError('source_end must be greater than source_start')
        return self


class Arrangement(RecursiveModel):
    timebase: Identifier
    master: Identifier | None = None
    cues: list[Cue] = Field(default_factory=list)
    media_types: list[str] = Field(default_factory=lambda: ['audio'])
    parts: list[Part] = Field(default_factory=list)
    connections: list[Connection] = Field(default_factory=list)
    tracks: list[Track] = Field(default_factory=list)
    buses: list[Bus] = Field(default_factory=list)
    clips: list[Clip] = Field(default_factory=list)
    routes: list[BusRoute] = Field(default_factory=list)
    control_clips: list[ControlClip] = Field(default_factory=list)

    @model_validator(mode='after')
    def graph_references(self) -> Self:
        for kind, items in (
            ('cue', self.cues),
            ('name', self.parts),
            ('track', self.tracks),
            ('bus', self.buses),
            ('clip', self.clips),
            ('control clip', self.control_clips),
        ):
            unique((i.name for i in items), f'{kind} ID')
        unique(((r.source, r.destination) for r in self.routes), 'route')
        unique((r.name for r in self.routes if r.name is not None), 'route name')
        tracks = {t.name: t.stream for t in self.tracks}
        buses = {b.name: b.stream for b in self.buses}
        if overlap := tracks.keys() & buses.keys():
            raise ValueError(f'Track and bus IDs collide: {sorted(overlap)}')
        streams = tracks | buses
        if self.master is not None and self.master not in buses:
            raise ValueError('unknown master bus')
        for node in [*self.tracks, *self.buses]:
            master = node.name == self.master
            if master and isinstance(node, Bus) and node.is_return:
                raise ValueError('master cannot be a return')
            graph = node.effects
            if graph is None:
                continue
            scope = audio_effects.AttachmentScope
            if graph.scope != (
                scope.master if master else scope.instrument
            ) or graph.owner != (None if master else node.name):
                raise ValueError(f'{node.name}: effect scope or owner mismatch')
            if graph.output_channels() != node.stream.channels:
                raise ValueError(f'{node.name}: effect output layout mismatch')
            for port in graph.inputs:
                if isinstance(port.source, audio_effects.MainStream):
                    source = node.name
                elif isinstance(port.source, audio_effects.InstrumentStream):
                    source = port.source.instrument
                else:
                    raise ValueError(
                        'arrangement sidechains require instrument streams'
                    )
                if source not in streams or streams[source].channels != port.channels:
                    raise ValueError(
                        f'{node.name}: unknown source or layout mismatch for {source}'
                    )
        sources = {n.name for n in self.parts}
        for clip in self.clips:
            if clip.source.part not in sources:
                raise ValueError(f'Clip {clip.name}: unknown source {clip.source}')
            if clip.track not in tracks:
                raise ValueError(f'Clip {clip.name}: unknown track {clip.track}')
        for route in self.routes:
            if route.source == self.master:
                raise ValueError('master cannot feed a bus')
            if route.source not in streams:
                raise ValueError(f'Route has unknown source {route.source}')
            if route.destination not in buses:
                raise ValueError(
                    f'Route has unknown destination bus {route.destination}'
                )
            if streams[route.source] != buses[route.destination]:
                raise ValueError('Route channel layouts and timebases must match')
        _ = self.mix_order
        for clip in self.control_clips:
            if clip.source.part not in sources:
                raise ValueError(
                    f'Control clip {clip.name}: unknown source {clip.source}'
                )
        unique((c.destination for c in self.connections), 'input connection')
        for connection in self.connections:
            if (
                connection.source.part not in sources
                or connection.destination.part not in sources
            ):
                raise ValueError('connection references an unknown part')
        try:
            list(
                TopologicalSorter(
                    {
                        n.name: [
                            c.source.part
                            for c in self.connections
                            if c.destination.part == n.name
                        ]
                        for n in self.parts
                    }
                ).static_order()
            )
        except CycleError as error:
            raise ValueError('Connection cycle') from error
        return self

    @property
    def mix_order(self) -> list[str]:
        dependencies = {n.name: [] for n in [*self.tracks, *self.buses]}
        for route in self.routes:
            dependencies[route.destination].append(route.source)
        for node in [*self.tracks, *self.buses]:
            if node.effects:
                dependencies[node.name].extend(
                    i.source.instrument
                    for i in node.effects.inputs
                    if isinstance(i.source, audio_effects.InstrumentStream)
                )
        try:
            return list(TopologicalSorter(dependencies).static_order())
        except CycleError as error:
            raise ValueError(f'Routing cycle: {error.args[1]}') from error

    @property
    def bus_order(self) -> list[str]:
        buses = {b.name for b in self.buses}
        dependencies = {
            b.name: [
                r.source
                for r in self.routes
                if r.destination == b.name and r.source in buses
            ]
            for b in self.buses
        }
        try:
            return list(TopologicalSorter(dependencies).static_order())
        except CycleError as error:
            raise ValueError(f'Routing cycle: {error.args[1]}') from error


class ArrangementScore(InterfaceScore, RecursiveModel):
    kind: Literal['arrangement'] = 'arrangement'
    timebases: list[Timebase] = Field(min_length=1, max_length=1)
    body: Arrangement
    destinations: list[FileDestination] = Field(default_factory=list)

    @model_validator(mode='after')
    def audio_clock(self, info: ValidationInfo) -> Self:
        body = self.body
        # Inline scores use their own limit, just as externally resolved scores do.
        count = (
            3
            + len(self.inputs)
            + len(self.outputs)
            + len(self.parameters)
            + len(self.destinations)
            + len(body.connections)
            + len(body.tracks)
            + len(body.buses)
            + len(body.clips)
            + len(body.routes)
            + len(body.control_clips)
            + len(body.cues)
            + sum(1 + len(p.parameters) for p in body.parts)
        )
        self._check_preparation_records(count, info)
        outputs = {p.name for p in self.outputs}
        if any(d.output not in outputs for d in self.destinations):
            raise ValueError('Destination references an unknown output')
        parts = {n.name for n in self.body.parts}
        tracks = {t.name: t.stream for t in self.body.tracks}
        buses = {b.name: b.stream for b in self.body.buses}
        forwarded = []
        for point in [*self.inputs, *self.outputs]:
            binding = point.binding
            if isinstance(binding, MixBinding):
                if binding.route is not None and not any(
                    r.name == binding.route and r.destination == binding.bus
                    for r in body.routes
                ):
                    raise ValueError('unknown output route for destination bus')
                stream = (
                    tracks.get(binding.track)
                    if binding.track is not None
                    else buses.get(binding.bus)
                )
                if stream != point.stream:
                    raise ValueError(
                        'mix export requires a matching output contract '
                        'and existing track/bus'
                    )
            elif isinstance(binding, (InputSelection, OutputSelection)):
                if binding.part not in parts:
                    raise ValueError('binding references an unknown part')
                if isinstance(point, Input):
                    forwarded.append(binding)
            else:
                raise ValueError(
                    'arrangement input/output requires a mix or part binding'
                )
        unique(
            [*forwarded, *(c.destination for c in self.body.connections)],
            'input binding',
        )
        if any(p.binding.name not in parts for p in self.parameters):
            raise ValueError('parameter binding references an unknown part')
        clock = self.timebases[0]
        if any(
            n.stream.timebase != clock.name
            for n in [*self.body.tracks, *self.body.buses]
        ):
            raise ValueError('audio port references an unknown timebase')
        if self.body.timebase != clock.name:
            raise ValueError('arrangement references an unknown timebase')
        if clock.rate.denominator != 1:
            raise ValueError(
                'audio arrangement rate must be integer samples per second'
            )
        return self
