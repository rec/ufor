import json
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.automation import AutomationScore, evaluate
from ufor.codec import parse_score, score_schema, score_toml

ROOT = Path(__file__).resolve().parents[1]


def example(name: str) -> AutomationScore:
    score = parse_score((ROOT / 'examples' / 'automation' / f'{name}.toml').read_text())
    assert isinstance(score, AutomationScore)
    return score


@pytest.mark.parametrize(
    'case', json.loads((ROOT / 'conformance' / 'automation.json').read_text())['cases']
)
def test_portable_cases(case: dict[str, object]) -> None:
    score = example(str(case['example']))
    actual = evaluate(score, case['tick'], case.get('override'))
    if isinstance(case['expected'], bool):
        assert actual is case['expected']
    else:
        assert actual == pytest.approx(case['expected'])


@pytest.mark.parametrize('name', ['gain', 'frequency', 'gate'])
def test_edit_and_round_trip(name: str) -> None:
    data = example(name).model_dump()
    data['title'] = 'Edited'
    data['body']['curves'][0]['at'] = 500
    edited = AutomationScore.model_validate(data)
    assert parse_score(score_toml(edited)) == edited


def test_automation_duration_is_a_native_tick_count_on_the_wire() -> None:
    score = example('gain')
    text = score_toml(score)
    assert 'duration = 2000' in text
    assert 'duration = "2000 s"' not in text
    assert parse_score(text) == score


@pytest.mark.parametrize('duration', ['2000 s', 1.5, True])
def test_automation_rejects_noninteger_tick_durations(duration: object) -> None:
    data = example('gain').model_dump()
    data['body']['curves'][0]['segments'][0]['duration'] = duration
    with pytest.raises(ValidationError):
        AutomationScore.model_validate(data)


def test_schema_includes_automation() -> None:
    assert 'automation' in score_schema()['discriminator']['mapping']


@pytest.mark.parametrize(
    ('name', 'field', 'value'),
    [
        ('gain', 'unit', 'hz'),
        ('frequency', 'unit', 'ratio'),
        ('gate', 'unit', 'volts'),
        ('gate', 'default', 1),
        ('gain', 'default', True),
        ('gain', 'default', -1),
        ('frequency', 'default', 0),
        ('frequency', 'default', float('inf')),
    ],
)
def test_reject_incompatible_defaults_and_units(
    name: str, field: str, value: object
) -> None:
    data = example(name).model_dump()
    data['body'][field] = value
    with pytest.raises(ValidationError):
        AutomationScore.model_validate(data)


@pytest.mark.parametrize(
    ('name', 'field', 'value'),
    [
        ('gate', 'interpolation', 'linear'),
        ('gate', 'operation', 'multiply'),
        ('frequency', 'unit', 'ratio'),
        ('gain', 'at', True),
        ('gain', 'initial', False),
        ('gate', 'initial', 1),
    ],
)
def test_reject_invalid_curves(name: str, field: str, value: object) -> None:
    data = example(name).model_dump()
    data['body']['curves'][0][field] = value
    with pytest.raises(ValidationError):
        AutomationScore.model_validate(data)


def test_competing_direct_writers_are_rejected() -> None:
    data = example('gain').model_dump()
    data['body']['curves'].append(data['body']['curves'][0] | {'name': 'other'})
    with pytest.raises(ValidationError, match='competing direct writers'):
        AutomationScore.model_validate(data)


def test_explicit_combination_uses_base_then_add_then_multiply() -> None:
    data = example('frequency').model_dump()
    data['body']['curves'] += [
        {
            'name': 'transpose',
            'unit': 'ratio',
            'operation': 'multiply',
            'at': 2000,
            'initial': 2,
        },
        {
            'name': 'offset',
            'unit': 'hz',
            'operation': 'add',
            'at': 2000,
            'initial': -10,
        },
    ]
    score = AutomationScore.model_validate(data)
    assert evaluate(score, 0) == 220
    assert evaluate(score, 1000) == 440
    assert evaluate(score, 2000) == 1300
    data['body']['curves'].reverse()
    assert evaluate(AutomationScore.model_validate(data), 2000) == 1300


def test_combined_values_cannot_leave_quantity_domain() -> None:
    data = example('frequency').model_dump()
    data['body']['curves'] = [
        {
            'name': 'offset',
            'unit': 'hz',
            'operation': 'add',
            'at': 0,
            'initial': -220,
        }
    ]
    with pytest.raises(ValueError, match='positive'):
        evaluate(AutomationScore.model_validate(data), 0)


def test_override_is_validated_even_when_a_curve_replaces_it() -> None:
    with pytest.raises(ValueError, match='nonnegative'):
        evaluate(example('gain'), 2000, -1)


def test_large_native_ticks_keep_exact_interpolation_positions() -> None:
    data = example('gain').model_dump()
    data['body']['curves'][0].update(
        at=10**18, initial=0, segments=[{'duration': 2, 'to': 1}]
    )
    assert evaluate(AutomationScore.model_validate(data), 10**18 + 1) == 0.5


@pytest.mark.parametrize(
    ('quantity', 'unit', 'target'),
    [
        ('pan', 'normalized', {'kind': 'pan', 'name': 'bass'}),
        (
            'effect',
            'db',
            {
                'kind': 'effect',
                'name': 'bass',
                'processor': 'duck',
                'parameter': 'threshold_db',
            },
        ),
    ],
)
def test_mixer_controls_round_trip(
    quantity: str, unit: str, target: dict[str, str]
) -> None:
    data = example('gain').model_dump()
    data['outputs'][0]['stream'].update(quantity=quantity, unit=unit)
    data['body'].update(
        target=target,
        quantity=quantity,
        unit=unit,
        default=0,
        curves=[
            dict(
                name='move',
                unit=unit,
                at=0,
                initial=-1,
                segments=[dict(duration=4, to=1)],
            )
        ],
    )
    score = AutomationScore.model_validate(data)
    assert evaluate(score, 1) == -0.5
    assert parse_score(score_toml(score)) == score


def test_equal_power_gain_curve_and_arrangement_target_round_trip() -> None:
    data = example('gain').model_dump()
    data['body']['target'] = {
        'kind': 'route',
        'name': 'left',
        'destination': 'master',
    }
    data['body']['curves'][0]['interpolation'] = 'equal_power'
    data['body']['curves'][0].update(
        at=0, initial=0, segments=[{'duration': 4, 'to': 1}]
    )
    score = AutomationScore.model_validate(data)
    assert evaluate(score, 2) == pytest.approx(2**-0.5)
    assert parse_score(score_toml(score)) == score


@pytest.mark.parametrize(
    'case',
    json.loads((ROOT / 'conformance' / 'automation.json').read_text())['equal_power'],
)
def test_equal_power_preserves_finite_gains(case: dict[str, float | int]) -> None:
    data = example('gain').model_dump()
    data['body']['curves'][0].update(
        interpolation='equal_power',
        at=0,
        initial=case['start'],
        segments=[{'duration': case['duration'], 'to': case['end']}],
    )
    score = AutomationScore.model_validate(data)
    assert evaluate(score, int(case['tick'])) == pytest.approx(
        case['expected'], rel=1e-14, abs=0
    )


@pytest.mark.parametrize(
    'target',
    [
        {'kind': 'route', 'name': 'left'},
        {'kind': 'bus', 'name': 'master', 'destination': 'other'},
    ],
)
def test_arrangement_gain_target_requires_its_exact_address(
    target: dict[str, object],
) -> None:
    data = example('gain').model_dump()
    data['body']['target'] = target
    with pytest.raises(ValidationError):
        AutomationScore.model_validate(data)
