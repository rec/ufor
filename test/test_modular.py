import json
from pathlib import Path

import pytest
from pydantic import TypeAdapter

from ufor.codec import parse_score, score_json, score_toml
from ufor.events import PerformanceEvent
from ufor.modular import ModularClock, ModularScore
from ufor.synth import ModularVoice, SynthInstrumentScore
from ufor.synth_trace import VoiceStart, prepare


def test_subdivisions_round_from_the_original_edge() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    clock = ModularClock.model_validate(data['clock'])
    assert [clock.edge_frame(i) for i in range(len(data['edges']))] == data['edges']


def test_modular_voice_schedule_survives_start_and_interchange() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    score = data['voice']
    events = TypeAdapter(list[PerformanceEvent]).validate_python(data['events'])
    for fields, expected in [
        ({}, data['voice_order']),
        ({'modular': data['feedback']}, data['feedback_order']),
        ({'modular': data['synthesis']}, list(range(13))),
        (data['stepped'], list(range(20))),
    ]:
        score['body']['voices'][0].update(fields)
        instrument = parse_score(json.dumps(score), 'json')
        assert isinstance(instrument, SynthInstrumentScore)
        assert parse_score(score_toml(instrument)) == instrument
        assert parse_score(score_json(instrument), 'json') == instrument
        actions = prepare(instrument.body, events, seed=1).actions
        start = next(a for a in actions if isinstance(a, VoiceStart))
        assert start.pitch_hz == 440
        assert isinstance(start.settings, ModularVoice)
        schedule = start.settings.modular.prepare(48000)
        assert list(schedule.order) == expected
        if fields.get('modular') == data['synthesis']:
            assert schedule.inputs[2]['position'] == 0.25
            assert schedule.inputs[11]['density_hz'] == 20
            with pytest.raises(ValueError, match='waveguide'):
                start.settings.modular.prepare(768001)
        if schedule.delays:
            assert schedule.delays == (2,)
            assert schedule.inputs[2]['input'] == schedule.outputs['mono'] == 4


def test_spectral_morph_accepts_banks_of_different_lengths() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    score = data['stream']
    frame = [1.0, 220.0, -0.5] * 513
    score['body']['modules'][1] = {
        'name': 'carrier',
        'kind': 'spectral',
        'reference_hz': 220,
        'frequency_hz': 440,
        'source_rate': 48000,
        'frames': [frame],
        'morph_frames': [frame, frame],
    }
    instrument = parse_score(json.dumps(score), 'json')
    assert parse_score(score_toml(instrument)) == instrument
    frame[0] = -1
    with pytest.raises(ValueError):
        parse_score(json.dumps(score), 'json')


def test_invalid_voice_cables_and_sources() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    score = data['voice']
    for module in data['invalid_modules']:
        score['body']['voices'][0]['modular']['modules'][2] = module
        with pytest.raises(ValueError):
            parse_score(json.dumps(score), 'json')


def test_stream_rejects_voice_sources_and_unknown_ports() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    score = data['stream']
    score['body']['controls'] = {'gain': {}}
    for module in data['invalid_stream_modules']:
        score['body']['modules'][0] = module
        with pytest.raises(ValueError):
            parse_score(json.dumps(score), 'json')


def test_continuous_schedule_and_simultaneous_delays() -> None:
    data = json.loads(Path('conformance/modular.json').read_text())
    score = data['stream']
    stream = parse_score(json.dumps(score), 'json')
    assert isinstance(stream, ModularScore)
    assert parse_score(score_toml(stream)) == stream
    assert stream.body.prepare_offline(48000).outputs == {'main': 4, 'monitor': 0}
    del score['body']['end_frame']
    live = parse_score(json.dumps(score), 'json')
    assert isinstance(live, ModularScore)
    with pytest.raises(ValueError, match='end_frame'):
        live.body.prepare_offline(48000)
    with pytest.raises(ValueError, match='frequency_hz'):
        stream.body.prepare(440)
    with pytest.raises(ValueError):
        parse_score(json.dumps(score), 'json', max_records=3)
    for modules in (data['coupled'], data['coupled'][::-1]):
        score['body'].update(modules=modules, outputs={'main': 'first'})
        stream = parse_score(json.dumps(score), 'json')
        assert isinstance(stream, ModularScore)
        schedule = stream.body.prepare(48000)
        assert schedule.delays == (0, 1)
        assert not schedule.order
        assert [i['input'] for i in schedule.inputs] == [1, 0]
