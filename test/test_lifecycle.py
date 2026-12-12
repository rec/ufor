import json
from fractions import Fraction
from pathlib import Path

import pytest
from pydantic import TypeAdapter

from ufor import modulation, synth, synth_trace
from ufor.control import TempoMap
from ufor.envelfo import Envelope
from ufor.events import ControlChange, PerformanceEvent, Release, Trigger
from ufor.instrument_trace import TriggerContext, TriggerRelease, VoiceRetirement
from ufor.samples import trace
from ufor.samples.controls import ControlDeclaration
from ufor.samples.instrument import SampleInstrument
from ufor.samples.processing import SoundSettings
from ufor.samples.selection import Choke, Sustain, VoicePolicy, VoicePool
from ufor.synth import SynthInstrument
from ufor.voice_admission import VoiceAdmission, plan_retirements
from ufor.voice_release import ReleasePlan, ReleaseRequest, plan_release

CASES = json.loads(
    (Path(__file__).parents[1] / 'conformance/instrument-lifecycle.json').read_text()
)


def test_sampler_amplitude_stage_controls_require_declared_unipolar_sources() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-stage-controls.json'
    document = json.loads(fixture.read_text())
    instrument = SampleInstrument.model_validate(document)
    envelope = instrument.groups[0].envelope
    assert envelope is not None
    assert envelope.stage_controls[0].duration_depths == {'shorten': Fraction(-1, 32)}
    assert 'stage_controls' not in instrument.settings.envelope.model_dump()
    assert (
        SampleInstrument.model_validate_json(instrument.model_dump_json()) == instrument
    )

    del document['settings']['controls']['shorten']
    with pytest.raises(ValueError, match='Unknown envelope stage control: shorten'):
        SampleInstrument.model_validate(document)
    document['settings']['controls']['shorten'] = {'polarity': 'bipolar'}
    with pytest.raises(
        ValueError, match='Envelope stage control must be unipolar: shorten'
    ):
        SampleInstrument.model_validate(document)
    document['settings']['controls']['shorten'] = {}
    document['slots'][0]['trigger'] = 'release'
    document['slots'][0]['playback'] = {'mode': 'one_shot'}
    with pytest.raises(
        ValueError, match='Stage-controlled amplitude requires a note-on'
    ):
        SampleInstrument.model_validate(document)


def test_sampler_modulation_stage_controls_require_a_note_on_and_part_controls() -> (
    None
):
    fixture = (
        Path(__file__).parents[1] / 'conformance/sample-modulation-stage-controls.json'
    )
    document = json.loads(fixture.read_text())
    context = {'portable': True}
    instrument = SampleInstrument.model_validate(document, context=context)
    group = instrument.groups[0]
    envelope = group.envelfos['contour']
    assert isinstance(envelope, Envelope)
    assert envelope.stage_controls[0].duration_depths == {'shorten': Fraction(-1, 32)}
    assert group.validate_context().unresolved_controls == ['accent', 'shorten', 'tail']
    assert group.validate_context(instrument.settings.controls).is_complete()
    with pytest.raises(
        ValueError, match='Modulation envelope stage controls require a sampler'
    ):
        SoundSettings(envelfos=group.envelfos)

    del document['settings']['controls']['shorten']
    with pytest.raises(ValueError, match='Unknown envelope stage control: shorten'):
        SampleInstrument.model_validate(document, context=context)
    document['settings']['controls']['shorten'] = {'polarity': 'bipolar'}
    with pytest.raises(
        ValueError, match='Envelope stage control must be unipolar: shorten'
    ):
        SampleInstrument.model_validate(document, context=context)
    document['settings']['controls']['shorten'] = {}
    document['slots'][0]['trigger'] = 'release'
    document['slots'][0]['playback'] = {'mode': 'one_shot'}
    with pytest.raises(
        ValueError, match='Stage-controlled modulation requires a note-on'
    ):
        SampleInstrument.model_validate(document, context=context)


def test_sample_trace_carries_the_captured_choke_release_override() -> None:
    case = json.loads(
        (
            Path(__file__).parents[1] / 'conformance/sample-choke-release.json'
        ).read_text()
    )
    instrument = SampleInstrument.model_validate(
        case['instrument'], context={'portable': True}
    )
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = trace.prepare(instrument, events, seed=0)
    assert [
        a.model_dump(mode='json')
        for a in result.actions
        if isinstance(a, VoiceRetirement)
    ] == [case['retirement']]
    case['instrument']['groups'][0]['envelope']['release'] = [
        {'duration': '1 s', 'to': 0}
    ]
    with pytest.raises(ValueError, match='captured exponential release'):
        SampleInstrument.model_validate(case['instrument'])


