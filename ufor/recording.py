"""Recording evidence: sealed assets, native fragments, and explicit gaps."""

from enum import StrEnum, auto
from typing import Annotated, Literal, Self

from pydantic import Field, ValidationInfo, model_validator
from reccy.configuration import units

from .assets import Asset
from .base import Identifier, Model, unique
from .interface import EventType, InterfaceScore, Output, StreamBinding
from .streams import AudioType
from .time import ClockObservation, TickRange, Timebase


class GapReason(StrEnum):
    unknown = auto()
    silence_suppressed = auto()
    input_overflow = auto()
    disconnected = auto()
    short_capture = auto()


class Gap(TickRange):
    reason: GapReason


class AudioSpan(Model):
    asset_start: Annotated[int, units.unit_validator('frame')] = Field(
        default=0, ge=0, strict=True
    )
    start: Annotated[int, units.unit_validator('tick')] = Field(ge=0, strict=True)
    count: Annotated[int, units.unit_validator('frame')] = Field(ge=0, strict=True)


class AudioFragment(AudioSpan):
    asset: Identifier
    variant_group: Identifier | None = None


class UnmappedAudioFragment(Model):
    asset: Identifier
    count: Annotated[int, units.unit_validator('frame')] = Field(ge=0, strict=True)
    journal_range: TickRange
    reason: Literal['frame_count_mismatch'] = 'frame_count_mismatch'


class AudioDiscontinuity(Model):
    """Loss before a delivered frame, with no established lost-frame count."""

    frame: Annotated[int | None, units.unit_validator('frame')] = Field(
        default=None, ge=0, strict=True
    )
    reason: Literal['input_overflow'] = 'input_overflow'


class AudioStream(Model):
    kind: Literal['audio'] = 'audio'
    name: Identifier
    source_id: str = Field(min_length=1)
    source_name: str | None = None
    track_name: str | None = None
    stream: AudioType
    end: Annotated[int, units.unit_validator('tick')] = Field(ge=0, strict=True)
    fragments: list[AudioFragment] = Field(default_factory=list)
    unmapped_fragments: list[UnmappedAudioFragment] = Field(default_factory=list)
    gaps: list[Gap] = Field(default_factory=list)
    discontinuities: list[AudioDiscontinuity] = Field(default_factory=list)

    @model_validator(mode='after')
    def timeline(self) -> Self:
        boundaries = [d.frame for d in self.discontinuities if d.frame is not None]
        if (
            sum(d.frame is None for d in self.discontinuities) > 1
            or boundaries != sorted(set(boundaries))
            or any(f > self.end for f in boundaries)
        ):
            raise ValueError(
                'audio discontinuities must be ordered, unique, and within the stream'
            )
        fragments = sorted(self.fragments, key=lambda f: (f.start, f.count))
        unique(
            [f'{f.asset}:{f.asset_start}:{f.start}' for f in fragments],
            'fragment identities',
        )
        for fragment in fragments:
            if fragment.start + fragment.count > self.end:
                raise ValueError('audio fragment exceeds stream extent')
        for fragment in self.unmapped_fragments:
            if (
                fragment.journal_range.start < 0
                or fragment.journal_range.end > self.end
            ):
                raise ValueError('unmapped journal interval exceeds stream extent')
        for left, right in zip(fragments, fragments[1:], strict=False):
            if left.start + left.count <= right.start:
                continue
            if not (
                left.variant_group is not None
                and left.variant_group == right.variant_group
                and (left.start, left.count) == (right.start, right.count)
                and left.asset != right.asset
            ):
                raise ValueError('overlapping audio fragments require exact variants')
        previous = 0
        for gap in self.gaps:
            if gap.start < previous or gap.end > self.end:
                raise ValueError('gaps must be ordered and within the stream extent')
            previous = gap.end
        intervals = sorted(
            [(f.start, f.start + f.count, False) for f in fragments]
            + [(g.start, g.end, True) for g in self.gaps]
            + [
                (f.journal_range.start, f.journal_range.end, False)
                for f in self.unmapped_fragments
            ]
        )
        covered = audio_end = gap_end = 0
        for start, end, is_gap in intervals:
            if is_gap:
                if start < audio_end:
                    raise ValueError('gap overlaps captured audio')
                gap_end = max(gap_end, end)
            else:
                if start < gap_end:
                    raise ValueError('gap overlaps captured audio')
                audio_end = max(audio_end, end)
            if start > covered:
                raise ValueError('uncaptured audio intervals must have explicit gaps')
            covered = max(covered, end)
        if covered != self.end:
            raise ValueError('uncaptured audio intervals must have explicit gaps')
        return self


