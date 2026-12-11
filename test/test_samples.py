import json
from copy import deepcopy
from fractions import Fraction
from math import ceil
from pathlib import Path

import pytest
from pydantic import TypeAdapter, ValidationError

from ufor import instrument_trace, modulation
from ufor.events import ControlChange, PerformanceEvent, Release, Trigger
from ufor.samples import crossfade, playback, processing, selection, trace
from ufor.samples.instrument import (
    SampleInstrument,
    SampleSettings,
    SampleSlot,
    SlotGroup,
    effective_selection,
    effective_settings,
)
from ufor.synth import SynthVoice


def test_slot_eligibility_matches_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-eligibility.json').read_text()
    )
    slots = [
        SampleSlot.model_validate(
            s
            | {
                'slice': 'clip',
                'channels': [{'input': 'left', 'output': 'left', 'gain': 1}],
            }
        )
        for s in data['slots']
    ]
    for case in data['cases']:
        context = data['context'] | case['changes']
        assert [s.name for s in trace.matching_slots(slots, context)] == case['matches']


def test_mirror_loop_rejects_crossfade() -> None:
    with pytest.raises(ValidationError, match='Mirror loops cannot crossfade'):
        playback.Loop(
            start_frame=10,
            end_frame=100,
            direction='mirror',
            crossfade_frames=4,
        )


def test_sample_traversal_matches_the_shared_slice_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-playback.json').read_text()
    )
    selection = playback.Slice.model_validate(data['slice'])
    traversal = playback.Playback.model_validate(data['playback'])
    assert selection.model_dump(mode='json') == data['slice']
    assert traversal.model_dump(mode='json') == data['playback']
    pre_entry = playback.Slice.model_validate(data['pre_entry_crossfade']['slice'])
    assert pre_entry.model_dump(mode='json') == data['pre_entry_crossfade']['slice']
    for loop in data['rejected_loops']:
        with pytest.raises(ValidationError):
            playback.Slice.model_validate(data['slice'] | {'loop': loop})
    loop = playback.Loop.model_validate(
        data['slice']['loop'] | {'repeat_count': data['largest_repeat_count']}
    )
    assert loop.repeat_count == data['largest_repeat_count']
    with pytest.raises(ValidationError, match='repeat_count'):
        playback.Loop.model_validate(
            data['slice']['loop'] | {'repeat_count': int(data['rejected_repeat_count'])}
        )
    mappings = {
        n: playback.Mapping.model_validate(m) for n, m in data['mappings'].items()
    }
    for name, pitch, tuning, variation, expected in data['pitch_ratios']:
        assert (
            playback.pitch_ratio(mappings[name], pitch, tuning, variation) == expected
        )
    for base, tuning, layer, rate, expected in data['rendered_steps']:
        ratio = playback.tuned_pitch_ratio(base, tuning, layer)
        assert playback.sample_step(ratio, rate) == expected
    for base, tuning, layer, rate in data['invalid_rendered_steps']:
        with pytest.raises(ValueError):
            playback.sample_step(playback.tuned_pitch_ratio(base, tuning, layer), rate)
    for step, numerator, denominator, before, after in data['release_splits']:
        exact = Fraction(step)
        first = exact * Fraction(numerator, denominator)
        assert (float(first), float(exact - first)) == (before, after)


def test_sample_crossfade_declarations_match_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-crossfade.json').read_text()
    )
    adapter = TypeAdapter(crossfade.LayerCrossfade)
    for name in ('key', 'velocity', 'control'):
        assert adapter.validate_python(data[name]).input == name
    assert adapter.validate_python(data['square_root']).curve == 'square_root'
    assert adapter.validate_python(data['velocity_step']).start == 0.5
    for rejected in data['rejected']:
        with pytest.raises(ValidationError):
            adapter.validate_python(rejected)


def test_slot_playback_matches_shared_delay_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-playback.json').read_text()
    )
    slot = playback.SlotPlayback.model_validate(data['slot_playback'])
    assert slot.play_count == 2**64
    with pytest.raises(ValidationError, match='play_count'):
        playback.SlotPlayback.model_validate(
            data['slot_playback'] | {'play_count': int(data['rejected_play_count'])}
        )
    assert slot.end_fade_seconds == 0.125
    for variation, rate, frames in data['slot_delays']:
        delay = slot.start_delay_seconds + Fraction(variation)
        assert ceil(delay * rate) == frames


def test_exact_slot_start_delays_match_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-playback.json').read_text()
    )
    portable = {'portable': True}
    for authored, canonical, variation, rate, frames in data['exact_start_delays']:
        for context in (None, portable):
            slot = playback.SlotPlayback.model_validate(
                {'start_delay_seconds': authored}, context=context
            )
            assert slot.start_delay_seconds == Fraction(canonical.removesuffix(' s'))
            assert slot.model_dump(mode='json', exclude_unset=True) == {
                'start_delay_seconds': canonical
            }
            assert (
                ceil((slot.start_delay_seconds + Fraction(variation)) * rate) == frames
            )
    for invalid in data['invalid_start_delays']:
        with pytest.raises(ValidationError):
            playback.SlotPlayback.model_validate(
                {'start_delay_seconds': invalid}, context=portable
            )


def test_slot_playback_end_fade_round_trips() -> None:
    value = playback.SlotPlayback(end_fade_seconds=0.25)

    assert playback.SlotPlayback.model_validate_json(value.model_dump_json()) == value
    assert value.model_dump(mode='json', exclude_unset=True) == {
        'end_fade_seconds': 0.25
    }


def test_slot_playback_end_hold_matches_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-playback.json').read_text()
    )['end_hold']
    authored = data['slot_playback']
    slot = playback.SlotPlayback.model_validate(authored)
    assert slot.end_hold_release_time_constant_seconds == data['time_constant']
    assert playback.SlotPlayback.model_validate_json(slot.model_dump_json()) == slot
    assert 'end_hold_release_time_constant_seconds' not in (
        playback.SlotPlayback().model_dump()
    )
    for rejected in data['rejected_settings']:
        with pytest.raises(ValidationError):
            playback.SlotPlayback.model_validate(authored | rejected)