def test_sample_trace_freezes_each_note_source_window() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-source-window.json'
    case = json.loads(fixture.read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    assert 'source_window' not in instrument.slots[-1].model_dump()
    assert 'empty_policy' not in instrument.slots[0].model_dump()['source_window']
    assert 'loop_policy' not in instrument.slots[0].model_dump()['source_window']
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    prepared = trace.prepare(instrument, events, seed=0)
    first = trace.prepare(instrument, events[:4], seed=0)
    assert first.actions == [a for a in prepared.actions if a.tick < 512]
    standalone = trace.SampleTrace.model_validate_json(
        prepared.model_copy(update={'snapshots': []}).model_dump_json()
    )
    starts = [
        a.model_dump(mode='json')
        for a in standalone.actions
        if isinstance(a, trace.VoiceStart)
    ]
    assert [[a['tick'], a['template'], a.get('window')] for a in starts] == case[
        'windows'
    ]
    assert all(a['start_frame'] == 100 for a in starts)
    assert all('window' not in a for a in starts if a['template'] == 'fixed')

    for controls, message in [
        ({'end_depths': {'unbound': -1}}, 'Unknown source window control'),
        ({'end_depths': {'end': -4000}}, 'can produce an empty interval'),
    ]:
        case = json.loads(fixture.read_text())
        case['instrument']['slots'][0]['source_window'].update(controls)
        with pytest.raises(ValueError, match=message):
            SampleInstrument.model_validate(case['instrument'])
    case = json.loads(fixture.read_text())
    case['instrument']['slices'][0]['loop'] = {'start_frame': 1500, 'end_frame': 2000}
    with pytest.raises(ValueError, match='require directional unlooped'):
        SampleInstrument.model_validate(case['instrument'])


def test_continuous_source_window_keeps_the_authored_trace() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-continuous-window.json'
    case = json.loads(fixture.read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    assert SampleInstrument.model_validate_json(instrument.model_dump_json()) == (
        instrument
    )
    (slot,) = instrument.slots
    assert slot.source_window is not None
    assert not slot.source_window.captures_onset
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    prepared = trace.prepare(instrument, events, seed=0)
    (voice,) = (a for a in prepared.actions if isinstance(a, trace.VoiceStart))
    assert voice.start_frame == 128
    assert 'window' not in voice.model_dump()
    captured = json.loads(fixture.read_text())['instrument']
    captured['slots'][0]['source_window'].update(case['captured_offset'])
    result = trace.prepare(SampleInstrument.model_validate(captured), events, seed=0)
    (start,) = (a for a in result.actions if isinstance(a, trace.VoiceStart))
    assert start.model_dump()['window'] == case['captured_window']
    for overrides, message in case['invalid_windows']:
        invalid = json.loads(fixture.read_text())['instrument']
        invalid['slots'][0]['source_window'].update(overrides)
        with pytest.raises(ValueError, match=message):
            SampleInstrument.model_validate(invalid)
    for overrides in case['invalid_loops']:
        invalid = json.loads(fixture.read_text())['instrument']
        invalid['slices'][0]['loop'].update(overrides)
        with pytest.raises(ValueError, match='indefinite directional loop'):
            SampleInstrument.model_validate(invalid)
    invalid = json.loads(fixture.read_text())['instrument']
    invalid['slots'][0]['playback'] = {'direction': 'backward'}
    with pytest.raises(ValueError, match='loop matching playback'):
        SampleInstrument.model_validate(invalid)
    authored = case['instrument']
    del authored['slots'][0]['source_window']
    assert prepared == trace.prepare(
        SampleInstrument.model_validate(authored), events, seed=0
    )


@pytest.mark.parametrize('reverse', [False, True])
def test_source_windows_capture_bounds_around_the_authored_loop(reverse: bool) -> None:
    fixture = (
        Path(__file__).parents[1] / 'conformance/sample-contained-loop-window.json'
    )
    case = json.loads(fixture.read_text())
    if reverse:
        case['instrument']['slots'][0]['playback'] = {'direction': 'backward'}
        case['instrument']['slices'][0]['loop'].update(
            direction='backward', start_frame=868, end_frame=1380
        )
        case['windows'] = [
            {'start_frame': 868, 'end_frame': 1380},
            {'start_frame': 100, 'end_frame': 2020},
        ]
    instrument = SampleInstrument.model_validate(case['instrument'])
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    prepared = trace.prepare(instrument, events, seed=0)
    assert [
        a.model_dump(mode='json')['window']
        for a in prepared.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['windows']
    for overrides in case['invalid_windows']:
        invalid = json.loads(instrument.model_dump_json())
        invalid['slots'][0]['source_window'].update(overrides)
        with pytest.raises(ValueError, match='can exclude part of the loop'):
            SampleInstrument.model_validate(invalid)
    held = case['instrument']
    window = held['slots'][0]['source_window']
    window.update(case['held_exit'])
    prepared = trace.prepare(SampleInstrument.model_validate(held), events, seed=0)
    assert [
        a.model_dump(mode='json')['window']
        for a in prepared.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['backward_exit_windows' if reverse else 'forward_exit_windows']
    window['end_depths'] = {'bounds': -1948}
    with pytest.raises(ValueError, match='requires a terminal frame in the slice'):
        SampleInstrument.model_validate(held)


def test_empty_source_window_chokes_without_admitting_a_voice() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-empty-window.json'
    case = json.loads(fixture.read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    assert instrument.slots[2].model_dump()['source_window']['empty_policy'] == (
        'choke_only'
    )
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    prepared = trace.prepare(instrument, events, seed=0)
    assert [
        [a.tick, a.template, a.voice_id]
        for a in prepared.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['starts']
    assert [
        [a.tick, a.voice_id, a.cause, a.action]
        for a in prepared.actions
        if isinstance(a, VoiceRetirement)
    ] == case['retirements']
    assert [v.template for v in prepared.snapshots[0].voices] == case['survivors']
    assert [
        [a.tick, a.kind, a.trigger_id]
        for a in prepared.actions
        if isinstance(a, (TriggerContext, TriggerRelease)) and a.trigger_id == 'silent'
    ] == [[2, 'trigger_context', 'silent'], [3, 'trigger_release', 'silent']]


def test_sampler_onset_grids_defer_only_selected_voices() -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-onset-grid.json'
    case = json.loads(fixture.read_text())
    instrument = SampleInstrument.model_validate(case['instrument'])
    assert SampleInstrument.model_validate_json(instrument.model_dump_json()) == (
        instrument
    )
    assert 'onset_grid' not in instrument.slots[0].model_dump()
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    clock = TempoMap.model_validate(case['tempo_map'])
    rate = case['sample_rate']
    reused = [*events[1:3], events[1].model_copy(update={'tick': 7})]
    later = trace.prepare(instrument, reused, seed=0, tempo_map=clock, sample_rate=rate)
    assert [a.tick for a in later.actions if isinstance(a, trace.VoiceStart)] == [12]
    with pytest.raises(ValueError, match='require a host tempo map and sample rate'):
        trace.prepare(instrument, events, seed=0)
    prepared = trace.prepare(
        instrument, events, seed=0, tempo_map=clock, sample_rate=rate
    )
    assert [
        [a.tick, a.ordinal, a.template, a.trigger_id]
        for a in prepared.actions
        if isinstance(a, trace.VoiceStart)
    ] == case['starts']
    assert [
        [a.tick, a.ordinal, a.voice_id, a.cause]
        for a in prepared.actions
        if isinstance(a, VoiceRetirement)
    ] == case['retirements']
    tail = trace.prepare(
        instrument, events[:4], seed=0, tempo_map=clock, sample_rate=rate
    )
    assert tail.snapshots[0].tick == 12
    assert [a.tick for a in tail.actions if isinstance(a, trace.VoiceStart)] == [
        0,
        7,
        12,
    ]

    for fields, reason in [
        ({'playback': {'start_delay_seconds': '1 ms'}}, 'without start delay'),
        ({'variation': {'delay_seconds': 0.1}}, 'without start delay'),
        ({'source_window': {}}, 'controller-dependent source windows'),
        ({'trigger': 'logical_release'}, 'require note-on playback'),
        ({'onset_grid': {'period_beats': 0}}, 'greater than 0'),
        (
            {'onset_grid': {'period_beats': 1, 'offset_beats': -1}},
            'greater than or equal',
        ),
    ]:
        invalid = json.loads(fixture.read_text())['instrument']
        invalid['slots'][1].update(fields)
        with pytest.raises(ValueError, match=reason):
            SampleInstrument.model_validate(invalid)


def test_synth_mapping_matches_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/voice-eligibility.json').read_text()
    )
    voices: list[synth.SynthSource] = [
        synth.SynthVoice.model_validate(
            v | data['template_fields'] | {'oscillator': {'waveform': 'triangle'}}
        )
        for v in data['voices']
    ]
    for case in data['cases']:
        matches = synth_trace.matching_voices(
            voices, case['trigger'], case['key'], case['velocity']
        )
        assert [v.name for v in matches] == case['matches']
    first = voices[0]
    assert first.frequency_offset_hz == 1000
    assert first.minimum_hold_seconds == Fraction(1, 32000)
    assert first.chokes[0].fade_seconds == 0.125
    for overrides in data['invalid_template_overrides']:
        with pytest.raises(ValueError):
            synth.SynthVoice.model_validate(
                data['voices'][0]
                | data['template_fields']
                | {'oscillator': {'waveform': 'triangle'}}
                | overrides
            )


def test_shared_synth_sources_keep_order_and_validate_their_fields() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/synth-voice-sources.json').read_text()
    )
    adapter = TypeAdapter(synth.SynthSource)
    definitions = [vectors['template'] | v for v in vectors['sources']]
    voices = [adapter.validate_python(v) for v in definitions]
    matches = synth_trace.matching_voices(voices, 'start', 60, 1.0)
    assert [v.name for v in matches] == ['osc', 'noise', 'fm']
    first = voices[0]
    assert isinstance(first, synth.SynthVoice)
    assert first.synchronize_oscillator
    assert first.oscillator.duty_cycle == Fraction(1, 3)
    assert len(first.envelope.segments) == len(first.envelope.release) == 1
    for spec in vectors['invalid_overrides']:
        with pytest.raises(ValueError):
            adapter.validate_python(definitions[spec['voice']] | spec['data'])


def test_synth_instrument_checks_voice_context() -> None:
    vectors = json.loads(
        (
            Path(__file__).parents[1] / 'conformance/synth-instrument-context.json'
        ).read_text()
    )
    instrument = vectors['instrument']
    definition = SynthInstrument.model_validate(instrument)
    assert definition.sustain is not None
    assert definition.sustain.initially_pressed(definition.controls['pedal'])
    for overrides in vectors['invalid_instrument_overrides']:
        with pytest.raises(ValueError):
            SynthInstrument.model_validate(instrument | overrides)
    tone, pedal = instrument['voices']
    for overrides in vectors['invalid_voice_overrides']:
        with pytest.raises(ValueError):
            SynthInstrument.model_validate(
                instrument | {'voices': [tone | overrides, pedal]}
            )


def test_release_plans_match_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/voice-release.json').read_text()
    )
    triggers = [t | {'key': 60, 'velocity': 1} for t in data['triggers']]
    for case in data['cases']:
        request = ReleaseRequest.model_validate(
            {'event': case['event'], 'triggers': triggers}
        )
        assert plan_release(request) == ReleasePlan.model_validate(case['expected'])


def test_initial_sustain_matches_shared_cases() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/voice-release.json').read_text()
    )
    for case in data['initial_sustain']:
        declaration = ControlDeclaration.model_validate(case['declaration'])
        if case.get('invalid'):
            with pytest.raises(ValueError):
                Sustain.model_validate(case['sustain']).initially_pressed(declaration)
        else:
            sustain = Sustain.model_validate(case['sustain'])
            assert sustain.initially_pressed(declaration) is case['pressed']


def test_admission_applies_chokes_pools_and_global_limit_in_order() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/voice-admission.json').read_text()
    )
    batch = VoiceAdmission.model_validate(data['batch'])
    actions = plan_retirements(batch)
    assert all((a.tick, a.ordinal) == (batch.tick, batch.ordinal) for a in actions)
    assert [[a.voice_id, a.cause, a.action, a.fade_seconds] for a in actions] == data[
        'retirements'
    ]
    assert {
        a.voice_id: a.release_time_constant_seconds
        for a in actions
        if a.release_time_constant_seconds is not None
    } == data['choke_release_constants']


def test_shared_voice_declarations_validate_in_python() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/voice-admission.json').read_text()
    )
    for case in data['chokes']:
        if case.get('invalid'):
            with pytest.raises(ValueError):
                Choke.model_validate(case['input'])
        else:
            choke = Choke.model_validate(case['input'])
            assert choke.fade_seconds == case['fade_seconds']
            assert choke.release_time_constant_seconds == case.get(
                'release_time_constant_seconds'
            )
    for case in data['voice_policies']:
        pool = {'name': 'lead', 'policy': case['input']}
        if case.get('invalid'):
            with pytest.raises(ValueError):
                VoicePolicy.model_validate(case['input'])
            with pytest.raises(ValueError):
                VoicePool.model_validate(pool)
        else:
            assert (
                VoicePool.model_validate(pool).policy.model_dump(mode='json')
                == case['expected']
            )


