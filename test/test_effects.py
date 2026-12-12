import json
from math import fsum, sqrt
from pathlib import Path

import pytest
from pydantic import TypeAdapter, ValidationError

from ufor import audio_effects, modulation
from ufor.codec import parse_score, score_json
from ufor.samples.processing import ModulationSettings
from ufor.synth import NoiseVoice

DATA = json.loads((Path(__file__).parents[1] / 'conformance/effects.json').read_text())


def test_modal_bank_placements_and_limits() -> None:
    root = Path(__file__).parents[1] / 'conformance'
    case = json.loads((root / 'modal-bank.json').read_text())
    context = {'portable': True}
    graph = audio_effects.EffectGraph.model_validate(case['graph'], context=context)
    processor = graph.processors[0]
    assert isinstance(processor, audio_effects.ModalBank)
    assert processor.bank.modes[0].frequency_hz == 440
    assert processor.bank.modes[0].decay_seconds == 2
    for action in case['actions']:
        audio_effects.validate_action(
            graph, audio_effects.ParameterAction.model_validate(action)
        )
    bank = case['graph']['processors'][0]['bank']
    voice = case['voice']
    voice['processing'] = {'modal_bank': bank}
    noise = NoiseVoice.model_validate(voice, context=context)
    assert noise.processing.modal_bank == processor.bank
    voice['modulation']['parameters'][1]['maximum'] = 1.1
    with pytest.raises(ValueError):
        NoiseVoice.model_validate(voice, context=context)
    sample = json.loads((root / 'instrument.json').read_text())
    sample['body']['slots'][0].setdefault('processing', {})['modal_bank'] = bank
    score = parse_score(json.dumps(sample), 'json')
    assert parse_score(score_json(score), 'json') == score
    assert 'modal_bank' in score_json(score)
    sample['body']['settings'].setdefault('processing', {})['modal_bank'] = bank
    with pytest.raises(ValueError):
        parse_score(json.dumps(sample), 'json')
    for fields in [*case['invalid'], {'modes': bank['modes'][:1] * 65}]:
        with pytest.raises(ValueError):
            audio_effects.ModalBank.model_validate(
                {'name': 'body', 'bank': bank | fields}, context=context
            )


def test_processor_order_finishes_each_sorted_layer_before_the_next() -> None:
    graph = {'z': set(), 'b': {'z'}, 'c': {'z'}, 'a': {'b', 'c'}, 'd': {'a'}}
    assert audio_effects.stable_order(graph) == ['z', 'b', 'c', 'a', 'd']
    graph['z'].add('d')
    with pytest.raises(ValueError, match='cycle'):
        audio_effects.stable_order(graph)


def test_latency_checks_each_processor_and_the_complete_path() -> None:
    definition = DATA['graph']
    graph = audio_effects.EffectGraph.model_validate(
        {
            **definition,
            'inputs': definition['inputs'][:1],
            'processors': [
                {'kind': 'limiter', 'name': n, 'lookahead_seconds': float(2**62)}
                for n in ('trim', 'ring')
            ],
            'connections': [
                definition['connections'][0],
                {**definition['connections'][1], 'port': 'input'},
            ],
        }
    )
    with pytest.raises(ValueError, match='latency'):
        graph.latencies(1)
    for seconds in (1e20, 1e308):
        limiter = audio_effects.Limiter(name='limit', lookahead_seconds=seconds)
        with pytest.raises(ValueError, match='latency'):
            audio_effects.processor_latency(limiter, 48000)
    assert (
        audio_effects.processor_latency(audio_effects.Limiter(name='limit'), 44100)
        == 221
    )
    for rate in (True, 1.5, 2**63):
        with pytest.raises(ValueError, match='sample rate'):
            graph.latencies(rate)


def test_pitch_tracker_uses_a_mono_detector_and_existing_follower_binding() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/follower.json').read_text()
    )
    graph = data['graph']
    index = next(i for i, p in enumerate(graph['processors']) if p['name'] == 'level')
    graph['processors'][index] = {'name': 'level', 'kind': 'pitch_tracker'}
    graph['inputs'][0]['channels'] = ['left', 'right']
    with pytest.raises(ValueError, match='mono input'):
        audio_effects.EffectGraph.model_validate(graph)
    graph['inputs'][0]['channels'] = ['mono']
    prepared = audio_effects.EffectGraph.model_validate(graph)
    assert prepared.output_channels() == graph['inputs'][0]['channels']
    latencies = prepared.latencies(48000)
    assert latencies['level'] == latencies['detector_shape'] == 48


def test_follower_capture_is_explicitly_enabled() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/follower.json').read_text()
    )
    for action_type in (
        audio_effects.CaptureAction,
        audio_effects.CaptureReleaseAction,
    ):
        action = action_type(tick=16, ordinal=0, processor='level')
        graph = audio_effects.EffectGraph.model_validate(data['graph'])
        with pytest.raises(ValueError, match='sample-and-hold'):
            audio_effects.validate_action(graph, action)
    follower = next(p for p in data['graph']['processors'] if p['name'] == 'level')
    follower['sample_and_hold'] = True
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    for action_type in (
        audio_effects.CaptureAction,
        audio_effects.CaptureReleaseAction,
    ):
        audio_effects.validate_action(
            graph, action_type(tick=16, ordinal=0, processor='level')
        )


