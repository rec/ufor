"""Verify the settings body and authored target contract in both formats."""

import json
from cmath import exp
from math import log, sin, sinh, tau
from pathlib import Path

import pytest

from ufor import codec
from ufor.codec import parse_score, parse_sound_settings, sound_settings_text
from ufor.events import LFOChange
from ufor.modulation import Target
from ufor.samples.controls import ControlDeclaration
from ufor.samples.instrument import SampleInstrumentScore
from ufor.samples.processing import (
    EqualizerBand,
    EqualizerResponse,
    ResolvedTarget,
    ResonantFilter,
    SoundSettings,
    biquad_coefficients,
)
from ufor.synth import SynthVoice

CORPUS = Path(__file__).resolve().parents[1] / 'conformance'
CASES = json.loads((CORPUS / 'sound-settings.json').read_text())


def test_settings_writer_counts_emitted_defaults(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    text = '{"processing": {}}'
    monkeypatch.setattr(codec, 'MAX_SCORE_CHARACTERS', len(text))
    settings = parse_sound_settings(text, 'json')
    with pytest.raises(ValueError, match='characters'):
        sound_settings_text(settings, 'json')


@pytest.mark.parametrize('rate', [44100, 96000])
@pytest.mark.parametrize('gain', [-12, 0, 12])
def test_peaking_eq_has_unity_dc_and_authored_center_gain(rate: int, gain: int) -> None:
    band = EqualizerBand(name='peak', frequency_hz=7500, gain_db=gain, resonance=1.5)
    c = band.biquad_coefficients(rate)
    assert (c.b0 + c.b1 + c.b2) / (1 + c.a1 + c.a2) == pytest.approx(1)
    z = exp(-1j * tau * 7500 / rate)
    response = (c.b0 + c.b1 * z + c.b2 * z**2) / (1 + c.a1 * z + c.a2 * z**2)
    assert abs(response) == pytest.approx(10 ** (gain / 20))
    with pytest.raises(ValueError, match='Nyquist'):
        band.biquad_coefficients(15000)


@pytest.mark.parametrize('gain', [-12, 0, 12])
@pytest.mark.parametrize(
    'response', [EqualizerResponse.low_shelf, EqualizerResponse.high_shelf]
)
def test_shelf_eq_applies_gain_on_its_side_of_the_center(
    gain: int, response: EqualizerResponse
) -> None:
    band = EqualizerBand(
        name='shelf', frequency_hz=7500, gain_db=gain, resonance=0.8, response=response
    )
    c = band.biquad_coefficients(48000)
    dc_gain, nyquist_gain = (
        (gain, 0) if response == EqualizerResponse.low_shelf else (0, gain)
    )
    for z, expected in [
        (1, dc_gain),
        (exp(-1j * tau * 7500 / 48000), gain / 2),
        (-1, nyquist_gain),
    ]:
        actual = (c.b0 + c.b1 * z + c.b2 * z**2) / (1 + c.a1 * z + c.a2 * z**2)
        assert abs(actual) == pytest.approx(10 ** (expected / 20), abs=1e-12)


@pytest.mark.parametrize('rate, frequency', [(48000, 7500), (96000, 17500)])
@pytest.mark.parametrize('response', list(EqualizerResponse))
def test_eq_octave_width_matches_the_digital_q_at_each_center(
    rate: int, frequency: int, response: EqualizerResponse
) -> None:
    bandwidth = 1.5
    omega = tau * frequency / rate
    q = 1 / (2 * sinh(log(2) * bandwidth * omega / (2 * sin(omega))))
    by_octaves = EqualizerBand(
        name='band',
        frequency_hz=frequency,
        gain_db=9,
        response=response,
        bandwidth_octaves=bandwidth,
    )
    by_q = EqualizerBand(
        name='band', frequency_hz=frequency, gain_db=9, response=response, resonance=q
    )
    assert by_octaves.biquad_coefficients(rate).model_dump() == pytest.approx(
        by_q.biquad_coefficients(rate).model_dump(), abs=1e-14
    )
    template = by_octaves.model_copy(
        update={'frequency_hz': 400, 'gain_db': -3, 'bandwidth_octaves': 2}
    )
    assert template.biquad_coefficients(
        rate, frequency_hz=frequency, gain_db=9, width=bandwidth
    ) == by_octaves.biquad_coefficients(rate)
    with pytest.raises(ValueError, match='width'):
        template.biquad_coefficients(rate, width=0)


@pytest.mark.parametrize('fields', [{}, {'resonance': 1, 'bandwidth_octaves': 1}])
def test_eq_requires_exactly_one_width(fields: dict[str, int]) -> None:
    with pytest.raises(ValueError, match='exactly one'):
        EqualizerBand.model_validate(
            {'name': 'band', 'frequency_hz': 7500, 'gain_db': 9, **fields}
        )


@pytest.mark.parametrize(
    'case', json.loads((CORPUS / 'filter-cutoff.json').read_text())
)
def test_biquad_respects_authored_cutoff_policy(case: dict) -> None:
    definition = ResonantFilter.model_validate(
        dict(
            name='tone',
            response=case['response'],
            cutoff_hz=case['cutoff'],
            q=1.0,
            nyquist_ratio=0.5,
            boundary=case['boundary'],
        )
    )
    rate = case['rate']
    if 'bounds' in case:
        assert list(definition.cutoff_bounds(rate)) == case['bounds']
    else:
        with pytest.raises(ValueError):
            definition.cutoff_bounds(rate)
    if 'coefficients' in case:
        coefficients = biquad_coefficients(definition, rate)
        assert list(coefficients.model_dump().values()) == pytest.approx(
            case['coefficients'], abs=1e-14
        )
    else:
        with pytest.raises(ValueError):
            biquad_coefficients(definition, rate)


@pytest.mark.parametrize('case', CASES['rejected'], ids=lambda c: c['id'])
def test_invalid_portable_settings(case: dict) -> None:
    with pytest.raises(ValueError):
        parse_sound_settings(json.dumps(case['input']), 'json')


@pytest.mark.parametrize('case', CASES['accepted'], ids=lambda c: c['id'])
def test_portable_settings_and_context(case: dict) -> None:
    authored = case['input']
    text = json.dumps(authored)
    settings = parse_sound_settings(text, 'json')
    if 'sample_commands' in case:
        score_data = json.loads((CORPUS / 'instrument.json').read_text())
        layer = score_data['body']['settings']
        layer.update(authored)
        layer['controls'].update({n: {} for n in case['unresolved_controls']})
        score = parse_score(json.dumps(score_data), 'json')
        assert isinstance(score, SampleInstrumentScore)
        for command in case['sample_commands']:
            event = LFOChange.model_validate(command['input'])
            if command['accepted']:
                score.body.validate_event(event)
            else:
                with pytest.raises(ValueError, match='LFO commands cannot address'):
                    score.body.validate_event(event)
    if 'records' in case:
        count = case['records']
        bounded = parse_sound_settings(text, 'json', max_records=count)
        encoded = sound_settings_text(bounded, 'json', max_records=count)
        parse_sound_settings(encoded, 'json', max_records=count)
        with pytest.raises(ValueError):
            parse_sound_settings(text, 'json', max_records=count - 1)
    checks = settings.validate_context()
    assert [b.control for b in settings.bindings if b.kind == 'control'] == (
        checks.unresolved_controls
    )
    assert checks.unresolved_controls == case.get('unresolved_controls', [])
    assert [[t.name, t.parameter] for t in checks.unresolved_targets] == case.get(
        'unresolved_targets', []
    )
    if checks.unresolved_controls or checks.unresolved_targets:
        with pytest.raises(ValueError):
            checks.require_complete()
    else:
        checks.require_complete()
    if 'controls' in case:
        controls = {
            n: ControlDeclaration.model_validate(v) for n, v in case['controls'].items()
        }
        wrong = {
            n: ControlDeclaration.model_validate(v)
            for n, v in case['wrong_controls'].items()
        }
        settings.validate_context(controls).require_complete()
        for supplied in ({}, wrong):
            with pytest.raises(ValueError):
                settings.validate_context(supplied)
        with pytest.raises(ValueError):
            settings.validate_context(controls, max_records=case['records'])
        settings.validate_context(
            controls, max_records=case['records'] + 1
        ).require_complete()
    if 'materialized' in case:
        concrete = authored | {'envelfos': case['materialized']}
        parse_sound_settings(
            json.dumps(concrete), 'json'
        ).validate_context().require_complete()
        with pytest.raises(ValueError):
            parse_sound_settings(
                json.dumps(authored | {'envelfos': case['incompatible']}), 'json'
            )
    restored = parse_sound_settings(sound_settings_text(settings, 'toml'), 'toml')
    assert (
        parse_sound_settings(
            sound_settings_text(settings, 'json'), 'json'
        ).validate_context()
        == checks
    )
    assert restored.validate_context() == checks
    assert restored.processing == settings.processing
    assert restored.modulation == settings.modulation
    assert restored.bindings == settings.bindings
    for value in (settings, restored):
        if 'filter_order' in case:
            assert [f.name for f in value.processing.filters] == case['filter_order']
        if 'generator_order' in case:
            assert list(value.envelfos) == case['generator_order']
        for name, parameter, unit, default, *timing in case.get('targets', []):
            resolved = value.resolve_target(Target(name=name, parameter=parameter))
            assert isinstance(resolved, ResolvedTarget)
            assert (resolved.unit, resolved.default_value) == (unit, default)
            duration = str(resolved.duration) if resolved.duration is not None else None
            assert (duration, resolved.scope) == tuple(timing or (None, None))
        for name, parameter in case.get('unknown', []):
            with pytest.raises(ValueError):
                value.resolve_target(Target(name=name, parameter=parameter))


def test_toml_keeps_authored_generator_order() -> None:
    settings = parse_sound_settings(
        (CORPUS / 'sound-settings-order.toml').read_text(), 'toml'
    )
    assert list(settings.envelfos) == ['z-beat', 'a-held']


def test_route_depth_is_sampler_specific() -> None:
    settings = next(
        c['input']
        for c in CASES['accepted']
        if c['id'] == 'independent-sampler-route-depths'
    )
    document = json.loads((CORPUS / 'instrument.json').read_text())
    layer = document['body']['settings']
    layer.update(settings)
    layer['controls'].update({'pitch-cc': {}, 'volume-cc': {}, 'cutoff-cc': {}})
    score = parse_score(json.dumps(document), 'json')
    assert isinstance(score, SampleInstrumentScore)
    score.body.settings.validate_context(
        score.body.settings.controls
    ).require_complete()
    layer['controls']['pitch-cc'] = {'polarity': 'bipolar'}
    with pytest.raises(ValueError, match='Callback controls require a unipolar'):
        parse_score(json.dumps(document), 'json')

    synth = json.loads((CORPUS / 'synth-voice-sources.json').read_text())
    with pytest.raises(ValueError, match='Route depth requires a sampler instrument'):
        SynthVoice.model_validate(synth['template'] | synth['sources'][0] | settings)


def test_route_depth_rejects_an_unbounded_or_nongenerator_dependency() -> None:
    settings = next(
        c['input']
        for c in CASES['accepted']
        if c['id'] == 'independent-sampler-route-depths'
    )
    document = json.loads(json.dumps(settings))
    document['modulation']['routes'][2]['points'][1]['amount'] = 1.6
    with pytest.raises(ValueError, match='Route depth control range exceeds'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['modulation']['routes'][5]['points'][1]['amount'] = -1.6
    with pytest.raises(ValueError, match='Route depth control range exceeds'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['modulation']['routes'][10]['points'][1]['amount'] = 1.5
    with pytest.raises(ValueError, match='Route depth control range exceeds'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['modulation']['routes'][2]['source'] = 'wobble'
    with pytest.raises(ValueError, match='Route depth requires control bindings'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['bindings'][2]['callback']['points'][1] = -0.5
    with pytest.raises(ValueError, match='Callback control points exceed'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['bindings'][2]['callback']['initial'] = 1.5
    with pytest.raises(ValueError, match='Callback control initial value exceeds'):
        parse_sound_settings(json.dumps(document), 'json')
    document = json.loads(json.dumps(settings))
    document['envelfos']['wobble'].update(center=0.25, depth=0.5)
    with pytest.raises(ValueError, match='Route depth requires a centered voice LFO'):
        parse_sound_settings(json.dumps(document), 'json')


def test_portable_validation_rechecks_existing_settings() -> None:
    settings = SoundSettings()
    settings.processing.filters.extend([object()])  # type: ignore[list-item]
    with pytest.raises(ValueError):
        SoundSettings.model_validate(settings, context={'portable': True})


def test_large_settings_use_one_configurable_budget() -> None:
    budget = CASES['budget']
    data = {
        'processing': {
            'equalizer': [
                {'name': f'band-{i}', 'frequency_hz': 20, 'gain_db': 0, 'resonance': 1}
                for i in range(budget['band_count'])
            ]
        }
    }
    text = json.dumps(data)
    with pytest.raises(ValueError):
        parse_sound_settings(text, 'json')
    settings = parse_sound_settings(text, 'json', max_records=budget['records'])
    settings.validate_context(max_records=budget['records']).require_complete()
    assert len(settings.processing.equalizer) == budget['band_count']