def test_sample_repeat_span_matches_shared_cases_and_rejects_onset_offsets() -> None:
    playback_data = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-playback.json').read_text()
    )['repeat_span']
    authored = playback_data['slot_playback']
    slot = playback.SlotPlayback.model_validate(authored)
    assert slot.repeat_span_frames == 3
    assert playback.SlotPlayback.model_validate_json(slot.model_dump_json()) == slot
    assert 'repeat_span_frames' not in playback.SlotPlayback().model_dump()
    for rejected in playback_data['rejected_settings']:
        with pytest.raises(ValidationError):
            playback.SlotPlayback.model_validate(authored | rejected)

    score = json.loads(
        (
            Path(__file__).parents[1] / 'conformance/sample-choke-release.json'
        ).read_text()
    )['instrument']
    score['slots'] = score['slots'][:1]
    score['slots'][0]['playback'] = authored | {
        'end_hold_release_time_constant_seconds': '4 ms'
    }
    result = SampleInstrument.model_validate(score, context={'portable': True})
    assert result.slots[0].playback.repeat_span_frames == 3
    score['slices'][0]['end_frame'] = 3
    with pytest.raises(ValueError, match='repeat span'):
        SampleInstrument.model_validate(score, context={'portable': True})
    score['slices'][0]['end_frame'] = 6
    score['slots'][0]['variation'] = {'offset_frames': 1}
    with pytest.raises(ValueError, match='onset offsets'):
        SampleInstrument.model_validate(score, context={'portable': True})
    with pytest.raises(ValidationError, match='finite'):
        playback.SlotPlayback.model_validate(
            authored | {'end_hold_release_time_constant_seconds': float('inf')}
        )


def test_sample_slot_end_hold_requires_a_valid_slice_and_release() -> None:
    raw = json.loads(
        (
            Path(__file__).parents[1] / 'conformance/sample-choke-release.json'
        ).read_text()
    )['instrument']
    raw['slots'] = raw['slots'][:1]
    raw['slots'][0]['playback'] = {
        'mode': 'one_shot',
        'end_hold_release_time_constant_seconds': '4 ms',
    }
    instrument = SampleInstrument.model_validate(raw, context={'portable': True})
    assert instrument.slots[0].playback.end_hold_release_time_constant_seconds == 0.004

    raw['slices'][0]['end_frame'] = 1
    with pytest.raises(ValueError, match='at least two frames'):
        SampleInstrument.model_validate(raw, context={'portable': True})

    raw['slices'][0]['end_frame'] = 2
    raw['groups'][0]['envelope']['release'] = [{'duration': '1 s', 'to': 0}]
    with pytest.raises(ValueError, match='Held sample end.*captured exponential'):
        SampleInstrument.model_validate(raw, context={'portable': True})


@pytest.mark.parametrize('value', [-1, float('inf')])
def test_slot_playback_end_fade_requires_finite_nonnegative_time(value: float) -> None:
    with pytest.raises(ValidationError):
        playback.SlotPlayback(end_fade_seconds=value)


@pytest.mark.parametrize(
    'input_settings',
    [
        {'input': 'key'},
        {'input': 'velocity'},
        {'input': 'control', 'control': 'expression'},
        {'input': 'control', 'control': 'pressure', 'scope': 'instrument'},
        {'input': 'control', 'control': 'pressure', 'scope': 'trigger'},
    ],
)
def test_each_crossfade_input_roundtrips(input_settings: dict[str, object]) -> None:
    raw = {'start': 0, 'end': 1, 'direction': 'in', **input_settings}
    adapter = TypeAdapter(crossfade.LayerCrossfade)
    fade = adapter.validate_python(raw)
    assert adapter.validate_json(fade.model_dump_json()) == fade
    assert fade.model_dump(mode='json', exclude_unset=True) == raw


@pytest.mark.parametrize(
    'changes',
    [
        {'input': 'lfo', 'source': 'vibrato'},
        {'input': 'velocity', 'start': -0.1, 'end': 1},
        {'input': 'key', 'start': 0.5},
        {'input': 'key', 'start': 100, 'end': 10},
        {'input': 'key', 'scope': 'part'},
        {'input': 'control'},
        {'input': 'control', 'control': 'pressure', 'scope': 'voice'},
    ],
)
def test_invalid_crossfades_are_rejected(changes: dict[str, object]) -> None:
    raw = {'input': 'key', 'start': 0, 'end': 127, 'direction': 'out', **changes}
    with pytest.raises(ValidationError):
        TypeAdapter(crossfade.LayerCrossfade).validate_python(raw)


def test_shared_articulations_validate_and_round_trip() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/articulations.json').read_text()
    )
    for kind in ['latched', 'controlled', 'momentary']:
        body = selection.Articulations.model_validate(vectors[kind])
        assert (
            selection.Articulations.model_validate_json(body.model_dump_json()) == body
        )
    for case in vectors['invalid']:
        with pytest.raises(ValidationError):
            selection.Articulations.model_validate(case)


def test_articulation_bindings_have_unique_keys_and_disjoint_ranges() -> None:
    key = {'key': 24, 'articulation': 'a'}
    control = {
        'control': 'style',
        'minimum_value': 0,
        'maximum_value': 0.5,
        'articulation': 'a',
    }
    raw = {'ids': ['a'], 'default': 'a', 'keys': [key], 'controls': [control]}
    selection.Articulations.model_validate(raw)
    with pytest.raises(ValidationError, match='keyswitch'):
        selection.Articulations.model_validate({**raw, 'keys': [key, key]})
    with pytest.raises(ValidationError, match='Overlapping'):
        selection.Articulations.model_validate(
            {
                **raw,
                'controls': [
                    control,
                    {**control, 'minimum_value': 0.5, 'maximum_value': 1},
                ],
            }
        )
    selection.Articulations.model_validate(
        {
            **raw,
            'controls': [
                control,
                {**control, 'minimum_value': 0.6, 'maximum_value': 1},
            ],
        }
    )


def test_articulation_ranges_use_declared_control_domains() -> None:
    raw = {
        'controls': {'style': {}},
        'articulations': {
            'ids': ['soft'],
            'default': 'soft',
            'controls': [
                {
                    'control': 'style',
                    'minimum_value': -1.0,
                    'maximum_value': 0.0,
                    'articulation': 'soft',
                }
            ],
        },
    }
    with pytest.raises(ValidationError, match='must be in'):
        SampleSettings.model_validate(raw)
    SampleSettings.model_validate(
        {**raw, 'controls': {'style': {'polarity': 'bipolar'}}}
    )