@pytest.mark.parametrize('kind', ['sample', 'synth'])
@pytest.mark.parametrize('case', CASES['cases'], ids=lambda c: c['name'])
def test_shared_lifecycle_conformance(kind: str, case: dict[str, object]) -> None:
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = prepare(kind, case['templates'], events, case['settings'])
    actions = [
        {
            k: v
            for k, v in a.model_dump(mode='json', exclude_none=True).items()
            if k in CASES['action_fields']
        }
        for a in result.actions
    ]
    assert actions == case['actions']
    assert [v.voice_id for v in result.snapshots[-1].voices] == case['active_voice_ids']


@pytest.mark.parametrize('kind', ['sample', 'synth'])
@pytest.mark.parametrize(
    'mode,action', [('immediate', 'stop'), ('release', 'release'), ('fade', 'fade')]
)
def test_chokes_preserve_mode_and_part(kind: str, mode: str, action: str) -> None:
    choke = {'group': 'held', 'mode': mode}
    if mode == 'fade':
        choke['fade_seconds'] = 0.25
    result = prepare(
        kind,
        [
            {
                'name': 'held',
                'choke_group': 'held',
                'mapping': {
                    'lowest_key': 60,
                    'highest_key': 60,
                    'pitch_tracking': False,
                },
            },
            {
                'name': 'choker',
                'chokes': [choke],
                'mapping': {
                    'lowest_key': 61,
                    'highest_key': 61,
                    'pitch_tracking': False,
                },
            },
        ],
        [
            Trigger(tick=0, ordinal=0, part='left', trigger_id='one', key=60),
            Trigger(tick=1, ordinal=1, part='right', trigger_id='two', key=60),
            Trigger(tick=2, ordinal=2, part='left', trigger_id='three', key=61),
        ],
    )
    retirements = [a for a in result.actions if isinstance(a, VoiceRetirement)]
    assert len(retirements) == 1
    assert retirements[0].voice_id == result.actions[1].voice_id
    assert retirements[0].action == action
    assert retirements[0].fade_seconds == (0.25 if mode == 'fade' else None)
    assert any(v.part == 'right' for v in result.snapshots[0].voices)


