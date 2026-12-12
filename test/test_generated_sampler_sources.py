import json
from copy import deepcopy
from fractions import Fraction
from pathlib import Path

import pytest
from pydantic import TypeAdapter, ValidationError

from ufor.codec import parse_score, score_json, score_toml
from ufor.events import PerformanceEvent
from ufor.instrument_trace import VoiceRetirement
from ufor.noise import stream_key
from ufor.samples.instrument import (
    GeneratedSampleSlot,
    SampleInstrumentScore,
    SampleSlot,
)
from ufor.samples.source import GeneratedSource, NoiseSource
from ufor.samples.trace import SampleTrace, VoiceStart, prepare


def test_mixed_and_generated_only_scores_round_trip_with_the_same_source_contract() -> (
    None
):
    case = _case()
    score = parse_score(json.dumps(case['score']), 'json')
    assert isinstance(score, SampleInstrumentScore)
    assert [type(s) for s in score.body.slots] == [
        GeneratedSampleSlot,
        SampleSlot,
        GeneratedSampleSlot,
    ]
    assert parse_score(score_toml(score), 'toml') == score
    assert parse_score(score_json(score), 'json') == score

    raw = case['score']
    raw['body']['slots'].pop(1)
    raw['body']['slices'] = []
    raw['assets'] = []
    generated = parse_score(json.dumps(raw), 'json')
    assert parse_score(score_toml(generated), 'toml') == generated


def test_stretch_uses_effective_direction_and_exact_beats() -> None:
    case = _case()
    data = case['score']
    slots = data['body']['slots']
    file = slots[1]
    slots[1] = file | case['stretch']
    score = parse_score(json.dumps(data), 'json')
    assert isinstance(score, SampleInstrumentScore)
    slot = score.body.slots[1]
    assert isinstance(slot, SampleSlot)
    assert slot.stretch_beats == Fraction(3, 2)
    assert slot.preserve_attack_frames == 240
    assert parse_score(score_toml(score)) == score
    for fields in case['invalid_stretch']:
        slots[1] = file | fields
        with pytest.raises(ValueError):
            parse_score(json.dumps(data), 'json')


def test_recording_backed_sources_and_voice_controls() -> None:
    case = _case()
    data = case['score']
    fixture = Path(__file__).parents[1] / 'conformance/sampler-instruments.json'
    instruments = json.loads(fixture.read_text())
    body = data['body']
    body.update(
        slots=instruments['slots'], slices=instruments['slices'], maximum_grains=64
    )
    body['settings']['controls'] = {'pressure': {}, 'pedal': {}}
    score = parse_score(json.dumps(data), 'json')
    assert isinstance(score, SampleInstrumentScore)
    assert score.body.maximum_grains == 64
    assert parse_score(score_toml(score)) == score
    assert parse_score(score_json(score), 'json') == score
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = prepare(score.body, events, seed=0)
    assert {
        a.source.kind for a in result.actions if isinstance(a, VoiceStart) and a.source
    } == {'wavetable', 'granular', 'partials'}
    for cap in (0, 4097):
        body['maximum_grains'] = cap
        with pytest.raises(ValueError):
            parse_score(json.dumps(data), 'json')
    del body['maximum_grains']
    body['slots'][0]['source']['scan'] = 0.75
    with pytest.raises(ValueError):
        parse_score(json.dumps(data), 'json')
    body['slots'] = body['slots'][2:]
    for source in instruments['invalid_sources']:
        body['slots'][0]['source'] = source
        with pytest.raises(ValueError):
            parse_score(json.dumps(data), 'json')