@pytest.mark.parametrize(
    'raw',
    [
        {'maximum_voices': 12},
        {'maximum_voices': 12, 'same_key': 'release'},
        {'maximum_voices': 12, 'same_key': 'replace', 'overflow': 'replace_oldest'},
    ],
)
def test_voice_policy_round_trips(raw: dict[str, object]) -> None:
    policy = selection.VoicePolicy.model_validate(raw)
    assert selection.VoicePolicy.model_validate_json(policy.model_dump_json()) == policy
    assert policy.model_dump(mode='json', exclude_unset=True) == raw
    assert SampleSettings.model_validate({'voice_policy': raw}).voice_policy == policy


@pytest.mark.parametrize(
    'raw',
    [
        {},
        {'maximum_voices': 0},
        {'maximum_voices': True},
        {'maximum_voices': 1.5},
        {'maximum_voices': 1, 'same_key': 'restart'},
        {'maximum_voices': 1, 'overflow': 'newest'},
    ],
)
def test_voice_policy_rejects_invalid_values(raw: dict[str, object]) -> None:
    with pytest.raises(ValidationError):
        selection.VoicePolicy.model_validate(raw)


@pytest.mark.parametrize('mode', ['cycle', 'random', 'shuffle'])
def test_selection_matches_portable_draw_vectors(mode: str) -> None:
    case = json.loads(
        (Path(__file__).parents[1] / 'conformance/selection.json').read_text()
    )
    state = selection.SelectionState(seed=case['seed'])
    definition = selection.Selection(name=case['selection'], mode=mode)
    choices = []
    for _ in case['choices'][mode]:
        choice, state = selection.choose(
            definition,
            state,
            case['part'],
            case['trigger'],
            case['key'],
            case['candidates'],
        )
        choices.append(choice)
        if len(choices) == 1:
            assert (
                state.sequences[0].model_dump(
                    mode='json', include={'counter', 'remaining', 'previous'}
                )
                == case['after_first'][mode]
            )
            state = selection.SelectionState.model_validate_json(
                state.model_dump_json()
            )
    assert choices == case['choices'][mode]
    assert (
        state.sequences[0].model_dump(
            mode='json', include={'counter', 'remaining', 'previous'}
        )
        == case['final'][mode]
    )


def test_random_selection_is_reproducible_and_part_local() -> None:
    takes = selection.Selection(name='takes', mode='random')
    state = selection.SelectionState(seed=42)
    choices = []
    for _ in range(4):
        choice, state = selection.choose(
            takes, state, 'piano', 'start', 60, ['take-c', 'take-a', 'take-b']
        )
        choices.append(choice)
    replay = selection.SelectionState(seed=42)
    replayed = []
    for _ in range(4):
        choice, replay = selection.choose(
            takes, replay, 'piano', 'start', 60, ['take-a', 'take-b', 'take-c']
        )
        replayed.append(choice)
    assert replayed == choices
    assert len(set(choices)) > 1
    other, _ = selection.choose(
        takes, selection.SelectionState(seed=42), 'drums', 'start', 60, ['take-a']
    )
    assert other == 'take-a'
    choice, restored = selection.choose(
        takes, state, 'piano', 'start', 60, ['take-a', 'take-b', 'take-c']
    )
    replay_choice, replay_state = selection.choose(
        takes, replay, 'piano', 'start', 60, ['take-a', 'take-b', 'take-c']
    )
    assert choice == replay_choice
    assert restored == replay_state


def test_note_on_sequence_advances_on_unmapped_keys() -> None:
    raw = document(
        slot={
            'mapping': {'lowest_key': 60, 'highest_key': 60, 'pitch_tracking': False},
            'sequence': {'length': 2, 'position': 1},
        }
    )
    events = [
        Trigger(tick=0, ordinal=0, part='piano', trigger_id='first', key=60),
        Trigger(tick=1, ordinal=1, part='piano', trigger_id='outside', key=61),
        Trigger(tick=2, ordinal=2, part='piano', trigger_id='third', key=60),
        Trigger(tick=3, ordinal=3, part='organ', trigger_id='other', key=60),
    ]

    result = trace.prepare(SampleInstrument.model_validate(raw), events, seed=42)

    starts = [a.trigger_id for a in result.actions if isinstance(a, trace.VoiceStart)]
    assert starts == [
        'first',
        'third',
        'other',
    ]
    assert result.snapshots[0].selection.note_on_counts == {'piano': 3, 'organ': 1}


def test_sequence_position_rejects_invalid_cycles_and_release_triggers() -> None:
    for sequence_position in (
        {'length': 0, 'position': 1},
        {'length': 2, 'position': 3},
    ):
        with pytest.raises(ValidationError):
            SampleInstrument.model_validate(
                document(slot={'sequence': sequence_position})
            )
    with pytest.raises(ValidationError, match='requires a note-on or control trigger'):
        SampleInstrument.model_validate(
            document(
                slot={
                    'sequence': {'length': 2, 'position': 1},
                    'trigger': 'release',
                    'playback': {'mode': 'one_shot'},
                }
            )
        )


@pytest.mark.parametrize('seed', range(32))
def test_shuffle_selection_visits_every_candidate_before_refilling(seed: int) -> None:
    takes = selection.Selection(name='takes', mode='shuffle')
    state = selection.SelectionState(seed=seed)
    choices = []
    for _ in range(6):
        choice, state = selection.choose(
            takes, state, 'piano', 'start', 60, ['take-a', 'take-b', 'take-c']
        )
        choices.append(choice)
    assert set(choices[:3]) == {'take-a', 'take-b', 'take-c'}
    assert set(choices[3:]) == {'take-a', 'take-b', 'take-c'}
    assert choices[2] != choices[3]


def test_selection_state_requires_canonical_sequences() -> None:
    with pytest.raises(ValidationError, match='sorted'):
        selection.SelectionSequence(
            part='piano',
            selection='takes',
            trigger='start',
            key=60,
            candidates=['take-b', 'take-a'],
        )


def test_random_ranges_share_one_value_per_input_event() -> None:
    raw = document()
    raw['slots'][0].update(
        {'name': 'wide', 'random_range': {'minimum': 0.8, 'maximum': 1}}
    )
    narrow = raw['slots'][0].copy()
    narrow.update(
        {
            'name': 'narrow',
            'random_range': {'minimum': 0.9, 'maximum': 1},
        }
    )
    gap = raw['slots'][0].copy()
    gap.update({'name': 'gap', 'random_range': {'minimum': 0, 'maximum': 0.8}})
    raw['slots'].extend([narrow, gap])
    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [Trigger(tick=0, ordinal=0, part='piano', trigger_id='note-a', key=60)],
        seed=42,
    )
    assert [
        action.template
        for action in result.actions
        if isinstance(action, trace.VoiceStart)
    ] == ['wide', 'narrow']


