from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.codec import parse_score, score_toml
from ufor.events import MidiEvent
from ufor.number import MAX_INTEGER
from ufor.sequence import EventSequence, SequenceScore


def test_sequence_extent_is_independent_of_event_count() -> None:
    sequence = EventSequence(timebase='clock', end=48000, events=[])
    assert sequence.end == 48000


def test_toml_score_preserves_the_signed_integer_boundary() -> None:
    text = Path('conformance/composition/sequences/piano.toml').read_text()
    score = parse_score(text.replace('ordinal = 1', f'ordinal = {MAX_INTEGER}'))
    assert isinstance(score, SequenceScore)
    assert score.body.events[-1].ordinal == MAX_INTEGER
    assert parse_score(score_toml(score)) == score

    overflow = MAX_INTEGER + 1
    with pytest.raises(ValueError, match='signed 64-bit range'):
        parse_score(text.replace('ordinal = 1', f'ordinal = {overflow}'))
    data = score.model_dump()
    data['body']['events'][-1]['ordinal'] = overflow
    wide = SequenceScore.model_validate(data)
    assert SequenceScore.model_validate_json(wide.model_dump_json()) == wide
    with pytest.raises(ValueError, match='signed 64-bit range'):
        score_toml(wide)


@pytest.mark.parametrize(
    'events',
    [
        [
            MidiEvent(tick=0, ordinal=1, data=[248]),
            MidiEvent(tick=0, ordinal=0, data=[248]),
        ],
        [
            MidiEvent(tick=0, ordinal=1, data=[248]),
            MidiEvent(tick=1, ordinal=1, data=[248]),
        ],
        [MidiEvent(tick=2, ordinal=0, data=[248])],
    ],
)
def test_sequence_rejects_ambiguous_order_or_out_of_range_events(
    events: list[MidiEvent],
) -> None:
    with pytest.raises(ValidationError):
        EventSequence(timebase='clock', end=2, events=events)