@pytest.mark.parametrize('kind', ['sample', 'synth'])
@pytest.mark.parametrize('sustain', [False, True])
def test_release_voices_retain_the_onset_pitch(kind: str, sustain: bool) -> None:
    templates = [{'name': 'held'}]
    for trigger in ('release', 'logical_release'):
        template = {'name': trigger, 'trigger': trigger}
        if kind == 'sample':
            template['playback'] = {'mode': 'one_shot'}
        else:
            template['frequency_offset_hz'] = 5
        templates.append(template)
    events = [
        Trigger(
            tick=0,
            ordinal=0,
            part='part',
            trigger_id='note',
            key=60,
            pitch_hz=440,
            velocity=0.6,
            controls={'pedal': 0.75},
        )
    ]
    if sustain:
        events.append(
            ControlChange(
                tick=1, ordinal=1, control='pedal', value=1, scope='part', part='part'
            )
        )
    events.append(Release(tick=2, ordinal=2, part='part', trigger_id='note'))
    events.append(Release(tick=2, ordinal=3, part='part', trigger_id='note'))
    if sustain:
        events.append(
            ControlChange(
                tick=3, ordinal=3, control='pedal', value=0, scope='part', part='part'
            )
        )
    result = prepare(
        kind,
        templates,
        events,
        {'controls': {'pedal': {}}, 'sustain': {'control': 'pedal'}},
    )
    starts = [
        a for a in result.actions if a.kind == 'voice_start' and a.template != 'held'
    ]
    assert [a.pitch_hz for a in starts] == [440 if kind == 'sample' else 445] * 2
    assert [a.tick for a in starts] == [2, 3 if sustain else 2]
    contexts = [a for a in result.actions if isinstance(a, TriggerContext)]
    assert len(contexts) == 1
    assert contexts[0].controls == {'pedal': 0.75}
    assert contexts[0].velocity == 0.6
    releases = [a for a in result.actions if isinstance(a, TriggerRelease)]
    assert releases == [
        TriggerRelease(tick=2, ordinal=2, part='part', trigger_id='note')
    ]
    assert result.actions.index(releases[0]) < result.actions.index(starts[0])
    assert type(result).model_validate_json(result.model_dump_json()) == result


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_unmatched_onset_still_observes_physical_release_once(kind: str) -> None:
    result = prepare(
        kind,
        [
            {
                'name': 'voice',
                'mapping': {
                    'lowest_key': 60,
                    'highest_key': 60,
                    'pitch_tracking': False,
                },
            }
        ],
        [
            Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=61),
            Release(tick=1, ordinal=0, part='part', trigger_id='note'),
            Release(tick=2, ordinal=0, part='part', trigger_id='note'),
            Release(tick=3, ordinal=0, part='part', trigger_id='unknown'),
        ],
    )
    assert [a.kind for a in result.actions] == [
        'trigger_context',
        'trigger_release',
        'diagnostic',
    ]
    assert result.snapshots[0].triggers[0].physically_released