def test_pan_and_routes_match_shared_vectors() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/channel-routing.json').read_text()
    )
    for law, stereo, position, expected in vectors['pan']:
        gains = processing.pan_gains(position, processing.PanLaw(law), stereo=stereo)
        assert gains == pytest.approx(expected, abs=1e-14, rel=0)
    for law, balance, width, position, expected in vectors['stereo_stages']:
        matrix = processing.stereo_matrix(
            balance, width, position, processing.PanLaw(law)
        )
        for row, wanted in zip(matrix, expected, strict=True):
            assert row == pytest.approx(wanted, abs=1e-14, rel=0)
    for spec in vectors['matrices']:
        routes = [processing.ChannelRoute.model_validate(r) for r in spec['routes']]
        gains = [1.0] * len(spec['outputs'])
        if spec['spatial'] is not None and spec['outputs'] == ['left', 'right']:
            law, pan, balance = spec['spatial']
            if spec['inputs'] == ['mono']:
                gains = [
                    g / 2**-0.5
                    for g in processing.pan_gains(
                        pan, processing.PanLaw(law), stereo=False
                    )
                ]
            elif spec['inputs'] == ['left', 'right']:
                gains = processing.pan_gains(
                    balance, processing.PanLaw(law), stereo=True
                )
        matrix = [
            [
                sum(r.gain for r in routes if r.input == i and r.output == o) * gain
                for o, gain in zip(spec['outputs'], gains, strict=True)
            ]
            for i in spec['inputs']
        ]
        for row, expected in zip(matrix, spec['expected'], strict=True):
            assert row == pytest.approx(expected, abs=1e-14, rel=0)


def test_sampler_spatial_bounds_include_activation_and_layering() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/sampler-spatial.json').read_text()
    )
    settings = SampleSettings.model_validate(vectors['instrument'])
    for target in ('pan', 'stereo_balance', 'stereo_width', 'stereo_position'):
        assert processing.spatial_bounds(settings, target) == tuple(vectors[target])
    for case in vectors['slots']:
        authored = document({'processing': case['processing']})
        authored['settings'] = vectors['instrument']
        if case['valid']:
            SampleInstrument.model_validate(authored)
        else:
            with pytest.raises(ValueError, match=r'combined .* exceeds \[-1, 1\]'):
                SampleInstrument.model_validate(authored)


def test_slot_categories_and_selection_match_shared_vectors() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/slot-settings.json').read_text()
    )
    group = SlotGroup.model_validate(vectors['group'] | {'name': 'group'})
    for case in vectors['cases']:
        members = {'group': group.name} if case['grouped'] else {}
        slot = SampleSlot.model_validate(document(case['slot'] | members)['slots'][0])
        inherited = group if case['grouped'] else None
        settings = effective_settings(slot, inherited)
        assert settings.processing.volume_db == case['volume_db']
        assert settings.processing.tuning_cents == case['tuning_cents']
        assert (settings.envelope is not None) == case['envelope']
        assert list(settings.envelfos) == case['envelfos']
        assert effective_selection(slot, inherited) == case['selection']
        if case['grouped'] and 'envelope' in case['slot']:
            assert slot.model_dump(exclude_none=True)['envelope'] is False
            assert slot.model_dump(include={'name'}) == {'name': slot.name}
            assert 'envelope' not in slot.model_dump(exclude={'envelope'})


def test_slot_group_inherits_whole_sound_settings_and_selection() -> None:
    group = {
        'name': 'close',
        'selection': 'takes',
        'processing': {'volume_db': -6},
    }
    raw = document(
        instrument={'selections': [{'name': 'takes', 'mode': 'cycle'}]},
        slot={'group': 'close'},
    )
    raw['groups'] = [group]
    instrument = SampleInstrument.model_validate(raw)
    slot = instrument.slots[0]
    assert effective_selection(slot, instrument.groups[0]) == 'takes'
    assert effective_settings(slot, instrument.groups[0]).processing.volume_db == -6
    overridden = slot.model_copy(
        update={'selection': False, 'processing': {'volume_db': 0}}
    )
    assert effective_selection(overridden, instrument.groups[0]) is None
    assert (
        effective_settings(overridden, instrument.groups[0]).processing.volume_db == 0
    )


def test_shared_take_selector_keeps_linked_slots_and_snapshot_order() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/selection.json').read_text()
    )['take_selector']
    raw = document(instrument={'selections': data['definition']['selections']})
    template = raw['slots'][0]
    raw['slots'] = [
        template
        | s
        | ({'microphone': s['name'].rsplit('-', 1)[1]} if 'take' in s else {})
        for s in data['definition']['slots']
    ]
    steps = iter(data['steps'])

    def eligible_slots(_: trace.EligibilityContext) -> list[str]:
        return next(steps)['eligible']

    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [
            Trigger(
                tick=i,
                ordinal=i,
                part=s['part'],
                trigger_id=f'note-{i}',
                key=s['key'],
            )
            for i, s in enumerate(data['steps'])
        ],
        seed=42,
        eligible_slots=eligible_slots,
    )
    starts = [a for a in result.actions if isinstance(a, trace.VoiceStart)]
    assert [
        [a.template for a in starts if a.tick == i] for i in range(len(data['steps']))
    ] == [s['selected'] for s in data['steps']]
    assert (
        result.snapshots[-1].selection.model_dump(mode='json')['sequences']
        == data['final']
    )


def test_linked_microphone_takes_share_a_selection_identity() -> None:
    raw = document(instrument={'selections': [{'name': 'takes', 'mode': 'cycle'}]})
    slots = []
    for take in ('strike-a', 'strike-b'):
        for microphone in ('close', 'room'):
            slot = raw['slots'][0].copy()
            slot.update(
                {
                    'name': f'{take}-{microphone}',
                    'selection': 'takes',
                    'take': take,
                    'microphone': microphone,
                    'alignment_frames': -12 if microphone == 'room' else 0,
                }
            )
            slots.append(slot)
    raw['slots'] = slots
    instrument = SampleInstrument.model_validate(raw)
    assert {s.take for s in instrument.slots} == {'strike-a', 'strike-b'}
    missing = raw.copy()
    missing['slots'] = slots[:-1]
    with pytest.raises(ValidationError, match='different microphones'):
        SampleInstrument.model_validate(missing)