class EventFragment(Model):
    asset: Identifier
    event_count: int = Field(ge=0, strict=True)
    timing: Literal['smf', 'osc_jsonl', 'recs_events']
    start: Annotated[int | None, units.unit_validator('tick')] = Field(
        default=None, strict=True
    )
    end: Annotated[int | None, units.unit_validator('tick')] = Field(
        default=None, strict=True
    )
    observed_opened_at: str | None = None
    timing_source: str | None = None

    @model_validator(mode='after')
    def extent(self) -> Self:
        if self.timing == 'recs_events':
            if self.start is None or self.end is None or self.end < self.start:
                raise ValueError(
                    'native event fragments require an ordered temporal extent'
                )
            if self.event_count and self.start == self.end:
                raise ValueError('nonempty event fragments require a nonempty extent')
        elif self.start is not None or self.end is not None:
            raise ValueError('external event timing has no native extent')
        return self


class EventStream(Model):
    kind: Literal['events'] = 'events'
    name: Identifier
    source_id: str = Field(min_length=1)
    event_schema: Literal['midi', 'osc', 'recs_events']
    event_kind: (
        Literal[
            'midi',
            'ump',
            'osc',
            'key',
            'trigger',
            'release',
            'control_change',
            'lfo_change',
            'envelfo_change',
        ]
        | None
    ) = None
    timebase: Identifier | None = None
    fragments: list[EventFragment] = Field(default_factory=list)

    @model_validator(mode='after')
    def payload_schema(self) -> Self:
        if (self.event_schema == 'recs_events') != (self.timebase is not None):
            raise ValueError('only native event streams declare a document timebase')
        if self.event_schema != 'recs_events' and self.event_kind not in (
            None,
            self.event_schema,
        ):
            raise ValueError('event kind disagrees with its stream schema')
        timing = {'midi': 'smf', 'osc': 'osc_jsonl', 'recs_events': 'recs_events'}
        if any(f.timing != timing[self.event_schema] for f in self.fragments):
            raise ValueError('event fragment timing disagrees with its stream schema')
        return self


class UnfinishedFile(Model):
    source_id: str
    journal_path: str
    observed_opened_at: str


class MusicianAssignmentObservation(Model):
    observed_at: str
    source_name: str = Field(min_length=1)
    musician: Identifier | None = None
    channels: list[int] = Field(default_factory=list)

    @model_validator(mode='after')
    def assignment(self) -> Self:
        if bool(self.musician) != bool(self.channels):
            raise ValueError('a musician assignment requires musician and channels')
        if any(channel <= 0 for channel in self.channels):
            raise ValueError('musician channels must be positive')
        if self.channels != sorted(set(self.channels)):
            raise ValueError('musician channels must be unique and ascending')
        return self


class Recording(Model):
    state: Literal['sealed', 'open']
    project_name: str | None = None
    started_at: str | None = None
    ended_at: str | None = None
    observed_duration_seconds: Annotated[
        float | None, units.unit_validator('second')
    ] = Field(default=None, ge=0)
    journal: Identifier | None = None
    streams: list[Annotated[AudioStream | EventStream, Field(discriminator='kind')]]
    clock_observations: list[ClockObservation] = Field(default_factory=list)
    musician_assignments: list[MusicianAssignmentObservation] = Field(
        default_factory=list
    )
    unfinished_files: list[UnfinishedFile] = Field(default_factory=list)
    continued_from: str | None = None
    continued_at: list[str] = Field(default_factory=list)

    @model_validator(mode='after')
    def session_state(self) -> Self:
        if self.journal is None and self.state != 'sealed':
            raise ValueError('a recording without a capture journal must be sealed')
        if self.journal is not None and self.started_at is None:
            raise ValueError('a captured recording requires a start timestamp')
        if self.journal is not None and (self.state == 'sealed') != (
            self.ended_at is not None
        ):
            raise ValueError('only a sealed recording has an end timestamp')
        if self.state == 'sealed' and self.unfinished_files:
            raise ValueError('a recording with unfinished files must remain open')
        unique([s.name for s in self.streams], 'stream IDs')
        return self