def test_one_shot_survives_ordinary_release() -> None:
    result = prepare(
        'sample',
        [{'name': 'shot', 'playback': {'mode': 'one_shot'}}],
        [
            Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60),
            Release(tick=1, ordinal=1, part='part', trigger_id='note'),
        ],
    )
    assert not any(isinstance(a, VoiceRetirement) for a in result.actions)
    assert len(result.snapshots[0].voices) == 1
    assert result.snapshots[0].triggers[0].logical_released


@pytest.mark.parametrize('kind', ['sample', 'synth'])
@pytest.mark.parametrize('same_key', ['release', 'replace'])
def test_same_key_policy_keeps_all_new_layers(kind: str, same_key: str) -> None:
    result = prepare(
        kind,
        [{'name': 'a'}, {'name': 'b'}],
        [
            Trigger(tick=0, ordinal=0, part='part', trigger_id='old', key=60),
            Trigger(tick=1, ordinal=1, part='part', trigger_id='new', key=60),
        ],
        {'voice_policy': {'maximum_voices': 2, 'same_key': same_key}},
    )
    assert [v.template for v in result.snapshots[0].voices] == ['a', 'b']
    assert all(v.trigger_id == 'new' for v in result.snapshots[0].voices)
    retired = [a for a in result.actions if isinstance(a, VoiceRetirement)]
    assert len(retired) == 2
    assert all(a.tick == 1 for a in retired)


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_oversized_trigger_batch_is_rejected(kind: str) -> None:
    with pytest.raises(ValueError, match='trigger batch exceeds maximum_voices'):
        prepare(
            kind,
            [{'name': 'a'}, {'name': 'b'}],
            [
                Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60),
            ],
            {'voice_policy': {'maximum_voices': 1}},
        )