def test_restoration_profiles_prepare_fixed_delays_and_noise_bounds() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/restoration.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.latencies(48000) == {'declick': 1, 'denoise': 1025}
    for node, field, invalid in [
        (0, 'threshold', 0),
        (1, 'noise_magnitude', -1),
        (1, 'minimum_gain', 1.01),
    ]:
        wire = graph.model_dump()
        wire['processors'][node][field] = invalid
        with pytest.raises(ValidationError):
            audio_effects.EffectGraph.model_validate(wire)


def test_spectral_morph_prepares_aligned_channels_and_morph_action() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/spectral-morph.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000)['blend'] == 1024
    action = audio_effects.ParameterAction.model_validate(data['action'])
    audio_effects.validate_action(graph, action)
    with pytest.raises(ValueError, match='spectral morph'):
        audio_effects.validate_action(graph, action.model_copy(update={'value': 1.01}))
    data['graph']['inputs'][1]['channels'].reverse()
    with pytest.raises(ValueError, match='matching channel layouts'):
        audio_effects.EffectGraph.model_validate(data['graph'])


def test_spectral_delay_requires_a_complete_causal_partition() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/spectral-delay.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000)['echo'] == 1024
    for index, field, invalid in [
        (0, 'feedback', 0.2),
        (1, 'upper_bin', 16),
        (1, 'delay_hops', 65),
        (1, 'feedback', 0.96),
        (2, 'upper_bin', 512),
    ]:
        wire = graph.model_dump()
        wire['processors'][0]['bands'][index][field] = invalid
        with pytest.raises(ValidationError):
            audio_effects.EffectGraph.model_validate(wire)


def test_spectral_blur_declares_latency_and_rejects_unbounded_history() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/spectral-blur.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000)['blur'] == 1024
    with pytest.raises(ValueError, match='freeze'):
        audio_effects.validate_action(
            graph,
            audio_effects.FreezeAction(
                tick=16, ordinal=0, processor='blur', frozen=True
            ),
        )
    for invalid in (
        {'time_hops': 0},
        {'time_hops': 9},
        {'frequency_radius_bins': 9},
    ):
        with pytest.raises(ValidationError):
            audio_effects.SpectralBlur.model_validate({'name': 'blur', **invalid})


def test_equalizer_admits_the_authored_band_controls() -> None:
    recipe = json.loads(
        (Path(__file__).parents[1] / 'conformance/equalizer.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(recipe['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000)['tone'] == 0
    actions = TypeAdapter(list[audio_effects.EffectAction]).validate_python(
        recipe['actions']
    )
    for action in actions:
        audio_effects.validate_action(graph, action)
    with pytest.raises(ValueError, match='unknown equalizer parameter'):
        audio_effects.validate_action(
            graph,
            audio_effects.ParameterAction(
                tick=100,
                ordinal=2,
                processor='tone',
                parameter='body-resonance',
                value=1,
            ),
        )


def test_vocoder_prepares_independent_carrier_and_modulator_bands() -> None:
    graph = audio_effects.vocoder_graph(
        'voice',
        audio_effects.AttachmentScope.master,
        audio_effects.GraphInput(
            name='main', channels=['left', 'right'], source=audio_effects.MainStream()
        ),
        audio_effects.GraphInput(
            name='key', channels=['mono'], source=audio_effects.HostStream(stream='key')
        ),
        [450, 1800],
        1024,
        detector_full_scale=0.8,
    )
    saved = audio_effects.EffectGraph.model_validate_json(graph.model_dump_json())
    assert saved == graph
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000)['voice'] == 0
    assert [r.target.name for r in graph.modulation.routes] == [
        'voice-gain-0',
        'voice-gain-1',
    ]
    assert all(r.points[-1].input == 0.8 for r in graph.modulation.routes)


def test_resonant_delay_exposes_nominal_decay_and_preserves_fixed_tuning() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/resonant-delay.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data)
    assert graph.output_channels() == ['left', 'right']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    audio_effects.validate_action(
        graph,
        audio_effects.ParameterAction(
            tick=0,
            ordinal=0,
            processor='string',
            parameter='decay_seconds',
            value='2 s',
            duration_frames=64,
        ),
    )
    for parameter, value in [
        ('frequency_hz', 220),
        ('damping_hz', 3000),
        ('feedback', 0.9),
        ('decay_seconds', 0),
    ]:
        with pytest.raises(ValueError):
            audio_effects.validate_parameter(graph.processors[0], parameter, value)
    with pytest.raises(ValueError, match='state_floor'):
        audio_effects.ResonantDelay(name='string', frequency_hz=440, state_floor=1e-6)


def test_matrix_delay_preserves_layout_and_exposes_shared_delay_controls() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/matrix-delay.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data)
    assert graph.output_channels() == ['left', 'right']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    for parameter, value in [
        ('delay_seconds', '20 ms'),
        ('feedback', 0.7),
        ('damping_hz', '2 kHz'),
    ]:
        audio_effects.validate_action(
            graph,
            audio_effects.ParameterAction(
                tick=0, ordinal=0, processor='echo', parameter=parameter, value=value
            ),
        )
    data['inputs'][0]['channels'] = ['mono']
    with pytest.raises(ValueError, match='input channel count'):
        audio_effects.EffectGraph.model_validate(data)


