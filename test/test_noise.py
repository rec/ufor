import json
from pathlib import Path
from struct import pack

import pytest
from pydantic import ValidationError

from ufor import noise, synth_trace
from ufor.events import Release, Trigger
from ufor.noise import brown_sample, pink_sample, stream_key, white_sample, white_word
from ufor.synth import NoiseVoice, SynthInstrument


def voice() -> NoiseVoice:
    return NoiseVoice.model_validate(
        {
            'name': 'wind',
            'noise': 'white',
            'mapping': {'lowest_key': 0, 'highest_key': 127, 'pitch_tracking': False},
            'channels': [{'input': 'mono', 'output': 'mono', 'gain': 1}],
        }
    )


def test_noise_stream_keys_match_portable_vectors() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/noise-v1.json').read_text()
    )
    for v in vectors['keys']:
        assert stream_key(v['seed'], v['voice_id']) == v['key']
    for v in vectors['samples']:
        assert white_word(v['key'], v['index']) == v['word']
        assert white_sample(v['key'], v['index']) == v['sample']
    for s in [-1, 2**64, True]:
        with pytest.raises(ValueError, match='64-bit'):
            stream_key(s, 'voice-0')


def test_noise_preparation_preserves_stream_identity_through_json() -> None:
    definition = SynthInstrument(voices=[voice()])
    events = [
        Trigger(tick=i, ordinal=0, part='main', trigger_id=f'n{i}', key=60)
        for i in (0, 1)
    ]
    events.append(Release(tick=48000, ordinal=0, part='main', trigger_id='n0'))
    trace = synth_trace.prepare(definition, events, seed=0)
    starts = [a for a in trace.actions if isinstance(a, synth_trace.VoiceStart)]
    assert [a.noise_key for a in starts] == [
        stream_key(0, 'voice-0'),
        stream_key(0, 'voice-1'),
    ]
    assert starts[0].noise_key != starts[1].noise_key
    assert trace == synth_trace.prepare(definition, events, seed=0)
    assert synth_trace.SynthTrace.model_validate_json(trace.model_dump_json()) == trace
    assert trace.actions[-1].action == 'release'
    with pytest.raises(ValidationError, match='stream key'):
        synth_trace.VoiceStart.model_validate(
            starts[0].model_dump() | {'noise_key': None}
        )


@pytest.mark.parametrize(
    'change',
    [
        {'frequency_offset_hz': 1},
        {'processing': {'tuning_cents': 1}},
        {'mapping': {'lowest_key': 0, 'highest_key': 127, 'reference_pitch_hz': 440}},
        {
            'modulation': {
                'parameters': [
                    {
                        'target': {'name': 'processing', 'parameter': 'tuning_cents'},
                        'unit': 'cents',
                        'scope': 'voice',
                        'minimum': 0,
                        'maximum': 1200,
                        'default': 0,
                    }
                ]
            }
        },
    ],
)
def test_noise_rejects_unsupported_source_settings(change: dict[str, object]) -> None:
    with pytest.raises(ValidationError):
        NoiseVoice.model_validate(voice().model_dump() | change)


@pytest.mark.parametrize(
    'color', ['white', 'pink', 'brown', {'kind': 'dust', 'density_hz': '2 kHz'}]
)
def test_noise_score_round_trips_through_codec(color: object) -> None:
    from ufor.codec import parse_score, score_toml
    from ufor.synth import SynthInstrumentScore

    raw = json.loads(Path('conformance/synth-instrument.json').read_text())
    raw['body']['voices'] = [voice().model_dump(mode='json') | {'noise': color}]
    raw['body']['voices'][0]['channels'][0]['output'] = raw['outputs'][0]['stream'][
        'channels'
    ][0]
    document = SynthInstrumentScore.model_validate(raw)
    assert parse_score(score_toml(document)) == document


def test_colored_noise_matches_portable_vectors() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/colored-noise-v1.json').read_text()
    )
    for color in vectors['colors'] + vectors['sources']:
        definition = SynthInstrument(
            voices=[NoiseVoice.model_validate(vectors['voice'] | {'noise': color})]
        )
        trace = synth_trace.prepare(
            definition,
            [Trigger(tick=0, ordinal=0, part='main', trigger_id='note', key=60)],
            seed=0,
        )
        restored = synth_trace.SynthTrace.model_validate_json(trace.model_dump_json())
        (start,) = (
            a for a in restored.actions if isinstance(a, synth_trace.VoiceStart)
        )
        assert isinstance(start.settings, NoiseVoice)
        assert start.settings.model_dump(mode='json')['noise'] == color
        assert start.noise_key == stream_key(0, 'voice-0')
        source = start.settings.noise
        constants = noise.coefficients(source, 48000)
        state = [0.0] * noise.memory_size(source)
        for i in range(8):
            noise.sample(source, 0, i, 48000, constants, state)
        saved = state.copy()
        assert noise.sample(source, 0, 8, 48000, constants, state) == noise.sample(
            source, 0, 8, 48000, constants, saved
        )
    for color in vectors['invalid_colors']:
        with pytest.raises(ValidationError):
            NoiseVoice.model_validate(vectors['voice'] | {'noise': color})

    for case in reversed(vectors['pink']):
        assert (
            pack('>d', pink_sample(case['key'], case['index'])).hex()
            == case['sample_bits']
        )
    for case in vectors['brown']:
        expected = case['samples']
        cursor = case['resume_at']
        for start in (0, cursor):
            previous = 0.0 if start == 0 else expected[start - 1]
            for index in range(start, len(expected)):
                previous = brown_sample(
                    case['key'], index, previous, case['sample_rate']
                )
                assert previous == pytest.approx(expected[index], abs=1e-15, rel=0)


@pytest.mark.parametrize(
    ('index', 'previous', 'sample_rate'),
    [
        (0, 0.1, 48000),
        (1, 1.1, 48000),
        (1, float('nan'), 48000),
        (0, 0, 0),
        (0, 0, float('inf')),
        (0, 0, float('nan')),
    ],
)
def test_brown_noise_rejects_invalid_state_or_rate(
    index: int,
    previous: float,
    sample_rate: float,
) -> None:
    with pytest.raises(ValueError):
        brown_sample(0, index, previous, sample_rate)


def test_colored_noise_flat_slope_is_white() -> None:
    source = noise.Colored(kind='colored', slope_db_per_octave=0)
    constants = noise.coefficients(source, 48000)
    state = [0.0] * noise.memory_size(source)
    for i in range(16):
        assert noise.sample(source, 42, i, 48000, constants, state) == white_sample(
            42, i
        )


def test_noise_band_must_fit_the_sample_rate() -> None:
    source = noise.BandLimited(kind='band_limited', low_hz=400, high_hz=24000)
    with pytest.raises(ValueError, match='Nyquist'):
        noise.coefficients(source, 48000)