def test_voice_pool_retires_only_its_oldest_voice() -> None:
    result = prepare(
        'sample',
        [
            {
                'name': 'low',
                'voice_pool': 'shared',
                'mapping': {
                    'lowest_key': 60,
                    'highest_key': 60,
                    'pitch_tracking': False,
                },
            },
            {
                'name': 'high',
                'voice_pool': 'shared',
                'mapping': {
                    'lowest_key': 62,
                    'highest_key': 62,
                    'pitch_tracking': False,
                },
            },
            {
                'name': 'other',
                'voice_pool': 'other',
                'mapping': {
                    'lowest_key': 64,
                    'highest_key': 64,
                    'pitch_tracking': False,
                },
            },
        ],
        [
            Trigger(tick=0, ordinal=0, part='part', trigger_id='one', key=60),
            Trigger(tick=1, ordinal=1, part='part', trigger_id='two', key=62),
            Trigger(tick=2, ordinal=2, part='part', trigger_id='three', key=64),
            Trigger(tick=3, ordinal=3, part='part', trigger_id='four', key=60),
        ],
        voice_pools=[
            {
                'name': 'shared',
                'policy': {'maximum_voices': 2, 'overflow': 'replace_oldest'},
            },
            {'name': 'other', 'policy': {'maximum_voices': 1}},
        ],
    )
    retired = [a for a in result.actions if isinstance(a, VoiceRetirement)]
    assert [(a.tick, a.voice_id, a.cause, a.action) for a in retired] == [
        (3, 'voice-0', 'voice_limit', 'stop')
    ]
    assert [v.voice_id for v in result.snapshots[-1].voices] == [
        'voice-1',
        'voice-2',
        'voice-3',
    ]


def test_voice_pool_rejects_unknown_reference() -> None:
    with pytest.raises(ValueError, match='unknown voice pool'):
        prepare('sample', [{'name': 'voice', 'voice_pool': 'missing'}], [])


def test_voice_pool_capacity_is_per_part() -> None:
    result = prepare(
        'sample',
        [{'name': 'voice', 'voice_pool': 'shared'}],
        [
            Trigger(tick=0, ordinal=0, part='left', trigger_id='one', key=60),
            Trigger(tick=1, ordinal=1, part='right', trigger_id='two', key=60),
        ],
        voice_pools=[{'name': 'shared', 'policy': {'maximum_voices': 1}}],
    )
    assert not any(isinstance(a, VoiceRetirement) for a in result.actions)
    assert [v.voice_id for v in result.snapshots[-1].voices] == [
        'voice-0',
        'voice-1',
    ]


def test_voice_pool_rejects_oversized_layer_batch() -> None:
    with pytest.raises(ValueError, match='trigger batch exceeds voice pool shared'):
        prepare(
            'sample',
            [
                {'name': 'left', 'voice_pool': 'shared'},
                {'name': 'right', 'voice_pool': 'shared'},
            ],
            [Trigger(tick=0, ordinal=0, part='part', trigger_id='one', key=60)],
            voice_pools=[{'name': 'shared', 'policy': {'maximum_voices': 1}}],
        )


def test_synth_preparation_rejects_unimplemented_articulations() -> None:
    with pytest.raises(ValueError, match='articulation preparation is unsupported'):
        prepare(
            'synth',
            [{'name': 'voice'}],
            [],
            {'articulations': {'ids': ['normal'], 'default': 'normal'}},
        )


@pytest.mark.parametrize(
    ('switches', 'message'),
    [
        (
            {'keys': [{'key': 24, 'articulation': 'soft', 'behavior': 'momentary'}]},
            'momentary keyswitches',
        ),
        (
            {
                'controls': [
                    {
                        'control': 'style',
                        'minimum_value': 0,
                        'maximum_value': 1,
                        'articulation': 'soft',
                    }
                ]
            },
            'control-driven articulations',
        ),
    ],
)
def test_sample_preparation_rejects_unimplemented_articulation_modes(
    switches: dict[str, object], message: str
) -> None:
    with pytest.raises(ValueError, match=message):
        prepare(
            'sample',
            [{'name': 'voice'}],
            [],
            {
                'controls': {'style': {}},
                'articulations': {'ids': ['soft'], 'default': 'soft', **switches},
            },
        )