@pytest.mark.parametrize('profile', ['doubling', 'ensemble', 'adt'])
@pytest.mark.parametrize('stereo', [False, True])
def test_modulated_multitap_preserves_authored_voices_and_stereo_routing(
    profile: str, stereo: bool
) -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/modulated-multitap.json').read_text()
    )
    recipe = next(p for p in data['profiles'] if p['name'] == profile)
    taps = [audio_effects.ModulatedTap.model_validate(t) for t in recipe['taps']]
    if stereo:
        taps = [
            t.model_copy(
                update={
                    'delay': t.delay.model_copy(
                        update={
                            'channel_phase_offsets': t.delay.channel_phase_offsets * 2
                        }
                    )
                }
            )
            for t in taps
        ]
    graph = audio_effects.modulated_multitap_graph(
        profile,
        audio_effects.AttachmentScope.host,
        audio_effects.GraphInput(
            name='main',
            channels=['left', 'right'] if stereo else ['centre'],
            source=audio_effects.MainStream(),
        ),
        taps,
        256,
        recipe['dry_gain_db'],
        owner='host',
    )
    assert graph.output_channels() == ['left', 'right']
    assert graph.owner == 'host'
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    assert all(n == 0 for n in graph.latencies(48000).values())
    delays = [
        p for p in graph.processors if isinstance(p, audio_effects.ModulatedDelay)
    ]
    assert delays == [
        t.delay.model_copy(update={'name': f'{profile}-tap-{t.delay.name}'})
        for t in taps
    ]
    assert not any(isinstance(p, audio_effects.TapDelay) for p in graph.processors)
    for parameter, value in [
        ('base_delay_seconds', 0.02),
        ('depth_seconds', 0.001),
        ('rate_hz', 0.5),
    ]:
        audio_effects.validate_action(
            graph,
            audio_effects.ParameterAction(
                tick=0,
                ordinal=0,
                processor=f'{profile}-tap-one',
                parameter=parameter,
                value=value,
            ),
        )


def test_modulated_multitap_rejects_empty_and_duplicate_voice_names() -> None:
    source = audio_effects.GraphInput(
        name='main', channels=['mono'], source=audio_effects.MainStream()
    )
    voice = audio_effects.ModulatedTap(
        delay=audio_effects.ModulatedDelay(
            name='one', base_delay_seconds=0.02, maximum_delay_seconds=0.05, rate_hz=0.5
        )
    )
    for taps in [[], [voice, voice]]:
        with pytest.raises(ValueError, match='at least one|duplicate tap name'):
            audio_effects.modulated_multitap_graph(
                'ensemble', audio_effects.AttachmentScope.master, source, taps, 256
            )


@pytest.mark.parametrize(
    'matrix',
    [
        [],
        [[1, 0]],
        [[1.1]],
        [[0.6, -0.5], [0, 0]],
        [[float('nan')]],
        [[1e308, 1e308], [0, 0]],
    ],
)
def test_matrix_delay_rejects_unbounded_or_malformed_feedback(
    matrix: list[list[float]],
) -> None:
    with pytest.raises(ValueError):
        audio_effects.MatrixDelay(
            name='echo',
            delay_seconds=0.01,
            maximum_delay_seconds=0.1,
            feedback_matrix=matrix,
        )


def test_matrix_delay_accepts_signed_contractive_rows_without_normalization() -> None:
    matrix = [[0.25, -0.75], [-1, 0]]
    delay = audio_effects.MatrixDelay(
        name='echo',
        delay_seconds=0.01,
        maximum_delay_seconds=0.1,
        feedback_matrix=matrix,
    )
    assert delay.feedback_matrix == matrix
    with pytest.raises(ValueError, match='feedback'):
        audio_effects.validate_parameter(delay, 'feedback', 1)
    with pytest.raises(ValueError, match='not prepared'):
        audio_effects.validate_parameter(delay, 'damping_hz', 1000)


def test_tap_delay_damping_is_prepared_explicitly_and_accepts_frequency_controls() -> (
    None
):
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/feedback-damping.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data)
    processor = graph.processors[0]
    assert isinstance(processor, audio_effects.TapDelay)
    assert processor.damping_hz == 1000
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    action = audio_effects.ParameterAction(
        tick=0,
        ordinal=0,
        processor='echo',
        parameter='damping_hz',
        value='2 kHz',
        duration_frames=64,
    )
    assert action.value == 2000
    audio_effects.validate_action(graph, action)
    with pytest.raises(ValueError, match='must be positive'):
        audio_effects.validate_parameter(processor, 'damping_hz', 0)
    disabled = processor.model_copy(update={'damping_hz': None})
    with pytest.raises(ValueError, match='not prepared'):
        audio_effects.validate_parameter(disabled, 'damping_hz', 2000)


@pytest.mark.parametrize('channels', [['centre'], ['left', 'right']])
def test_multitap_expands_named_taps_into_portable_stereo_routing(
    channels: list[str],
) -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/multitap.json').read_text()
    )
    graph = audio_effects.multitap_graph(
        data['name'],
        audio_effects.AttachmentScope.master,
        audio_effects.GraphInput(
            name='main', channels=channels, source=audio_effects.MainStream()
        ),
        [audio_effects.DelayTap.model_validate(t) for t in data['taps']],
        256,
    )
    assert graph.output_channels() == data['channels']
    assert graph.latencies(48000) == data['latencies']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    processors = {p.name: p for p in graph.processors}
    first = processors['echo-tap-first']
    assert isinstance(first, audio_effects.TapDelay)
    assert (first.delay_seconds, first.maximum_delay_seconds, first.feedback) == (
        0.01,
        0.05,
        0,
    )
    placement = processors['echo-pan-first']
    assert isinstance(placement, audio_effects.ChannelMatrix)
    assert placement.input_channels == channels
    assert placement.coefficients == (
        [[1], [0]] if len(channels) == 1 else [[1, 0], [0, 0]]
    )
    mixer = processors['echo']
    assert isinstance(mixer, audio_effects.Mixer)
    assert [(i.name, i.gain_db) for i in mixer.inputs] == [
        ('dry', 0),
        ('tap-first', -3),
        ('tap-last', -9),
    ]
    for processor, parameter, value in [
        ('echo-tap-first', 'delay_seconds', '30 ms'),
        ('echo', 'tap-first-gain_db', '-6 dB'),
    ]:
        audio_effects.validate_action(
            graph,
            audio_effects.ParameterAction(
                tick=0, ordinal=0, processor=processor, parameter=parameter, value=value
            ),
        )


