import json
from fractions import Fraction
from pathlib import Path

import pytest
from pydantic import ValidationError

import ufor.synth_trace
from ufor.codec import parse_score, score_schema, score_toml
from ufor.command_schedule import schedule_commands
from ufor.control import TempoMap
from ufor.events import ControlChange, EnvelfoChange, Release, Trigger
from ufor.instrument_trace import (
    EnvelfoObservation,
    LifecycleSnapshot,
    RetirementCause,
    VoiceRetirement,
)
from ufor.synth import SynthInstrumentScore, frequency


def fixture() -> dict[str, object]:
    return json.loads(
        (Path(__file__).parents[1] / 'conformance/synth-instrument.json').read_text()
    )


def test_rendered_pitches_match_shared_vectors() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/synth-pitch.json').read_text()
    )
    for pitch, cents, expected in vectors['frequency']:
        assert frequency(pitch, cents) == pytest.approx(expected, abs=1e-12, rel=0)
    for pitch, ratio, cents, operator_cents, expected in vectors['operator']:
        assert frequency(pitch * ratio, cents + operator_cents) == pytest.approx(
            expected, abs=1e-12, rel=0
        )


def test_synth_instrument_conformance_round_trips_through_the_common_codec() -> None:
    document = SynthInstrumentScore.model_validate(fixture())
    assert parse_score(score_toml(document)) == document
    assert (
        SynthInstrumentScore.model_validate_json(document.model_dump_json()) == document
    )
    assert 'synth_instrument' in score_schema()['discriminator']['mapping']


def test_synth_trace_preserves_trigger_addressed_envelfo_change() -> None:
    document = SynthInstrumentScore.model_validate(fixture())
    action = EnvelfoChange(
        tick=1,
        ordinal=0,
        name='swell',
        part='main',
        trigger_id='note-a',
        action='pause',
    )
    result = ufor.synth_trace.prepare(document.body, [action], seed=0)
    assert result.actions == [
        EnvelfoObservation(
            tick=1,
            ordinal=0,
            name='swell',
            part='main',
            trigger_id='note-a',
            action='pause',
        )
    ]
    shifted = action.model_copy(update={'action': 'shift', 'offset': -0.25})
    assert ufor.synth_trace.prepare(document.body, [shifted], seed=0).actions == [
        EnvelfoObservation(
            tick=1,
            ordinal=0,
            name='swell',
            part='main',
            trigger_id='note-a',
            action='shift',
            offset=-0.25,
        )
    ]


def test_command_coordinates_match_shared_cases() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/command-schedule.json').read_text()
    )
    for spec in vectors['cases']:
        tempo = TempoMap.model_validate(spec['tempo'])
        events = [
            (t, o, Fraction(*d) if d is not None else None)
            for t, o, d in spec['events']
        ]
        if spec['scheduled'] is None:
            with pytest.raises(ValueError, match='64-bit'):
                schedule_commands(tempo, spec['sample_rate'], events)
        else:
            schedule = schedule_commands(tempo, spec['sample_rate'], events)
            assert [list(e) for e in schedule] == spec['scheduled'], spec['name']


def test_synth_trace_quantizes_envelfo_command_after_other_boundary_events() -> None:
    document = SynthInstrumentScore.model_validate(fixture())
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
                {'at_seconds': '1/4', 'beat': '1/2', 'bpm': '60'},
            ]
        }
    )
    queued = EnvelfoChange(
        tick=12000,
        ordinal=0,
        name='swell',
        part='main',
        trigger_id='note-a',
        action='pause',
        quantize_beats=Fraction(1),
    )
    immediate = queued.model_copy(
        update={'tick': 36000, 'action': 'resume', 'quantize_beats': None}
    )
    result = ufor.synth_trace.prepare(
        document.body,
        [queued, immediate],
        seed=0,
        tempo_map=clock,
        sample_rate=48000,
    )
    assert [(a.tick, a.ordinal, a.action) for a in result.actions] == [
        (36000, 0, 'resume'),
        (36000, 1, 'pause'),
    ]
    with pytest.raises(ValueError, match='host tempo map'):
        ufor.synth_trace.prepare(document.body, [queued], seed=0)


def test_synth_trace_cancels_pending_envelfo_command_on_transport_seek() -> None:
    document = SynthInstrumentScore.model_validate(fixture())
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
                {'at_seconds': '1/2', 'beat': '1', 'bpm': '120', 'running': False},
                {'at_seconds': '1', 'beat': '8', 'bpm': '120'},
            ]
        }
    )
    queued = EnvelfoChange(
        tick=12000,
        ordinal=0,
        name='swell',
        part='main',
        trigger_id='note-a',
        action='pause',
        quantize_beats=Fraction(4),
    )
    assert (
        ufor.synth_trace.prepare(
            document.body, [queued], seed=0, tempo_map=clock, sample_rate=48000
        ).actions
        == []
    )


def test_synth_instrument_validates_controls_and_voice_routes() -> None:
    document = SynthInstrumentScore.model_validate(fixture())
    document.body.validate_event(
        Trigger(
            tick=0,
            ordinal=0,
            part='main',
            trigger_id='note-a',
            key=69,
            controls={'sustain': 1},
        )
    )
    document.body.validate_event(
        ControlChange(
            tick=1,
            ordinal=0,
            control='sustain',
            value=0,
            scope='part',
            part='main',
        )
    )
    invalid_control = fixture()
    invalid_control['body']['controls'] = {'sustain': {'polarity': 'bipolar'}}
    with pytest.raises(ValidationError, match='Sustain requires a unipolar control'):
        SynthInstrumentScore.model_validate(invalid_control)
    invalid_route = fixture()
    invalid_route['body']['voices'][0]['channels'][0]['input'] = 'left'
    with pytest.raises(ValidationError, match='require mono input'):
        SynthInstrumentScore.model_validate(invalid_route)


def test_synth_instrument_rejects_sample_traversal_fields() -> None:
    raw = fixture()
    raw['body']['voices'][0]['slice'] = 'not-a-synth-voice'
    with pytest.raises(ValidationError):
        SynthInstrumentScore.model_validate(raw)


def test_synth_trace_uses_the_shared_lifecycle_contract() -> None:
    raw = fixture()
    for name, trigger in [
        ('release', 'release'),
        ('logical-release', 'logical_release'),
    ]:
        voice = raw['body']['voices'][0].copy()
        voice.update({'name': name, 'trigger': trigger})
        raw['body']['voices'].append(voice)
    result = ufor.synth_trace.prepare(
        SynthInstrumentScore.model_validate(raw).body,
        [
            Trigger(tick=0, ordinal=0, part='main', trigger_id='note-a', key=69),
            Release(tick=1, ordinal=0, part='main', trigger_id='note-a'),
            Release(tick=2, ordinal=0, part='main', trigger_id='note-a'),
        ],
        seed=42,
    )
    starts = [a for a in result.actions if isinstance(a, ufor.synth_trace.VoiceStart)]
    assert [a.template for a in starts] == ['triangle', 'release', 'logical-release']
    assert [a.cause for a in result.actions if isinstance(a, VoiceRetirement)] == [
        RetirementCause.logical_release
    ]
    assert isinstance(result.snapshots[0], LifecycleSnapshot)
    assert result.snapshots[0].triggers[0].templates == ['triangle']
    assert result.actions[-1].kind == 'voice_retirement'