def test_sample_keyswitch_latches_by_part_without_a_default() -> None:
    result = prepare(
        'sample',
        [
            {'name': 'soft', 'articulations': ['soft']},
            {'name': 'hard', 'articulations': ['hard']},
        ],
        [
            Trigger(tick=0, ordinal=0, part='left', trigger_id='before', key=60),
            Trigger(tick=1, ordinal=1, part='left', trigger_id='switch', key=24),
            Release(tick=2, ordinal=2, part='left', trigger_id='switch'),
            Trigger(tick=3, ordinal=3, part='left', trigger_id='after', key=60),
            Trigger(tick=4, ordinal=4, part='right', trigger_id='other', key=60),
        ],
        {
            'articulations': {
                'ids': ['soft', 'hard'],
                'keys': [
                    {'key': 24, 'articulation': 'soft'},
                    {'key': 25, 'articulation': 'hard'},
                ],
            }
        },
    )

    starts = [a for a in result.actions if isinstance(a, trace.VoiceStart)]
    assert [(a.tick, a.template) for a in starts] == [(3, 'soft')]
    assert result.snapshots[-1].selection.articulations == {'left': 'soft'}


def test_sample_controller_conditions_use_last_part_value() -> None:
    result = prepare(
        'sample',
        [
            {
                'name': 'open',
                'control_conditions': [
                    {'control': 'openness', 'minimum_value': 64 / 127}
                ],
            }
        ],
        [
            Trigger(tick=0, ordinal=0, part='left', trigger_id='before', key=60),
            ControlChange(
                tick=1,
                ordinal=1,
                part='left',
                scope='part',
                control='openness',
                value=64 / 127,
            ),
            Trigger(tick=2, ordinal=2, part='left', trigger_id='after', key=60),
            Trigger(tick=3, ordinal=3, part='right', trigger_id='other', key=60),
        ],
        {'controls': {'openness': {}}},
    )

    starts = [a for a in result.actions if isinstance(a, trace.VoiceStart)]
    assert [(a.tick, a.template) for a in starts] == [(2, 'open')]
    assert result.snapshots[-1].selection.controls == {'left': {'openness': 64 / 127}}


def test_sample_conditions_match_portable_vectors() -> None:
    case = json.loads(
        (Path(__file__).parents[1] / 'conformance/sample-conditions.json').read_text()
    )
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = prepare('sample', case['templates'], events, case['settings'])
    starts = [a for a in result.actions if isinstance(a, trace.VoiceStart)]
    assert [
        {'tick': a.tick, 'part': a.part, 'template': a.template} for a in starts
    ] == case['voice_starts']
    assert (
        result.snapshots[-1].selection.model_dump(include={'articulations', 'controls'})
        == case['selection']
    )


def test_synth_action_serialization_preserves_voice_settings() -> None:
    result = prepare(
        'synth',
        [
            {
                'name': 'voice',
                'minimum_hold_seconds': '1/4',
                'synchronize_oscillator': True,
            }
        ],
        [
            Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60),
        ],
    )
    restored = synth_trace.SynthTrace.model_validate_json(result.model_dump_json())
    assert restored == result
    assert restored.actions[1].settings.minimum_hold_seconds == 0.25
    assert restored.actions[1].settings.synchronize_oscillator


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_voice_ids_distinguish_component_boundaries_and_reused_onsets(
    kind: str,
) -> None:
    result = prepare(
        kind,
        [{'name': 'voice'}],
        [
            Trigger(tick=0, ordinal=0, part='a-b', trigger_id='c', key=60),
            Trigger(tick=1, ordinal=1, part='a', trigger_id='b-c', key=60),
            Release(tick=2, ordinal=2, part='a-b', trigger_id='c'),
            Trigger(tick=3, ordinal=3, part='a-b', trigger_id='c', key=60),
            Release(tick=4, ordinal=4, part='a-b', trigger_id='c'),
        ],
    )
    starts = [a for a in result.actions if a.kind == 'voice_start']
    assert len({a.voice_id for a in starts}) == 3
    retired = [a.voice_id for a in result.actions if isinstance(a, VoiceRetirement)]
    assert retired == [starts[0].voice_id, starts[2].voice_id]


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_active_trigger_identity_cannot_be_reused(kind: str) -> None:
    with pytest.raises(ValueError, match='trigger ID is still active'):
        prepare(
            kind,
            [{'name': 'voice'}],
            [
                Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60),
                Trigger(tick=1, ordinal=1, part='part', trigger_id='note', key=60),
            ],
        )