def test_multitap_requires_unique_bounded_taps_and_a_supported_layout() -> None:
    source = audio_effects.GraphInput(
        name='main', channels=['mono'], source=audio_effects.MainStream()
    )
    tap = audio_effects.DelayTap(
        name='one', delay_seconds=0.01, maximum_delay_seconds=0.02
    )
    with pytest.raises(ValueError, match='at least one tap'):
        audio_effects.multitap_graph(
            'echo', audio_effects.AttachmentScope.master, source, [], 256
        )
    with pytest.raises(ValueError, match='duplicate tap name'):
        audio_effects.multitap_graph(
            'echo', audio_effects.AttachmentScope.master, source, [tap, tap], 256
        )
    with pytest.raises(ValueError, match='mono or named'):
        audio_effects.multitap_graph(
            'echo',
            audio_effects.AttachmentScope.master,
            source.model_copy(update={'channels': ['a', 'b', 'c']}),
            [tap],
            256,
        )
    with pytest.raises(ValidationError, match='prepared maximum'):
        audio_effects.DelayTap(
            name='one', delay_seconds=0.03, maximum_delay_seconds=0.02
        )


@pytest.mark.parametrize('kind', ['gate', 'expander'])
def test_gate_and_expander_have_explicit_detectors_and_no_latency(kind: str) -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/gate-expander.json').read_text()
    )
    raw = data['graph']
    if kind == 'expander':
        raw['processors'] = [data['expander']]
    graph = audio_effects.EffectGraph.model_validate(raw)
    processor = graph.processors[0]
    assert audio_effects.processor_ports(processor) == {'input', 'detector'}
    assert graph.output_channels() == data['channels']
    assert graph.latencies(48000) == {'dynamics': data['latency_frames']}
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    action = audio_effects.ParameterAction(
        tick=0,
        ordinal=0,
        processor='dynamics',
        parameter='attack_seconds',
        value='2 ms',
        duration_frames=64,
    )
    assert action.value == 0.002
    audio_effects.validate_action(graph, action)
    with pytest.raises(ValueError, match='nonnegative'):
        audio_effects.validate_parameter(processor, 'release_seconds', -0.1)
    if kind == 'gate':
        action = audio_effects.ParameterAction(
            tick=0,
            ordinal=0,
            processor='dynamics',
            parameter='hysteresis_db',
            value='3 dB',
        )
        audio_effects.validate_action(graph, action)
        action = audio_effects.ParameterAction(
            tick=0,
            ordinal=0,
            processor='dynamics',
            parameter='hold_seconds',
            value='0.5 ms',
        )
        assert action.value == 0.0005
        audio_effects.validate_action(graph, action)
    else:
        audio_effects.validate_parameter(processor, 'ratio', 1)
        with pytest.raises(ValueError, match='at least one'):
            audio_effects.validate_parameter(processor, 'ratio', 0.99)


def test_follower_control_dependencies_order_and_align_audio() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/follower.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.order() == data['order']
    assert graph.latencies(48000) == data['latencies']
    assert graph.output_channels() == data['channels']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    audio_effects.validate_action(
        graph,
        audio_effects.ParameterAction(
            tick=0,
            ordinal=0,
            processor='level',
            parameter='attack_seconds',
            value='0 ms',
        ),
    )
    with pytest.raises(ValueError, match='no bypass'):
        audio_effects.validate_action(
            graph,
            audio_effects.BypassAction(
                tick=0, ordinal=0, processor='level', bypassed=True
            ),
        )
    raw = graph.model_dump()
    raw['connections'][1]['source'] = {'kind': 'processor', 'processor': 'output'}
    with pytest.raises(ValidationError, match='cycle'):
        audio_effects.EffectGraph.model_validate(raw)


def test_follower_analysis_is_effect_only_and_cannot_feed_audio() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/follower.json').read_text()
    )
    raw = data['graph']
    with pytest.raises(ValidationError, match='require an effect graph'):
        ModulationSettings.model_validate(
            {n: raw[n] for n in ['bindings', 'modulation']}
        )
    raw['output'] = {'kind': 'processor', 'processor': 'level'}
    with pytest.raises(ValidationError, match='audio output'):
        audio_effects.EffectGraph.model_validate(raw)
    raw['output'] = {'kind': 'processor', 'processor': 'output'}
    raw['connections'][0]['source'] = {'kind': 'processor', 'processor': 'level'}
    with pytest.raises(ValidationError, match='audio port'):
        audio_effects.EffectGraph.model_validate(raw)


def test_follower_binding_requires_a_valid_analysis_source() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/follower.json').read_text()
    )
    raw = data['graph']
    raw['bindings'][0]['processor'] = 'missing'
    with pytest.raises(ValidationError, match='requires a follower processor'):
        audio_effects.EffectGraph.model_validate(raw)
    raw['bindings'][0]['processor'] = 'level'
    raw['modulation']['sources'][0]['minimum'] = -1
    with pytest.raises(ValidationError, match='minimum zero'):
        audio_effects.EffectGraph.model_validate(raw)


