import json
from fractions import Fraction
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.control import TempoMap, TransportSeekError


def test_stopped_duration_ignores_tempo_and_seeks() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/tempo-map.json').read_text()
    )['transport_lfo']
    clock = TempoMap.model_validate(data['map'])
    assert [
        clock.running_at(Fraction(i, data['sample_rate']))
        for i, _ in enumerate(data['running'])
    ] == data['running']
    for start, end, expected in data['stopped_intervals']:
        assert clock.stopped_duration(Fraction(start), Fraction(end)) == Fraction(
            expected
        )
    with pytest.raises(ValueError, match='ordered and nonnegative'):
        clock.stopped_duration(Fraction(1), Fraction(0))


def test_host_tempo_map_preserves_exact_beats_through_tempo_stop_and_seek() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/tempo-map.json').read_text()
    )
    clock = TempoMap.model_validate(data['map'])
    assert [clock.beat_at(Fraction(n, 2)) for n in range(9)] == [
        Fraction(v) for v in data['transport_beats']
    ]
    restored = TempoMap.model_validate_json(clock.model_dump_json())
    assert restored.beat_at(Fraction(7, 2)) == Fraction(35, 4)
    assert [clock.elapsed_beats(Fraction(0), Fraction(n)) for n in range(5)] == [
        Fraction(v) for v in data['elapsed_beats']
    ]
    assert clock.elapsed_beats(Fraction(1, 2), Fraction(7, 2)) == Fraction(11, 4)
    assert [clock.time_for_elapsed_beat(Fraction(n)) for n in range(5)] == [
        Fraction(v) for v in data['elapsed_beat_times']
    ]
    for at, division, expected in data['quantized_beats']:
        assert clock.quantized_beat(Fraction(at), Fraction(division)) == Fraction(
            expected
        )
    for beat, after, expected in data['pending_beats']:
        if expected == 'seek':
            with pytest.raises(TransportSeekError):
                clock.time_for_beat(Fraction(beat), Fraction(after))
        else:
            assert clock.time_for_beat(Fraction(beat), Fraction(after)) == Fraction(
                expected
            )
    rate = data['sample_rate']
    frames = [
        [
            p.at_seconds * rate,
            clock.elapsed_beats(Fraction(0), p.at_seconds),
            p.beat,
            p.bpm / (60 * rate) if p.running else Fraction(0),
        ]
        for p in clock.points
    ]
    assert frames == [[Fraction(v) for v in r] for r in data['frame_points']]

    overflow = data['overflow']
    clock = TempoMap.model_validate(overflow['map'])
    position = Fraction(overflow['position'])
    with pytest.raises(ValueError, match='64-bit'):
        clock.beat_at(position)
    with pytest.raises(ValueError, match='64-bit'):
        clock.elapsed_beats(Fraction(0), position)
    with pytest.raises(ValueError, match='64-bit'):
        clock.time_for_elapsed_beat(position)
    with pytest.raises(ValueError, match='64-bit'):
        clock.time_for_beat(position, Fraction(0))
    with pytest.raises(ValueError, match='64-bit'):
        clock.quantized_beat(
            Fraction(overflow['quantize_at']), Fraction(overflow['division'])
        )


def test_host_tempo_map_rejects_ambiguous_ordering_and_nonpositive_rate() -> None:
    for points in (
        [{'at_seconds': '1', 'beat': '0', 'bpm': '120'}],
        [
            {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
            {'at_seconds': '0', 'beat': '2', 'bpm': '60'},
        ],
        [{'at_seconds': '0', 'beat': '0', 'bpm': '0'}],
    ):
        with pytest.raises(ValidationError):
            TempoMap.model_validate({'points': points})
    with pytest.raises(ValueError, match='nonnegative'):
        TempoMap.model_validate(
            {'points': [{'at_seconds': '0', 'beat': '0', 'bpm': '120'}]}
        ).beat_at(Fraction(-1))


def test_quantized_beat_keeps_its_target_through_tempo_change_and_stop() -> None:
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
                {'at_seconds': '1', 'beat': '2', 'bpm': '60'},
                {'at_seconds': '2', 'beat': '3', 'bpm': '60', 'running': False},
                {'at_seconds': '3', 'beat': '3', 'bpm': '90'},
            ]
        }
    )
    target = clock.quantized_beat(Fraction(3, 4), Fraction(1))
    assert target == 2
    assert clock.time_for_beat(target, Fraction(3, 4)) == 1
    assert clock.quantized_beat(Fraction(1), Fraction(1)) == 2
    assert clock.time_for_beat(Fraction(4), Fraction(7, 4)) == Fraction(11, 3)
    assert clock.time_for_beat(Fraction(3), Fraction(5, 2)) == 3
    assert clock.time_for_beat(Fraction(4), Fraction(5, 2)) == Fraction(11, 3)
    with pytest.raises(ValueError, match='positive'):
        clock.quantized_beat(Fraction(0), Fraction(0))


def test_pending_quantized_beat_is_cancelled_on_transport_seek() -> None:
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
                {'at_seconds': '1', 'beat': '2', 'bpm': '120', 'running': False},
                {'at_seconds': '2', 'beat': '8', 'bpm': '120'},
            ]
        }
    )
    target = clock.quantized_beat(Fraction(3, 4), Fraction(4))
    assert target == 4
    with pytest.raises(ValueError, match='transport seek'):
        clock.time_for_beat(target, Fraction(3, 4))
    stopped = TempoMap.model_validate(
        {'points': [{'at_seconds': '0', 'beat': '0', 'bpm': '120', 'running': False}]}
    )
    assert stopped.time_for_beat(Fraction(1), Fraction(0)) is None