@pytest.mark.parametrize('kind', ['sample', 'synth'])
@pytest.mark.parametrize('control,value', [('unknown', 1), ('pedal', -1)])
def test_preparation_validates_control_changes(
    kind: str, control: str, value: float
) -> None:
    with pytest.raises(ValueError):
        prepare(
            kind,
            [{'name': 'voice'}],
            [
                ControlChange(
                    tick=0,
                    ordinal=0,
                    scope='part',
                    part='part',
                    control=control,
                    value=value,
                ),
            ],
            {'controls': {'pedal': {}}},
        )


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_snapshot_uses_processed_event_order(kind: str) -> None:
    result = prepare(
        kind,
        [{'name': 'voice'}],
        [
            Release(tick=10, ordinal=1, part='part', trigger_id='note'),
            Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60),
        ],
    )
    assert result.snapshots[0].tick == 10
    assert result.snapshots[0].ordinal == 1
    assert not result.snapshots[0].voices


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_preparation_rejects_duplicate_event_coordinates(kind: str) -> None:
    event = Trigger(tick=0, ordinal=0, part='part', trigger_id='note', key=60)
    with pytest.raises(ValueError, match='duplicate event coordinate'):
        prepare(kind, [{'name': 'voice'}], [event, event])


@pytest.mark.parametrize('kind', ['sample', 'synth'])
def test_control_context_conformance(kind: str) -> None:
    case = CONTROL_CASES['context']
    events = TypeAdapter(list[PerformanceEvent]).validate_python(case['events'])
    result = prepare(kind, case['templates'], events, case['settings'])
    releases = [
        a.model_dump(mode='json')
        for a in result.actions
        if isinstance(a, TriggerRelease)
    ]
    assert releases == case['trigger_releases']
    actions = [a for a in result.actions if not isinstance(a, TriggerRelease)]
    assert len(actions) == len(case['actions'])
    for action, expected in zip(actions, case['actions'], strict=True):
        actual = action.model_dump(mode='json')
        assert {k: actual[k] for k in expected} == expected
    assert type(result).model_validate_json(result.model_dump_json()) == result


def test_synth_pitch_applies_offset_and_routed_tuning_once() -> None:
    case = CONTROL_CASES['pitch']['synth']
    target = {'name': 'processing', 'parameter': 'tuning_cents'}
    result = prepare(
        'synth',
        [
            {
                'name': 'voice',
                'frequency_offset_hz': case['offset_hz'],
                'processing': {'tuning_cents': case['static_cents']},
                'modulation': {
                    'parameters': [
                        {
                            'target': target,
                            'unit': 'cents',
                            'scope': 'voice',
                            'minimum': -2400,
                            'maximum': 2400,
                            'default': case['static_cents'],
                        }
                    ],
                    'sources': [
                        {'name': 'bend', 'scope': 'trigger', 'minimum': 0, 'maximum': 1}
                    ],
                    'routes': [
                        {
                            'name': 'bend',
                            'source': 'bend',
                            'target': target,
                            'operation': 'add',
                            'unit': 'cents',
                            'points': [
                                {'input': 0, 'amount': 0},
                                {'input': 1, 'amount': case['route_maximum_cents']},
                            ],
                        }
                    ],
                },
                'bindings': [
                    {
                        'name': 'bend',
                        'kind': 'control',
                        'control': 'bend',
                        'smoothing': '0',
                    }
                ],
            }
        ],
        [
            Trigger(
                tick=0,
                ordinal=0,
                part='main',
                trigger_id='note',
                key=60,
                pitch_hz=case['onset_hz'],
                controls={'bend': case['source_value']},
            )
        ],
        {'controls': {'bend': {}}},
    )
    context, voice = result.actions
    assert isinstance(voice, synth_trace.VoiceStart)
    assert voice.pitch_hz == case['prepared_hz']
    values = modulation.evaluate(
        voice.settings.modulation,
        {'bend': modulation.SourceValue(value=context.controls['bend'])},
    )
    assert values[0].value == case['resolved_cents']
    assert synth.frequency(voice.pitch_hz, values[0].value) == pytest.approx(
        case['frequency_hz'], abs=CONTROL_CASES['absolute_tolerance'], rel=0
    )


def prepare(
    kind: str,
    templates: list[dict[str, object]],
    events: list[PerformanceEvent],
    settings: dict[str, object] | None = None,
    voice_pools: list[dict[str, object]] | None = None,
) -> trace.SampleTrace | synth_trace.SynthTrace:
    values = [
        {
            'mapping': {'lowest_key': 0, 'highest_key': 127, 'pitch_tracking': False},
            'channels': [{'input': 'mono', 'output': 'mono', 'gain': 1}],
            **v,
        }
        for v in templates
    ]
    if kind == 'synth':
        instrument = SynthInstrument.model_validate(
            {
                **(settings or {}),
                'voices': [{'oscillator': {}, **v} for v in values],
            }
        )
        return synth_trace.prepare(instrument, events, seed=42)
    instrument = SampleInstrument.model_validate(
        {
            'settings': settings or {},
            'voice_pools': voice_pools or [],
            'slices': [{'name': 'sample', 'asset': 'sample', 'end_frame': 48000}],
            'slots': [{'slice': 'sample', **v} for v in values],
        }
    )
    return trace.prepare(instrument, events, seed=42)


CONTROL_CASES = json.loads(
    (Path(__file__).parents[1] / 'conformance/control-evolution.json').read_text()
)