def test_mixer_named_ports_selectors_and_gain_units() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/mixer.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    processor = graph.processors[0]
    assert isinstance(processor, audio_effects.Mixer)
    assert processor.switch_fade_frames == data['switch_fade_frames']
    assert audio_effects.processor_ports(processor) == {'a', 'b', 'c'}
    assert graph.output_channels() == ['left', 'right']
    action = audio_effects.ParameterAction(
        tick=0,
        ordinal=0,
        processor='sum',
        parameter='b-gain_db',
        value='-3 dB',
        duration_frames=128,
    )
    assert action.value == -3
    audio_effects.validate_action(graph, action)
    selector = audio_effects.ParameterAction(
        tick=0, ordinal=0, processor='sum', parameter='b-solo', value=1
    )
    audio_effects.validate_action(graph, selector)
    with pytest.raises(ValueError, match='immediate requests'):
        audio_effects.validate_action(
            graph, selector.model_copy(update={'duration_frames': 64})
        )
    with pytest.raises(ValueError, match='zero or one'):
        audio_effects.validate_action(graph, selector.model_copy(update={'value': 0.5}))
    with pytest.raises(ValueError, match='no bypass'):
        audio_effects.validate_action(
            graph,
            audio_effects.BypassAction(
                tick=0, ordinal=0, processor='sum', bypassed=True
            ),
        )
    raw = graph.model_dump()
    raw['inputs'][1]['channels'].reverse()
    with pytest.raises(ValidationError, match='matching named layouts'):
        audio_effects.EffectGraph.model_validate(raw)


def test_crossfader_laws_require_an_explicit_choice() -> None:
    for law in ('linear', 'equal_power'):
        processor = audio_effects.Crossfader(name='fade', law=law)
        assert audio_effects.processor_ports(processor) == {'first', 'second'}
        audio_effects.validate_parameter(processor, 'position', 1)
        with pytest.raises(ValueError, match='position'):
            audio_effects.validate_parameter(processor, 'position', 1.1)
    with pytest.raises(ValidationError, match='Field required'):
        audio_effects.Crossfader(name='fade')


def test_channel_matrix_layout_and_always_applied_routing() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/channel-matrix.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right', 'mono']
    assert graph.latencies(48000) == {'route': 0}
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    for action in [
        audio_effects.BypassAction(tick=0, ordinal=0, processor='route', bypassed=True),
        audio_effects.ParameterAction(
            tick=0, ordinal=0, processor='route', parameter='mix', value=0
        ),
    ]:
        with pytest.raises(ValueError, match='routing matrices'):
            audio_effects.validate_action(graph, action)
    for vector in data['vectors']:
        result = [
            fsum(a * b for a, b in zip(r, vector['input'], strict=True))
            for r in vector['coefficients']
        ]
        assert result == vector['output']
    with pytest.raises(ValidationError, match='rows/columns'):
        audio_effects.ChannelMatrix(
            name='bad',
            input_channels=['mono'],
            output_channels=['left', 'right'],
            coefficients=[[1]],
        )
    raw = graph.model_dump()
    raw['inputs'][0]['channels'].reverse()
    with pytest.raises(ValidationError, match='layout must match'):
        audio_effects.EffectGraph.model_validate(raw)


def test_static_routing_presets_have_explicit_gain_laws() -> None:
    assert audio_effects.polarity_matrix('flip', ['mono']).coefficients == [[-1]]
    assert audio_effects.pan_matrix('pan', -1).coefficients == [[1], [0]]
    assert audio_effects.pan_matrix('pan', 1).coefficients == [[0], [1]]
    assert [
        r[0] for r in audio_effects.pan_matrix('pan', 0).coefficients
    ] == pytest.approx([1 / sqrt(2), 1 / sqrt(2)])
    assert audio_effects.balance_matrix('balance', 0).coefficients == [[1, 0], [0, 1]]
    assert audio_effects.balance_matrix('balance', 1).coefficients == [[0, 0], [0, 1]]
    assert audio_effects.width_matrix('width', 0).coefficients == [
        [0.5, 0.5],
        [0.5, 0.5],
    ]
    assert audio_effects.width_matrix('width', 2).coefficients == [
        [1.5, -0.5],
        [-0.5, 1.5],
    ]
    encode = audio_effects.mid_side_matrix('encode')
    decode = audio_effects.mid_side_matrix('decode', decode=True)
    assert encode.output_channels == decode.input_channels == ['mid', 'side']
    for i in range(2):
        for j in range(2):
            assert fsum(
                decode.coefficients[i][k] * encode.coefficients[k][j] for k in range(2)
            ) == pytest.approx(float(i == j))
    with pytest.raises(ValueError, match='width'):
        audio_effects.width_matrix('width', 2.1)


def test_phaser_sweep_uses_cents_and_bounded_feedback() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/phaser.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    processor = graph.processors[0]
    assert isinstance(processor, audio_effects.Phaser)
    assert processor.depth_cents == 2400
    assert graph.latencies(48000)['motion'] == data['latency_frames']
    assert graph.parameter_definition(
        modulation.Target(name='motion', parameter='depth_cents')
    ) == (modulation.Unit.cents, 2400)
    for name, sweep in [('negative', -1), ('zero', 0), ('positive', 1)]:
        assert (
            processor.center_hz * 2 ** (processor.depth_cents * sweep / 1200)
            == data['swept_frequency_hz'][name]
        )
    for parameter, value in [('center_hz', '1 kHz'), ('depth_cents', '1 octave')]:
        action = audio_effects.ParameterAction(
            tick=0, ordinal=0, processor='motion', parameter=parameter, value=value
        )
        audio_effects.validate_action(graph, action)
    for parameter, value in [
        ('center_hz', 0),
        ('depth_cents', -1),
        ('sweep', 1.01),
        ('feedback', 0.951),
        ('feedback', -0.951),
    ]:
        with pytest.raises(ValueError):
            audio_effects.validate_parameter(processor, parameter, value)
    with pytest.raises(ValidationError, match='state_floor'):
        audio_effects.Phaser(name='motion', state_floor=1e-6)
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )


def test_compressor_accepts_independent_detector_layout_and_parameter_units() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/compressor.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    compressor = audio_effects.Compressor.model_validate(
        {'name': 'duck', 'threshold_db': '-12 dB', 'attack_seconds': '10 ms'}
    )
    assert compressor.threshold_db == -12
    assert compressor.attack_seconds == 0.01
    action = audio_effects.ParameterAction.model_validate(
        {
            'tick': 0,
            'ordinal': 0,
            'processor': 'duck',
            'parameter': 'release_seconds',
            'value': '200 ms',
        }
    )
    assert action.value == 0.2
    audio_effects.validate_action(graph, action)
    for parameter, value in (
        ('ratio', 0.5),
        ('knee_db', -1),
        ('attack_seconds', -0.1),
        ('release_seconds', -0.1),
    ):
        with pytest.raises(ValueError):
            audio_effects.validate_action(
                graph,
                action.model_copy(update={'parameter': parameter, 'value': value}),
            )


def test_effect_graph_conformance() -> None:
    graph = audio_effects.EffectGraph.model_validate(DATA['graph'])

    assert graph.order() == DATA['order']
    assert graph.output_channels() == DATA['output_channels']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )


def test_effect_target_facts_match_the_shared_rust_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/effect-targets.json').read_text()
    )
    adapter = TypeAdapter(audio_effects.Processor)
    processors = [adapter.validate_python(p) for p in data['processors']]
    by_name = {p.name: p for p in processors}
    # Check target lookup independently of the audio connections.
    graph = audio_effects.EffectGraph.model_validate(DATA['graph']).model_copy(
        update={'processors': processors}
    )
    for group in ('accepted', 'rejected'):
        for name, field, unit, default, minimum, maximum in data[group]:
            target = modulation.Target(name=name, parameter=field)
            if group == 'accepted':
                assert graph.parameter_definition(target) == (unit, default)
                for value in (minimum, maximum):
                    audio_effects.validate_parameter(by_name[name], field, value)
                continue
            with pytest.raises(ValueError):
                if graph.parameter_definition(target) != (unit, default):
                    raise ValueError('parameter unit or default mismatch')
                for value in (minimum, maximum):
                    audio_effects.validate_parameter(by_name[name], field, value)
    for raw in data['invalid_processors']:
        with pytest.raises(ValueError):
            adapter.validate_python(raw)


def test_reverb_declares_stereo_output_and_a_bounded_predelay() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/reverb.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == data['output_channels']
    assert (
        audio_effects.reverb_delay_frames(data['sample_rate']) == data['delay_frames']
    )
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    room = graph.processors[0]
    for parameter, value in (
        ('predelay_seconds', 0.3),
        ('decay_seconds', 0),
        ('damping_hz', 0),
    ):
        with pytest.raises(ValueError):
            audio_effects.validate_parameter(room, parameter, value)
    for channels in (['left', 'right'], ['mono']):
        raw = graph.model_dump()
        raw['inputs'][0]['channels'] = channels
        assert audio_effects.EffectGraph.model_validate(raw).output_channels() == [
            'left',
            'right',
        ]
    raw['inputs'][0]['channels'] = ['a', 'b']
    with pytest.raises(ValidationError, match='mono or named'):
        audio_effects.EffectGraph.model_validate(raw)
    with pytest.raises(ValidationError, match='prepared maximum'):
        audio_effects.Reverb(
            name='room', predelay_seconds=0.5, maximum_predelay_seconds=0.25
        )
    assert (
        audio_effects.ParameterAction.model_validate(
            {
                'tick': 0,
                'ordinal': 0,
                'processor': 'room',
                'parameter': 'predelay_seconds',
                'value': '20 ms',
            }
        ).value
        == 0.02
    )


@pytest.mark.parametrize('kind', ['oversampled_gate', 'oversampled_compressor'])
def test_callback_held_dynamics_require_named_stereo(kind: str) -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/reverb.json').read_text()
    )
    raw = data['graph']
    raw['processors'] = [{'kind': kind, 'name': 'room'}]
    assert audio_effects.EffectGraph.model_validate(raw).output_channels() == ['mono']
    raw['processors'][0]['detector_link'] = 'callback_held_right'
    with pytest.raises(ValidationError, match='named left/right'):
        audio_effects.EffectGraph.model_validate(raw)
    raw['inputs'][0]['channels'] = ['left', 'right']
    graph = audio_effects.EffectGraph.model_validate(raw)
    assert graph.output_channels() == ['left', 'right']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )


def test_plate_reverb_keeps_named_stereo_and_validates_tank_settings() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/reverb.json').read_text()
    )
    raw = data['graph']
    raw['inputs'][0]['channels'] = ['left', 'right']
    raw['processors'] = [
        {
            'kind': 'plate_reverb',
            'name': 'room',
            'predelay_seconds': '100 ms',
            'modulation_seconds': '1.5 ms',
        }
    ]
    graph = audio_effects.EffectGraph.model_validate(raw)
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000) == {'room': 0}
    assert graph.processors == [
        audio_effects.PlateReverb(name='room', predelay_seconds=0.1)
    ]
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    for field in ('decay', 'tail_density'):
        invalid = dict(raw['processors'][0], **{field: 1})
        with pytest.raises(ValidationError):
            audio_effects.PlateReverb.model_validate(invalid)
    raw['inputs'][0]['channels'] = ['mono']
    with pytest.raises(ValidationError, match='named left/right'):
        audio_effects.EffectGraph.model_validate(raw)