def test_resonant_filter_uses_rbj_coefficients_and_configured_boundaries() -> None:
    filter = processing.ResonantFilter(name='tone', response='lowpass', cutoff_hz=1000)
    coefficients = processing.biquad_coefficients(filter, 48000)
    assert (coefficients.b0 + coefficients.b1 + coefficients.b2) / (
        1 + coefficients.a1 + coefficients.a2
    ) == pytest.approx(1)
    settings = processing.SoundSettings(
        processing=processing.Processing(filters=[filter])
    )
    assert processing.parameter_definition(
        settings, modulation.Target(name='filter-tone', parameter='cutoff_hz')
    ) == (modulation.Unit.hz, 1000)
    with pytest.raises(ValueError, match='rate bounds'):
        processing.biquad_coefficients(
            filter.model_copy(update={'cutoff_hz': 24000}), 48000
        )
    clamped = filter.model_copy(update={'cutoff_hz': 24000, 'boundary': 'clamp'})
    expected = processing.biquad_coefficients(
        clamped.model_copy(update={'cutoff_hz': 48000 * 0.5 * 0.999}), 48000
    )
    assert processing.biquad_coefficients(clamped, 48000) == expected


def test_semantic_trace_round_trips_resolved_voice_actions_and_snapshots() -> None:
    settings = processing.SoundSettings()
    action = trace.VoiceStart(
        tick=0,
        ordinal=0,
        voice_id='voice-1',
        part='piano',
        trigger_id='note-1',
        template='close-a',
        key=60,
        slice='strike-a',
        start_frame=100,
        alignment_frames=-12,
        channels=[processing.ChannelRoute(input='mono', output='left', gain=1)],
        settings=settings,
    )
    snapshot = trace.SampleSnapshot(
        tick=0,
        ordinal=0,
        selection=selection.SelectionState(seed=42),
        voices=[
            trace.ActiveVoice(
                voice_id='voice-1',
                part='piano',
                trigger_id='note-1',
                template='close-a',
                key=60,
            )
        ],
    )
    value = trace.SampleTrace(seed=42, actions=[action], snapshots=[snapshot])
    assert trace.SampleTrace.model_validate_json(value.model_dump_json()) == value
    with pytest.raises(ValidationError, match='ordered'):
        trace.SampleTrace(
            seed=42, actions=[action, action.model_copy(update={'tick': -1})]
        )


def test_signed_amplitude_is_limited_to_sampler_processing() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-signed-amplitude.json'
    case = json.loads(fixture.read_text())
    settings = case['settings']
    raw = case['instrument']
    raw['settings'].update(settings)
    raw['groups'] = [settings | {'name': 'signed'}]
    raw['slots'][0]['group'] = 'signed'
    instrument = SampleInstrument.model_validate(raw, context={'portable': True})
    prepared = trace.prepare(
        instrument,
        [Trigger(tick=0, ordinal=0, part='main', trigger_id='note', key=60)],
        seed=0,
    )
    restored = trace.SampleTrace.model_validate_json(prepared.model_dump_json())
    assert restored == prepared
    (start,) = (a for a in restored.actions if isinstance(a, trace.VoiceStart))
    (parameter,) = start.settings.modulation.parameters
    assert parameter.minimum == -2
    target = start.settings.resolve_target(parameter.target)
    assert isinstance(target, processing.ResolvedTarget)
    assert target.minimum == processing.TargetMinimum.unrestricted
    assert start.settings.modulation.routes[0].points[0].amount == -2
    assert start.settings.validate_context().is_complete()

    with pytest.raises(ValueError, match='nonnegative parameter domain'):
        processing.SoundSettings.model_validate(settings)
    synth = json.loads(fixture.with_name('synth-voice-sources.json').read_text())
    with pytest.raises(ValueError, match='nonnegative parameter domain'):
        SynthVoice.model_validate(synth['template'] | synth['sources'][0] | settings)
    unsigned = deepcopy(settings)
    unsigned['modulation']['parameters'][0]['minimum'] = 0
    with pytest.raises(ValueError, match='multipliers must be nonnegative'):
        processing.SoundSettings.model_validate(unsigned)
    unrelated = deepcopy(settings)
    unrelated['modulation']['parameters'][0].update(
        target={'name': 'processing', 'parameter': 'pan'}, unit='normalized', default=0
    )
    unrelated['modulation']['routes'][0]['target']['parameter'] = 'pan'
    with pytest.raises(ValueError, match='multipliers must be nonnegative'):
        processing.SamplerSoundSettings.model_validate(unrelated)
    invalid_envelope = {'polarity': 'bipolar', 'segments': [{'duration': 0, 'to': 1}]}
    with pytest.raises(ValueError, match='Amplitude envelope must be unipolar'):
        processing.SamplerSoundSettings.model_validate(
            settings | {'envelope': invalid_envelope}
        )


def test_prepare_emits_linked_start_release_and_unknown_release_actions() -> None:
    raw = document(instrument={'selections': [{'name': 'takes', 'mode': 'cycle'}]})
    raw['slots'][0].update(
        {
            'selection': 'takes',
            'take': 'hit-a',
            'microphone': 'close',
            'variation': {
                'delay_seconds': 0.01,
                'offset_frames': 20,
                'pitch_cents': 5,
                'gain_db': 1,
            },
        }
    )
    room = raw['slots'][0].copy()
    room.update({'name': 'room-a', 'microphone': 'room', 'alignment_frames': -12})
    raw['slots'].append(room)
    instrument = SampleInstrument.model_validate(raw)
    result = trace.prepare(
        instrument,
        [
            Trigger(tick=0, ordinal=0, part='piano', trigger_id='note-a', key=60),
            Release(tick=1, ordinal=1, part='piano', trigger_id='note-a'),
            Release(tick=2, ordinal=2, part='piano', trigger_id='missing'),
        ],
        seed=42,
    )
    assert [action.kind for action in result.actions] == [
        'trigger_context',
        'voice_start',
        'voice_start',
        'trigger_release',
        'voice_retirement',
        'voice_retirement',
        'diagnostic',
    ]
    assert result.actions[2].alignment_frames == -12
    assert result.actions[1].variation == result.actions[2].variation
    assert result.actions[-1].code == 'unknown-release'