def test_generated_sampler_trace_preserves_source_and_lifecycle() -> None:
    case = _case()
    score = SampleInstrumentScore.model_validate(case['score'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    trace = prepare(score.body, events, seed=0)
    starts = [
        a.model_dump(
            mode='json',
            include={
                'template',
                'pitch_hz',
                'slice',
                'start_frame',
                'alignment_frames',
                'source',
            },
        )
        for a in trace.actions
        if isinstance(a, VoiceStart)
    ]
    assert starts == case['starts']
    assert [
        [a.tick, a.voice_id, a.cause, a.action]
        for a in trace.actions
        if isinstance(a, VoiceRetirement)
    ] == case['retirements']
    assert SampleTrace.model_validate_json(trace.model_dump_json()) == trace


def test_generated_sampler_rejects_invalid_source_declarations() -> None:
    case = _case()
    for invalid in case['invalid_slots']:
        raw = deepcopy(case['score'])
        raw['body']['slots'][0].update(invalid)
        with pytest.raises(ValidationError):
            parse_score(json.dumps(raw), 'json')


def test_additional_sources_round_trip_and_retain_pitch_in_trace() -> None:
    case = _case()
    for source in case['additional_sources']:
        raw = deepcopy(case['score'])
        raw['body']['slots'][0]['source'] = source
        score = parse_score(json.dumps(raw), 'json')
        assert isinstance(score, SampleInstrumentScore)
        slot = score.body.slots[0]
        assert isinstance(slot, GeneratedSampleSlot)
        assert slot.source == TypeAdapter(GeneratedSource).validate_python(source)
        assert parse_score(score_toml(score), 'toml') == score
        assert parse_score(score_json(score), 'json') == score
        events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
        trace = prepare(score.body, events, seed=0)
        first = next(a for a in trace.actions if isinstance(a, VoiceStart))
        assert first.source == slot.source
        assert first.pitch_hz == 440
        if isinstance(slot.source, NoiseSource):
            assert first.noise_key == stream_key(0, first.voice_id)
            assert SampleTrace.model_validate_json(trace.model_dump_json()) == trace
            other = prepare(score.body, events, seed=1)
            start = next(a for a in other.actions if isinstance(a, VoiceStart))
            assert start.noise_key != first.noise_key
        else:
            assert first.noise_key is None


def test_random_oscillator_phase_is_resolved_once_per_seeded_voice() -> None:
    case = _case()
    raw = case['score']
    raw['body']['slots'][0].update(
        random_phase=True, source={'kind': 'sine', 'phase_cycles': 0.0}
    )
    score = SampleInstrumentScore.model_validate(raw)
    assert parse_score(score_toml(score), 'toml') == score
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    trace = prepare(score.body, events, seed=0)
    first = next(a for a in trace.actions if isinstance(a, VoiceStart))
    assert first.oscillator_phase_cycles == case['random_phase_voice_zero_u53'] / 2**53
    assert SampleTrace.model_validate_json(trace.model_dump_json()) == trace
    retraced = prepare(score.body, events, seed=1)
    other = next(a for a in retraced.actions if isinstance(a, VoiceStart))
    assert other.oscillator_phase_cycles != first.oscillator_phase_cycles


def test_stereo_noise_routes_use_its_two_generated_inputs() -> None:
    case = _case()
    raw = case['score']
    authored = raw['body']['slots'][0]
    authored.update(case['stereo_noise'], processing={})
    score = SampleInstrumentScore.model_validate(raw)
    assert parse_score(score_toml(score), 'toml') == score
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    trace = prepare(score.body, events, seed=0)
    first = next(a for a in trace.actions if isinstance(a, VoiceStart))
    assert isinstance(first.source, NoiseSource) and first.source.stereo
    assert [r.input for r in first.channels] == ['left', 'right']
    authored['channels'][0]['input'] = 'mono'
    with pytest.raises(ValidationError, match='routes must use inputs left, right'):
        SampleInstrumentScore.model_validate(raw)


@pytest.mark.parametrize('kind', ['unison', 'oscillator_pair'])
def test_stereo_oscillators_preserve_source_and_shared_seeded_phase(kind: str) -> None:
    case = _case()
    raw = case['score']
    slot = raw['body']['slots'][0]
    slot.update(case[kind], processing={}, random_phase=True)
    score = SampleInstrumentScore.model_validate(raw)
    assert parse_score(score_toml(score), 'toml') == score
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    rendered = prepare(score.body, events, seed=0)
    first = next(a for a in rendered.actions if isinstance(a, VoiceStart))
    assert first.source == TypeAdapter(GeneratedSource).validate_python(
        case[kind]['source']
    )
    assert [r.input for r in first.channels] == ['left', 'right']
    assert first.oscillator_phase_cycles == case['random_phase_voice_zero_u53'] / 2**53
    slot['channels'][0]['input'] = 'mono'
    with pytest.raises(ValidationError, match='routes must use inputs left, right'):
        SampleInstrumentScore.model_validate(raw)


def test_oscillator_pair_parameters_require_the_matching_slot_source() -> None:
    case = _case()
    raw = case['score']
    slot = raw['body']['slots'][0]
    slot.update(case['oscillator_pair'], processing={})
    raw['body']['settings']['controls'] = {'depth': {}}
    slot['bindings'] = [
        {
            'kind': 'control',
            'name': 'depth',
            'control': 'depth',
            'callback': {'points': [0, 1]},
        }
    ]
    slot['modulation'] = {
        'sources': [{'name': 'depth', 'scope': 'part', 'minimum': 0, 'maximum': 1}],
        'parameters': [
            {
                'target': {'name': 'oscillator-pair', 'parameter': 'depth_scale'},
                'unit': 'ratio',
                'scope': 'voice',
                'minimum': -0.5,
                'default': 1,
                'maximum': 1,
            }
        ],
        'routes': [
            {
                'name': 'depth',
                'source': 'depth',
                'target': {'name': 'oscillator-pair', 'parameter': 'depth_scale'},
                'unit': 'ratio',
                'operation': 'multiply',
                'points': [{'input': 0, 'amount': 0}, {'input': 1, 'amount': -0.5}],
            }
        ],
    }
    score = SampleInstrumentScore.model_validate(raw)
    assert parse_score(score_toml(score), 'toml') == score

    slot.update(case['unison'], processing={})
    with pytest.raises(ValidationError, match='requires an oscillator pair source'):
        SampleInstrumentScore.model_validate(raw)


def _case() -> dict:
    return json.loads(Path('conformance/generated-sampler-sources.json').read_text())