def test_tap_retiming_prepares_an_explicit_positive_frame_duration() -> None:
    definition = audio_effects.TapDelay.model_validate(
        {
            'name': 'echo',
            'delay_seconds': '10 ms',
            'maximum_delay_seconds': '1 s',
            'retime_fade_frames': '128 frames',
        }
    )
    assert definition.retime_fade_frames == 128
    with pytest.raises(ValidationError):
        audio_effects.TapDelay(
            name='echo',
            delay_seconds=0.01,
            maximum_delay_seconds=1,
            retime_fade_frames=0,
        )


def test_effect_generators_share_voice_binding_and_route_contracts() -> None:
    value = DATA['graph'] | {
        'envelfos': {'motion': {'kind': 'lfo', 'rate': 1, 'scope': 'voice'}},
        'bindings': [{'name': 'motion', 'kind': 'envelfo', 'reference': 'motion'}],
        'modulation': {
            'sources': [
                {'name': 'motion', 'scope': 'voice', 'minimum': -1, 'maximum': 1}
            ],
            'parameters': [
                {
                    'target': {'name': 'trim', 'parameter': 'gain_db'},
                    'scope': 'voice',
                    'unit': 'db',
                    'default': DATA['graph']['processors'][0]['gain_db'],
                    'minimum': -12,
                    'maximum': 12,
                }
            ],
            'routes': [
                {
                    'name': 'motion',
                    'source': 'motion',
                    'target': {'name': 'trim', 'parameter': 'gain_db'},
                    'unit': 'db',
                    'operation': 'add',
                    'points': [{'input': -1, 'amount': -3}, {'input': 1, 'amount': 3}],
                }
            ],
        },
    }
    graph = audio_effects.EffectGraph.model_validate(value)
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    value['bindings'] = [{'name': 'motion', 'kind': 'envelfo', 'reference': 'missing'}]
    with pytest.raises(ValidationError, match='Unknown local envelfo'):
        audio_effects.EffectGraph.model_validate(value)


def test_effect_action_batch_conformance() -> None:
    graph = audio_effects.EffectGraph.model_validate(DATA['graph'])
    batch = audio_effects.ActionBatch.model_validate(DATA['batch'])

    audio_effects.validate_batch(graph, batch)
    assert not batch.lifecycle
    assert (
        audio_effects.ActionBatch.model_validate_json(batch.model_dump_json()) == batch
    )


def test_graph_rejects_cycle() -> None:
    value = DATA['graph'] | {
        'connections': [
            {
                'processor': 'trim',
                'port': 'input',
                'source': {'kind': 'processor', 'processor': 'ring'},
            },
            *DATA['graph']['connections'][1:],
        ]
    }

    with pytest.raises(ValidationError, match='cycle'):
        audio_effects.EffectGraph.model_validate(value)


def test_graph_rejects_missing_port() -> None:
    value = DATA['graph'] | {'connections': DATA['graph']['connections'][:-1]}

    with pytest.raises(ValidationError, match='unconnected ports'):
        audio_effects.EffectGraph.model_validate(value)


def test_graph_rejects_mismatched_multiply_channels() -> None:
    value = json.loads(json.dumps(DATA['graph']))
    value['inputs'][1]['channels'] = ['mono']

    with pytest.raises(ValidationError, match='matching channel layouts'):
        audio_effects.EffectGraph.model_validate(value)


@pytest.mark.parametrize('case', DATA['grain_windows'])
def test_grain_window_conformance(case: dict[str, object]) -> None:
    assert audio_effects.grain_window(case['index'], case['frames']) == pytest.approx(
        case['value'], abs=1e-15
    )


def test_grain_scheduler_conformance() -> None:
    case = DATA['grain_scheduler']
    phase = 0.0
    launches: list[bool] = []
    for _ in case['launches']:
        launch, phase = audio_effects.grain_launches(
            phase, case['density_hz'], case['sample_rate']
        )
        launches.append(launch)

    assert launches == case['launches']
    assert phase == 0


@pytest.mark.parametrize('case', DATA['grain_jitter'])
def test_grain_jitter_conformance(case: dict[str, object]) -> None:
    assert audio_effects.grain_jitter(case['counter']) == case['value']


def test_parameter_validation() -> None:
    graph = audio_effects.EffectGraph.model_validate(DATA['graph'])
    invalid = audio_effects.ParameterAction(
        tick=0,
        ordinal=0,
        processor='ring',
        parameter='gain_db',
        value=1.0,
    )

    with pytest.raises(ValueError, match='unsupported parameter'):
        audio_effects.validate_action(graph, invalid)


def test_granulator_requires_its_read_history() -> None:
    with pytest.raises(ValidationError, match='history is too short'):
        audio_effects.Granulator(
            name='cloud',
            duration_seconds=0.1,
            density_hz=20.0,
            lookback_seconds=0.2,
            playback_ratio=2.0,
            position_jitter_seconds=0.05,
            history_seconds=0.44,
            maximum_grains=8,
        )