class RecordingScore(InterfaceScore):
    kind: Literal['recording'] = 'recording'
    assets: list[Asset]
    timebases: list[Timebase] = Field(default_factory=list)
    body: Recording

    @model_validator(mode='after')
    def references(self, info: ValidationInfo) -> Self:
        count = (
            1
            + len(self.assets)
            + len(self.timebases)
            + len(self.outputs)
            + len(self.body.clock_observations)
            + len(self.body.musician_assignments)
            + len(self.body.unfinished_files)
            + len(self.body.continued_at)
        )
        for stream in self.body.streams:
            count += 1 + len(stream.fragments)
            if isinstance(stream, AudioStream):
                count += (
                    len(stream.unmapped_fragments)
                    + len(stream.gaps)
                    + len(stream.discontinuities)
                )
        self._check_preparation_records(count, info)
        unique([a.name for a in self.assets], 'asset IDs')
        if self.body.state == 'sealed' and any(a.content is None for a in self.assets):
            raise ValueError('sealed recordings require finite assets')
        unique([t.name for t in self.timebases], 'timebase names')
        assets = {a.name for a in self.assets}
        clocks = {t.name for t in self.timebases}
        if self.body.journal is not None and self.body.journal not in assets:
            raise ValueError('recording journal references an unknown asset')
        for stream in self.body.streams:
            if isinstance(stream, AudioStream) and stream.stream.timebase not in clocks:
                raise ValueError(f'stream {stream.name} references an unknown timebase')
            if (
                isinstance(stream, EventStream)
                and stream.timebase is not None
                and stream.timebase not in clocks
            ):
                raise ValueError(f'stream {stream.name} references an unknown timebase')
            if any(f.asset not in assets for f in stream.fragments):
                raise ValueError(f'stream {stream.name} references an unknown asset')
            if isinstance(stream, AudioStream) and any(
                f.asset not in assets for f in stream.unmapped_fragments
            ):
                raise ValueError(f'stream {stream.name} references an unknown asset')
        streams = {s.name: s for s in self.body.streams}
        if self.inputs:
            raise ValueError('this score has no inputs')
        if self.parameters:
            raise ValueError('recordings have no configurable parameters')
        for port in self.outputs:
            if not isinstance(port.binding, StreamBinding):
                raise ValueError('recording ports must export streams')
            if port.binding.stream not in streams:
                raise ValueError('unknown exported recording stream')
            stream = streams[port.binding.stream]
            if isinstance(stream, AudioStream):
                channels = stream.stream.channels
                if port.binding.channels is not None:
                    if port.binding.channels[-1] >= len(channels):
                        raise ValueError('exported channel exceeds stream width')
                    channels = [channels[c] for c in port.binding.channels]
                if port.stream != stream.stream.model_copy(
                    update={'channels': channels}
                ):
                    raise ValueError(
                        'recording audio export contract disagrees with stream'
                    )
            else:
                if (
                    stream.event_schema != 'recs_events'
                    or port.binding.channels is not None
                    or not isinstance(port.stream, EventType)
                    or port.stream.timebase != stream.timebase
                    or stream.event_kind is None
                    or port.stream.kinds != [stream.event_kind]
                ):
                    raise ValueError(
                        'event exports require a matching native stream contract'
                    )
        for observation in self.body.clock_observations:
            if (
                observation.source.timebase not in clocks
                or observation.session.timebase not in clocks
            ):
                raise ValueError('clock observation references an unknown timebase')
        return self


def stream_outputs(streams: list[AudioStream | EventStream]) -> list[Output]:
    """Declare public outputs when authoring a recording, preserving stream IDs."""
    ports = []
    for stream in streams:
        if isinstance(stream, AudioStream):
            contract = stream.stream
        elif (
            stream.event_schema == 'recs_events'
            and stream.event_kind is not None
            and stream.timebase is not None
        ):
            contract = EventType(timebase=stream.timebase, kinds=[stream.event_kind])
        else:
            continue
        ports.append(
            Output(
                name=stream.name,
                stream=contract,
                binding=StreamBinding(stream=stream.name),
            )
        )
    return ports