@pytest.mark.parametrize('mode', ['one_shot', 'while_held'])
@pytest.mark.parametrize('sustained', [False, True])
def test_physical_release_is_observed_once_before_release_samples(
    mode: str, sustained: bool
) -> None:
    raw = document(
        instrument={
            'controls': {'sustain': {'default': int(sustained)}},
            'sustain': {'control': 'sustain'},
        },
        slot={'playback': {'mode': mode}},
    )
    release = raw['slots'][0].copy()
    release.update(
        {'name': 'release', 'trigger': 'release', 'playback': {'mode': 'one_shot'}}
    )
    raw['slots'].append(release)
    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [
            Trigger(tick=0, ordinal=0, part='piano', trigger_id='note', key=60),
            Release(tick=1, ordinal=1, part='piano', trigger_id='note'),
            Release(tick=2, ordinal=2, part='piano', trigger_id='note'),
        ],
        seed=42,
    )
    releases = [
        a for a in result.actions if isinstance(a, instrument_trace.TriggerRelease)
    ]
    assert releases == [
        instrument_trace.TriggerRelease(
            tick=1, ordinal=1, part='piano', trigger_id='note'
        )
    ]
    index = result.actions.index(releases[0])
    assert isinstance(result.actions[index + 1], trace.VoiceStart)
    assert result.actions[index + 1].template == 'release'
    retirements = [
        a for a in result.actions if isinstance(a, instrument_trace.VoiceRetirement)
    ]
    assert len(retirements) == int(mode != 'one_shot' and not sustained)
    assert trace.SampleTrace.model_validate_json(result.model_dump_json()) == result


def test_prepare_keeps_repeated_keys_until_their_first_releases() -> None:
    raw = document()
    raw['slots'][0]['name'] = 'start'
    release = raw['slots'][0].copy()
    release.update(
        {'name': 'release', 'trigger': 'release', 'playback': {'mode': 'one_shot'}}
    )
    logical_release = raw['slots'][0].copy()
    logical_release.update(
        {
            'name': 'logical-release',
            'trigger': 'logical_release',
            'playback': {'mode': 'one_shot'},
        }
    )
    raw['slots'].extend([release, logical_release])
    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [
            Trigger(tick=0, ordinal=0, part='piano', trigger_id='first', key=60),
            Trigger(tick=1, ordinal=1, part='piano', trigger_id='second', key=60),
            Release(tick=2, ordinal=2, part='piano', trigger_id='second'),
            Release(tick=3, ordinal=3, part='piano', trigger_id='first'),
            Release(tick=4, ordinal=4, part='piano', trigger_id='second'),
        ],
        seed=42,
    )
    starts = [
        action for action in result.actions if isinstance(action, trace.VoiceStart)
    ]
    assert [(action.trigger_id, action.template) for action in starts] == [
        ('first', 'start'),
        ('second', 'start'),
        ('second', 'release'),
        ('second', 'logical-release'),
        ('first', 'release'),
        ('first', 'logical-release'),
    ]
    assert [
        (trigger.trigger_id, trigger.templates, trigger.logical_released)
        for trigger in result.snapshots[0].triggers
    ] == [
        ('first', ['start'], True),
        ('second', ['start'], True),
    ]


@pytest.mark.parametrize(
    ('fixture', 'tail'),
    [
        ('logical-release-history', 'tail'),
        ('logical-release-without-attack', 'optional'),
    ],
)
def test_prepare_preserves_logical_release_selection_for_each_trigger(
    fixture: str, tail: str
) -> None:
    case = json.loads(Path(f'conformance/{fixture}.json').read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=1)
    assert [
        [a.tick, a.trigger_id, a.template]
        for a in result.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['starts']
    assert result.snapshots[0].triggers[0].logical_release_templates == [tail]
    assert trace.SampleTrace.model_validate_json(result.model_dump_json()) == result


@pytest.mark.parametrize(('delayed', 'release_tick'), [(False, 2), (True, 4)])
def test_logical_release_can_skip_chokes_at_pedal_up(
    delayed: bool, release_tick: int
) -> None:
    case = json.loads(Path('conformance/callback-logical-release.json').read_text())
    body = case['instrument']
    body.pop('logical_release_checks_callback_attacks')
    body['suppress_delayed_release_chokes'] = True
    body['settings']['controls']['sustain']['default'] = int(delayed)
    body['slots'][0]['mapping']['lowest_key'] = 60
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(SampleInstrument.model_validate(body), events, seed=1)
    assert [
        a.tick
        for a in result.actions
        if isinstance(a, trace.VoiceStart) and a.template == 'tail'
    ] == [release_tick]
    assert any(
        a.kind == 'voice_retirement' and a.cause == 'choke' for a in result.actions
    ) == (not delayed)


def test_key_pressure_is_local_to_part_and_key_and_captured_at_note_off() -> None:
    case = json.loads(Path('conformance/key-pressure.json').read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=1)
    assert [
        [a.tick, a.trigger_id, a.template]
        for a in result.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['starts']
    selection = result.snapshots[0].selection
    assert selection.model_dump(mode='json')['key_pressures'] == case['key_pressures']
    assert trace.SampleTrace.model_validate_json(result.model_dump_json()) == result


def test_note_voice_pools_retire_selected_onset_layers() -> None:
    data = json.loads(Path('conformance/note-voice-pools.json').read_text())
    for case in data['cases']:
        pool = data['instrument']['note_voice_pools'][0]
        pool['victim'] = case['victim']
        pool['maximum_voices'] = case['limit']
        data['events'][-1]['velocity'] = case['last_velocity']
        events = TypeAdapter(list[PerformanceEvent]).validate_python(data['events'])
        instrument = SampleInstrument.model_validate(data['instrument'])
        result = trace.prepare(instrument, events, seed=1)
        templates = {
            a.voice_id: a.template
            for a in result.actions
            if isinstance(a, trace.VoiceStart)
        }
        assert [
            [a.tick, templates[a.voice_id]]
            for a in result.actions
            if a.kind == 'voice_retirement' and a.action == 'release'
        ] == case['retirements']
        assert [v.template for v in result.snapshots[0].voices] == case['survivors']


def test_live_key_pressure_seeds_only_matching_trigger_contexts() -> None:
    case = json.loads(Path('conformance/key-pressure.json').read_text())
    settings = case['instrument']['settings']
    settings['key_pressure_control'] = 'pressure'
    settings['controls']['pressure'] = {}
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=1)
    assert [
        (a.key, a.controls['pressure'])
        for a in result.actions
        if a.kind == 'trigger_context'
    ] == [(60, 0.5), (61, 0), (60, 0)]
    assert [
        (a.tick, a.part, a.key, a.control, a.value)
        for a in result.actions
        if a.kind == 'key_pressure'
    ] == [(0, 'main', 60, 'pressure', 0.5), (2, 'main', 60, 'pressure', 0)]
    assert trace.SampleTrace.model_validate_json(result.model_dump_json()) == result


def test_callback_key_pressure_requires_a_bound_note_on_source() -> None:
    data = json.loads(Path('conformance/callback-key-pressure.json').read_text())
    instrument = SampleInstrument.model_validate(data)
    restored = SampleInstrument.model_validate_json(instrument.model_dump_json())
    assert restored == instrument
    callback = restored.model_dump()['slots'][0]['bindings'][0]['callback']
    assert callback == data['slots'][0]['bindings'][0]['callback']
    raw = data['slots'][1]['bindings'][0]
    assert restored.model_dump()['slots'][1]['bindings'][0]['callback'] == {
        'points': [0, 1],
        'step': 0,
    }
    raw['control'] = 'other'
    with pytest.raises(ValidationError, match='requires the key pressure control'):
        SampleInstrument.model_validate(data)
    raw['control'] = 'pressure'
    raw['smoothing'] = '1/100 s'
    with pytest.raises(ValidationError, match='Per-key callback pressure requires raw'):
        SampleInstrument.model_validate(data)
    raw['smoothing'] = '0 s'
    slot = data['slots'][0]
    slot['bindings'][0]['control'] = 'other'
    with pytest.raises(ValidationError, match='requires the key pressure control'):
        SampleInstrument.model_validate(data)
    slot['bindings'][0]['control'] = 'pressure'
    slot['trigger'] = 'release'
    with pytest.raises(ValidationError, match='note-on sampler slot'):
        SampleInstrument.model_validate(data)
    slot['trigger'] = 'start'
    slot['modulation']['sources'][0]['scope'] = 'part'
    with pytest.raises(ValidationError, match='trigger-scoped source'):
        SampleInstrument.model_validate(data)


def test_latest_key_velocity_is_captured_before_sustain_release() -> None:
    case = json.loads(Path('conformance/latest-key-release-velocity.json').read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=1)
    assert [
        [a.tick, a.trigger_id, a.template, a.velocity]
        for a in result.actions
        if isinstance(a, trace.VoiceStart) and a.template != 'attack'
    ] == case['starts']
    assert result.snapshots[0].triggers[0].velocity == 0.25
    assert result.snapshots[0].triggers[0].release_velocity == 0.75
    assert trace.SampleTrace.model_validate_json(result.model_dump_json()) == result


@pytest.mark.parametrize('enabled', [False, True])
def test_prepare_can_release_a_note_without_an_attack_voice(enabled: bool) -> None:
    case = json.loads(
        Path('conformance/physical-release-without-attack.json').read_text()
    )
    case['instrument']['physical_release_without_attack'] = enabled
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=1)
    assert [
        [a.tick, a.trigger_id, a.template]
        for a in result.actions
        if isinstance(a, trace.VoiceStart)
    ] == (case['starts'] if enabled else [])