def test_grain_duration_cap_is_explicit_and_bounds_actions_and_routes() -> None:
    example = audio_effects.Granulator.model_validate_json(
        (Path(__file__).parents[1] / 'conformance/grain-cap.json').read_text()
    )
    assert example.maximum_duration_seconds == 0.08
    grain = audio_effects.Granulator(
        name='cloud',
        duration_seconds=0.04,
        density_hz=50,
        playback_ratio=0.25,
        history_seconds=0.02,
        maximum_grains=4,
    )
    assert grain.maximum_duration_seconds == 0.04
    assert grain.model_dump()['maximum_duration_seconds'] == 0.04
    with pytest.raises(ValidationError, match='prepared maximum'):
        audio_effects.Granulator.model_validate(
            grain.model_dump() | {'maximum_duration_seconds': 0.03}
        )
    with pytest.raises(ValueError, match='prepared maximum'):
        audio_effects.validate_parameter(grain, 'duration_seconds', 0.06)
    larger = audio_effects.Granulator.model_validate(
        grain.model_dump() | {'maximum_duration_seconds': '80 ms'}
    )
    audio_effects.validate_parameter(larger, 'duration_seconds', 0.06)
    raw = DATA['graph'] | {
        'processors': [grain.model_dump()],
        'connections': [
            {
                'processor': 'cloud',
                'port': 'input',
                'source': {'kind': 'input', 'input': 'main'},
            }
        ],
        'output': {'kind': 'processor', 'processor': 'cloud'},
        'modulation': {
            'parameters': [
                {
                    'target': {'name': 'cloud', 'parameter': 'duration_seconds'},
                    'scope': 'voice',
                    'unit': 'seconds',
                    'minimum': 0.01,
                    'maximum': 0.06,
                    'default': 0.04,
                }
            ],
        },
    }
    with pytest.raises(ValidationError, match='prepared maximum'):
        audio_effects.EffectGraph.model_validate(raw)
    raw['processors'] = [larger.model_dump()]
    audio_effects.EffectGraph.model_validate(raw)


def test_waveshaper_requires_positive_drive() -> None:
    with pytest.raises(ValidationError, match='greater than 0'):
        audio_effects.Waveshaper(name='clip', drive=0)


def test_waveshaper_profiles_report_aligned_graph_latency() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/waveshaper.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.latencies(48000) == data['latencies']
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    for parameter, value in [
        ('bias', -0.5),
        ('output_gain_db', '6 dB'),
        ('drive', 4.0),
    ]:
        audio_effects.validate_action(
            graph,
            audio_effects.ParameterAction(
                tick=0,
                ordinal=0,
                processor='clip',
                parameter=parameter,
                value=value,
            ),
        )
    with pytest.raises(ValidationError, match='Input should be'):
        audio_effects.Waveshaper(name='clip', curve='unknown')


def test_tap_delay_has_bounded_feedback_and_automation() -> None:
    delay = audio_effects.TapDelay(
        name='echo', delay_seconds=0.125, maximum_delay_seconds=0.5, feedback=0.75
    )

    audio_effects.validate_parameter(delay, 'delay_seconds', 0.5)
    audio_effects.validate_parameter(delay, 'feedback', 0.0)
    with pytest.raises(ValueError, match='prepared maximum'):
        audio_effects.validate_parameter(delay, 'delay_seconds', 0.6)
    with pytest.raises(ValueError, match='feedback'):
        audio_effects.validate_parameter(delay, 'feedback', 1.0)
    with pytest.raises(ValidationError, match='prepared maximum'):
        audio_effects.TapDelay(
            name='echo', delay_seconds=0.6, maximum_delay_seconds=0.5
        )


def test_highpass_units_layout_and_parameter_contract() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/highpass.json').read_text()
    )
    graph = audio_effects.EffectGraph.model_validate(data['graph'])
    assert graph.output_channels() == ['left', 'right']
    assert graph.latencies(48000) == {'dc': data['latency_frames']}
    assert (
        audio_effects.EffectGraph.model_validate_json(graph.model_dump_json()) == graph
    )
    action = audio_effects.ParameterAction(
        tick=0, ordinal=0, processor='dc', parameter='cutoff_hz', value='5 Hz'
    )
    audio_effects.validate_action(graph, action)
    assert action.value == 5
    assert audio_effects.Highpass(name='dc').cutoff_hz == 20
    with pytest.raises(ValueError, match='positive'):
        audio_effects.validate_parameter(graph.processors[0], 'cutoff_hz', 0)
    with pytest.raises(ValidationError, match='state_floor'):
        audio_effects.Highpass(name='dc', state_floor=1e-6)


def test_modulated_delay_bounds_chorus_and_flanger_reads() -> None:
    delay = audio_effects.ModulatedDelay(
        name='movement',
        base_delay_seconds=0.02,
        depth_seconds=0.01,
        maximum_delay_seconds=0.04,
        rate_hz=0.8,
        channel_phase_offsets=[0, 0.5],
    )

    audio_effects.validate_parameter(delay, 'base_delay_seconds', 0.025)
    audio_effects.validate_parameter(delay, 'depth_seconds', 0.015)
    audio_effects.validate_parameter(delay, 'rate_hz', 0)
    with pytest.raises(ValueError, match='positive minimum'):
        audio_effects.ModulatedDelay(
            name='movement',
            base_delay_seconds=0.01,
            depth_seconds=0.01,
            maximum_delay_seconds=0.04,
            rate_hz=0.8,
        )
    with pytest.raises(ValueError, match='prepared maximum'):
        audio_effects.ModulatedDelay(
            name='movement',
            base_delay_seconds=0.03,
            depth_seconds=0.02,
            maximum_delay_seconds=0.04,
            rate_hz=0.8,
        )
