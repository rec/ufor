from json import loads
from pathlib import Path

import pytest
from pydantic import TypeAdapter, ValidationError

from ufor.codec import parse_score, score_toml
from ufor.events import (
    EnvelfoChange,
    LFOChange,
    MidiEvent,
    OscEvent,
    OscMessage,
    PerformanceEvent,
    StoredEvent,
)
from ufor.interface import EventType, Output, SequenceBinding
from ufor.sequence import EventSequence, SequenceScore
from ufor.time import Rate, Timebase


def test_shared_performance_events_validate_and_round_trip() -> None:
    path = Path(__file__).resolve().parents[1] / 'conformance/performance-events.json'
    vectors = loads(path.read_text())
    adapter = TypeAdapter(PerformanceEvent)
    for spec in vectors['valid']:
        event = adapter.validate_python(spec)
        assert adapter.validate_json(adapter.dump_json(event)) == event
    for spec in vectors['invalid']:
        with pytest.raises(ValidationError):
            adapter.validate_python(spec)
    trigger = vectors['valid'][0]
    assert adapter.validate_python(
        dict(trigger, tick=vectors['authored_trigger_tick'])
    ) == adapter.validate_python(trigger)


def test_shared_mixed_event_sequence_preserves_capture_and_validates_extent() -> None:
    path = Path(__file__).resolve().parents[1] / 'conformance/event-sequence.json'
    vectors = loads(path.read_text())
    score = SequenceScore.model_validate(vectors['score'])
    assert score.tags == ['#test', '#sequence']
    assert (score.body.start, score.body.end, score.body.events[0].tick) == (-4, 10, -4)
    assert SequenceScore.model_validate_json(score.model_dump_json()) == score
    with pytest.raises(ValueError, match='null array arguments'):
        score_toml(score)
    definition = vectors['score']
    definition['body']['events'][3]['decoded'][0]['args'].pop()
    score = SequenceScore.model_validate(definition)
    assert parse_score(score_toml(score)) == score
    adapter = TypeAdapter(StoredEvent)
    for spec in vectors['boundary_events']:
        event = adapter.validate_python(spec, context={'portable': True})
        exported = loads(adapter.dump_json(event))
        assert {k: exported[k] for k in spec} == spec
    for event in vectors['invalid_events']:
        with pytest.raises(ValidationError):
            adapter.validate_python(event, context={'portable': True})
    for sequence in vectors['invalid_sequences']:
        with pytest.raises(ValidationError):
            EventSequence.model_validate(sequence)


def test_raw_events_preserve_timestamp_order_and_payload() -> None:
    event = MidiEvent(tick=-1, ordinal=2, data=[144, 60, 100])
    adapter = TypeAdapter(StoredEvent)
    assert adapter.validate_json(adapter.dump_json(event)) == event


@pytest.mark.parametrize(
    ('tick', 'ordinal', 'field'), [(2**70, 0, 'tick'), (0, 2**64, 'ordinal')]
)
def test_host_event_keeps_exact_coordinates_until_portable_validation(
    tick: int, ordinal: int, field: str
) -> None:
    event = MidiEvent(tick=tick, ordinal=ordinal, data=[248])
    adapter = TypeAdapter(StoredEvent)
    assert adapter.validate_json(adapter.dump_json(event)) == event
    with pytest.raises(ValidationError, match=f'portable event {field}'):
        adapter.validate_python(event, context={'portable': True})


def test_packet_validation_rejects_invalid_storage() -> None:
    with pytest.raises(ValidationError, match='bytes'):
        MidiEvent(tick=0, ordinal=0, data=[256])
    with pytest.raises(ValidationError, match='base64'):
        OscEvent(tick=0, ordinal=0, direction='in', data_b64='!')


def test_toml_rejects_null_osc_arguments_without_dropping_positions() -> None:
    score = SequenceScore(
        name='osc',
        title='OSC',
        timebases=[Timebase(name='ticks', rate=Rate(numerator=1))],
        body=EventSequence(
            timebase='ticks',
            end=1,
            events=[
                OscEvent(
                    tick=0,
                    ordinal=0,
                    direction='in',
                    data_b64='',
                    decoded=[OscMessage(path='/test', types=',iNi', args=[1, None, 2])],
                ),
            ],
        ),
    )
    assert SequenceScore.model_validate_json(score.model_dump_json()) == score
    with pytest.raises(ValueError, match='TOML cannot represent null array arguments'):
        score_toml(score)


def test_lfo_change_sequence_declares_and_round_trips_its_output() -> None:
    score = SequenceScore(
        name='lfo',
        title='LFO change',
        timebases=[Timebase(name='ticks', rate=Rate(numerator=48000))],
        outputs=[
            Output(
                name='events',
                stream=EventType(timebase='ticks', kinds=['lfo_change']),
                binding=SequenceBinding(),
            )
        ],
        body=EventSequence(
            timebase='ticks',
            end=48000,
            events=[
                LFOChange(tick=0, ordinal=0, name='vibrato', action='rate', rate=5.0)
            ],
        ),
    )
    assert SequenceScore.model_validate_json(score.model_dump_json()) == score
    assert parse_score(score_toml(score)) == score


def test_lfo_position_changes_validate_their_payloads() -> None:
    change = LFOChange(
        tick=12000, ordinal=0, name='vibrato', action='seek', position=0.75
    )
    assert LFOChange.model_validate_json(change.model_dump_json()) == change
    with pytest.raises(ValueError, match='require a position'):
        LFOChange(tick=0, ordinal=0, name='vibrato', action='seek')
    with pytest.raises(ValueError, match='require a position'):
        LFOChange(tick=0, ordinal=0, name='vibrato', action='pause', position=0.5)
    shift = LFOChange(tick=0, ordinal=0, name='vibrato', action='shift', offset=-0.25)
    assert LFOChange.model_validate_json(shift.model_dump_json()) == shift
    with pytest.raises(ValueError, match='require an offset'):
        LFOChange(tick=0, ordinal=0, name='vibrato', action='shift')


def test_trigger_addressed_envelfo_change_round_trips() -> None:
    assert EventType(timebase='ticks', kinds=['envelfo_change']).kinds == [
        'envelfo_change'
    ]
    change = EnvelfoChange(
        tick=12000,
        ordinal=0,
        name='swell',
        part='main',
        trigger_id='note',
        action='seek',
        position=0.75,
    )
    adapter = TypeAdapter(StoredEvent)
    assert adapter.validate_json(adapter.dump_json(change)) == change
    with pytest.raises(ValueError, match='require a position'):
        EnvelfoChange(
            tick=0,
            ordinal=0,
            name='swell',
            part='main',
            trigger_id='note',
            action='seek',
        )
    with pytest.raises(ValueError, match='require a position'):
        EnvelfoChange(
            tick=0,
            ordinal=0,
            name='swell',
            part='main',
            trigger_id='note',
            action='pause',
            position=0.5,
        )
    shift = change.model_copy(
        update={'action': 'shift', 'position': None, 'offset': -0.25}
    )
    assert adapter.validate_json(adapter.dump_json(shift)) == shift
    with pytest.raises(ValueError, match='require an offset'):
        EnvelfoChange(
            tick=0,
            ordinal=0,
            name='swell',
            part='main',
            trigger_id='note',
            action='shift',
        )