def test_prepare_defers_logical_release_and_emits_sustain_crossings() -> None:
    raw = document(
        instrument={'controls': {'sustain': {}}, 'sustain': {'control': 'sustain'}}
    )
    raw['slots'][0]['name'] = 'start'
    for name, trigger, mapping in [
        ('release', 'release', None),
        ('logical-release', 'logical_release', None),
        ('pedal-down', 'sustain_press', {'event_key': 50}),
        ('pedal-up', 'sustain_release', {'event_key': 50}),
    ]:
        slot = raw['slots'][0].copy()
        slot.update(
            {'name': name, 'trigger': trigger, 'playback': {'mode': 'one_shot'}}
        )
        if mapping is not None:
            slot['mapping'] = {**slot['mapping'], **mapping, 'pitch_tracking': False}
        raw['slots'].append(slot)
    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [
            ControlChange(
                tick=0,
                ordinal=0,
                scope='part',
                part='piano',
                control='sustain',
                value=1,
            ),
            ControlChange(
                tick=1,
                ordinal=1,
                scope='part',
                part='piano',
                control='sustain',
                value=1,
            ),
            Trigger(tick=2, ordinal=2, part='piano', trigger_id='note', key=60),
            Release(tick=3, ordinal=3, part='piano', trigger_id='note'),
            ControlChange(
                tick=4,
                ordinal=4,
                scope='part',
                part='piano',
                control='sustain',
                value=0,
            ),
            ControlChange(
                tick=5,
                ordinal=5,
                scope='part',
                part='piano',
                control='sustain',
                value=0,
            ),
        ],
        seed=42,
    )
    starts = [
        action for action in result.actions if isinstance(action, trace.VoiceStart)
    ]
    assert [(action.trigger_id, action.template) for action in starts] == [
        (None, 'pedal-down'),
        ('note', 'start'),
        ('note', 'release'),
        ('note', 'logical-release'),
        (None, 'pedal-up'),
    ]
    retirements = [
        action for action in result.actions if isinstance(action, trace.VoiceRetirement)
    ]
    assert [(action.tick, action.cause) for action in retirements] == [
        (4, trace.RetirementCause.logical_release)
    ]


def test_prepare_does_not_emit_release_slots_for_a_choked_trigger() -> None:
    raw = document(slot={'name': 'held', 'choke_group': 'held'})
    raw['slots'][0]['mapping']['highest_key'] = 60
    choker = raw['slots'][0].copy()
    choker.update(
        {
            'name': 'choker',
            'mapping': {**choker['mapping'], 'lowest_key': 61, 'highest_key': 61},
            'chokes': [{'group': 'held', 'mode': 'immediate'}],
        }
    )
    release = raw['slots'][0].copy()
    release.update(
        {'name': 'release', 'trigger': 'release', 'playback': {'mode': 'one_shot'}}
    )
    logical_release = release.copy()
    logical_release.update({'name': 'logical-release', 'trigger': 'logical_release'})
    raw['slots'].extend([choker, release, logical_release])
    result = trace.prepare(
        SampleInstrument.model_validate(raw),
        [
            Trigger(tick=0, ordinal=0, part='piano', trigger_id='first', key=60),
            Trigger(tick=1, ordinal=1, part='piano', trigger_id='second', key=61),
            Release(tick=2, ordinal=2, part='piano', trigger_id='first'),
        ],
        seed=42,
    )
    starts = [
        action for action in result.actions if isinstance(action, trace.VoiceStart)
    ]
    assert [(action.trigger_id, action.template) for action in starts] == [
        ('first', 'held'),
        ('second', 'choker'),
    ]


