import json
from pathlib import Path
from typing import Literal

import pytest

from ufor.codec import parse_score, score_json, score_schema, score_toml


def test_every_score_kind_round_trips_in_json_and_toml() -> None:
    root = Path(__file__).resolve().parents[1]
    cases = json.loads((root / 'conformance/score-interchange.json').read_text())
    assert cases.keys() == score_schema()['discriminator']['mapping'].keys()
    for kind, case in cases.items():
        path = root / case['path']
        text = path.read_bytes().decode()
        format: Literal['json', 'toml'] = 'toml' if path.suffix == '.toml' else 'json'
        if 'field' in case:
            text = json.dumps(json.loads(text)[case['field']])
        maximum = case.get('records', 10000)
        score = parse_score(text, format, max_records=maximum)
        assert score.kind == kind
        encoded_json = score_json(score, max_records=maximum)
        assert f'"kind":"{kind}"' in encoded_json
        encoded_toml = score_toml(score, max_records=maximum)
        assert parse_score(encoded_json, 'json', max_records=maximum) == score, kind
        assert parse_score(encoded_toml, 'toml', max_records=maximum) == score, kind
        if 'records' in case:
            with pytest.raises(ValueError, match='exceeds .* records'):
                parse_score(text, format, max_records=maximum - 1)
            with pytest.raises(ValueError, match='exceeds .* records'):
                score_json(score, max_records=maximum - 1)


def test_sampler_budget_includes_inherited_slot_settings() -> None:
    root = Path(__file__).resolve().parents[1]
    score = json.loads((root / 'conformance/instrument.json').read_text())
    slot = score['body']['slots'][0]
    slot['group'] = 'shared-envelope'
    score['body']['groups'] = [
        {'name': slot['group'], 'envelope': slot.pop('envelope')}
    ]
    text = json.dumps(score)

    instrument = parse_score(text, 'json', max_records=141)
    assert parse_score(score_json(instrument, max_records=141), 'json') == instrument
    with pytest.raises(ValueError, match='exceeds 140 records'):
        parse_score(text, 'json', max_records=140)


def test_sampler_writers_preserve_a_fractional_start_delay() -> None:
    root = Path(__file__).resolve().parents[1]
    score = json.loads((root / 'conformance/instrument.json').read_text())
    score['body']['slots'][0]['playback']['start_delay_seconds'] = '1/15 s'
    instrument = parse_score(json.dumps(score), 'json')

    for format, writer in (('json', score_json), ('toml', score_toml)):
        encoded = writer(instrument)
        assert '"1/15 s"' in encoded
        assert parse_score(encoded, format) == instrument


def test_fm_score_budget_includes_default_operator_envelopes() -> None:
    root = Path(__file__).resolve().parents[1] / 'conformance'
    corpus = json.loads((root / 'fm-graph.json').read_text())
    score = json.loads((root / 'synth-instrument.json').read_text())
    voice = score['body']['voices'][0]
    del voice['oscillator']
    voice.update(corpus['voice_settings'], fm=corpus['graph'])
    text = json.dumps(score)
    maximum = corpus['score_records']

    prepared = parse_score(text, 'json', max_records=maximum)
    with pytest.raises(ValueError, match='exceeds .* records'):
        parse_score(text, 'json', max_records=maximum - 1)
    for format, writer in (('json', score_json), ('toml', score_toml)):
        encoded = writer(prepared, max_records=maximum)
        assert parse_score(encoded, format, max_records=maximum) == prepared
        with pytest.raises(ValueError, match='exceeds .* records'):
            writer(prepared, max_records=maximum - 1)


def test_tx81z_score_budget_includes_shared_output_and_lfo_routing() -> None:
    root = Path(__file__).resolve().parents[1] / 'conformance'
    text = (root / 'tx81z-lfo.json').read_text()
    score = parse_score(text, 'json', max_records=19)
    assert (
        parse_score(score_toml(score, max_records=19), 'toml', max_records=19) == score
    )
    with pytest.raises(ValueError, match='exceeds 18 records'):
        parse_score(text, 'json', max_records=18)


@pytest.mark.parametrize('filter_enabled', [False, True])
def test_sampler_writers_preserve_omitted_processing_records(
    filter_enabled: bool,
) -> None:
    root = Path(__file__).resolve().parents[1]
    score = json.loads((root / 'conformance/instrument.json').read_text())
    slot = score['body']['slots'][0]
    if filter_enabled:
        slot['processing']['filters'] = [
            {'name': 'tone', 'response': 'lowpass', 'cutoff_hz': 1000}
        ]
        maximum = 142
    else:
        del slot['processing']
        maximum = 140

    instrument = parse_score(json.dumps(score), 'json', max_records=maximum)
    assert (
        parse_score(
            score_json(instrument, max_records=maximum), 'json', max_records=maximum
        )
        == instrument
    )
    assert (
        parse_score(
            score_toml(instrument, max_records=maximum), 'toml', max_records=maximum
        )
        == instrument
    )