def test_pitch_tracking_uses_a_reference_frequency_not_selection_key() -> None:
    mapping = playback.Mapping(
        lowest_key=-200, highest_key=10000, reference_pitch_hz=443.123456
    )
    assert mapping.reference_pitch_hz == 443.123456
    with pytest.raises(ValidationError, match='reference_pitch_hz'):
        playback.Mapping(lowest_key=0, highest_key=127)
    assert (
        playback.Mapping(
            lowest_key=0, highest_key=127, pitch_tracking=False
        ).reference_pitch_hz
        is None
    )


def test_release_and_sustain_slots_can_inherit_one_shot() -> None:
    for trigger in ('release', 'logical_release'):
        SampleInstrument.model_validate(
            document(
                slot={'trigger': trigger}, instrument={'playback': {'mode': 'one_shot'}}
            )
        )
    mapping = {
        'lowest_key': 60,
        'highest_key': 60,
        'event_key': 60,
        'pitch_tracking': False,
    }
    for trigger in ('sustain_press', 'sustain_release'):
        SampleInstrument.model_validate(
            document(
                slot={'trigger': trigger, 'mapping': mapping},
                instrument={
                    'playback': {'mode': 'one_shot'},
                    'controls': {'sustain': {}},
                    'sustain': {'control': 'sustain'},
                },
            )
        )
    with pytest.raises(ValidationError, match='require a sustain control'):
        SampleInstrument.model_validate(
            document(
                slot={'trigger': 'sustain_press', 'mapping': mapping},
                instrument={
                    'playback': {'mode': 'one_shot'},
                },
            )
        )


@pytest.mark.parametrize(
    ('trigger', 'mapping'),
    [
        ('sustain_press', {'pitch_tracking': False}),
        ('sustain_press', {'pitch_tracking': False, 'event_key': 100}),
        ('sustain_release', {'reference_pitch_hz': 440, 'event_key': 60}),
        ('start', {'pitch_tracking': False, 'event_key': 60}),
    ],
)
def test_sustain_event_keys_are_contained_untracked_and_not_ordinary_keys(
    trigger: str, mapping: dict[str, object]
) -> None:
    with pytest.raises(ValidationError):
        SampleInstrument.model_validate(
            document(
                slot={
                    'trigger': trigger,
                    'mapping': {'lowest_key': 48, 'highest_key': 84, **mapping},
                },
                instrument={
                    'playback': {'mode': 'one_shot'},
                    'controls': {'sustain': {}},
                    'sustain': {'control': 'sustain'},
                },
            )
        )


def test_cross_references_and_sustain_alternative_keys() -> None:
    raw = document(
        instrument={
            'selections': [{'name': 'takes', 'mode': 'cycle'}],
            'playback': {'mode': 'one_shot'},
            'controls': {'sustain': {}},
            'sustain': {'control': 'sustain'},
        },
        slot={
            'selection': 'takes',
            'choke_group': 'tails',
            'chokes': [{'group': 'tails', 'mode': 'immediate'}],
            'trigger': 'sustain_press',
            'mapping': {
                'lowest_key': 48,
                'highest_key': 84,
                'event_key': 60,
                'pitch_tracking': False,
            },
        },
    )
    instrument = SampleInstrument.model_validate(raw)
    second = instrument.slots[0].model_dump(exclude_unset=True)
    second['name'] = 'second'
    raw['slots'].append(second)
    SampleInstrument.model_validate(raw)
    second['mapping'] = {
        'lowest_key': 48,
        'highest_key': 84,
        'event_key': 61,
        'pitch_tracking': False,
    }
    with pytest.raises(ValidationError, match='share event_key'):
        SampleInstrument.model_validate(raw)
    second['name'] = 'glass'
    with pytest.raises(ValidationError, match='duplicate slot ID'):
        SampleInstrument.model_validate(raw)


def test_unknown_fields_and_old_bank_key_are_rejected() -> None:
    with pytest.raises(ValidationError):
        SampleInstrument.model_validate({**document(), 'bank': {}})
    with pytest.raises(ValidationError):
        SampleInstrument.model_validate(document(slot={'playback': {'typo': 1}}))


def test_preparation_revalidates_edited_instrument_collections() -> None:
    instrument = SampleInstrument.model_validate(document())
    instrument.slots.append(instrument.slots[0])
    with pytest.raises(ValueError, match='duplicate slot ID'):
        trace.prepare(instrument, [], seed=42)


@pytest.mark.parametrize('order', list(processing.FilterOrder))
def test_filter_order_round_trips_with_processing(
    order: processing.FilterOrder,
) -> None:
    value = processing.Processing(filter_order=order)
    assert processing.Processing.model_validate_json(value.model_dump_json()) == value
    assert value.filter_order == order
    assert (
        processing.Processing().filter_order == processing.FilterOrder.before_amplitude
    )


def test_active_sample_filter_chains_reject_conflicting_orders() -> None:
    filter = {'name': 'tone', 'response': 'lowpass', 'cutoff_hz': 1000}
    raw = document(
        slot={'processing': {'filters': [filter], 'filter_order': 'after_amplitude'}},
        instrument={'processing': {'filters': [filter]}},
    )
    with pytest.raises(ValueError, match='active filter chains require the same order'):
        SampleInstrument.model_validate(raw)


def test_empty_instrument_filter_chain_does_not_override_slot_order() -> None:
    value = SampleInstrument.model_validate(
        document(slot={'processing': {'filter_order': 'after_amplitude'}})
    )
    assert (
        value.slots[0].processing.filter_order == processing.FilterOrder.after_amplitude
    )


def document(
    slot: dict[str, object] | None = None, instrument: dict[str, object] | None = None
) -> dict[str, object]:
    return {
        'kind': 'sample_instrument',
        'slices': [{'name': 'glass', 'asset': 'glass', 'end_frame': 48000}],
        'settings': instrument or {},
        'slots': [
            {
                'name': 'glass',
                'slice': 'glass',
                'channels': [{'input': 'mono', 'output': 'mono', 'gain': 1}],
                'mapping': {
                    'lowest_key': 48,
                    'highest_key': 84,
                    'reference_pitch_hz': 60,
                },
                **(slot or {}),
            }
        ],
    }
