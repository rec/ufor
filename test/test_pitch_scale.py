import pytest
from pydantic import ValidationError

from ufor.arpeggiator import Arpeggiator, ScaleMapping, ScaleTransform
from ufor.scale import Scale


@pytest.mark.parametrize('scale', [Scale(intervals=[0]), Scale(notes='C###')])
def test_empty_scale_lookup_reports_no_playable_positions(scale: Scale) -> None:
    with pytest.raises(ValueError, match='no playable'):
        scale.to_name(0)
    with pytest.raises(ValueError, match='no playable'):
        scale.tuning_number(0)
    with pytest.raises(ValueError, match='no playable'):
        scale.to_number('C0')


def test_scale_bounds_are_checked_after_interval_edits() -> None:
    scale = Scale(begin='C', end='C', intervals=[10000], accidentals='none')
    assert scale.note_count == 10000
    scale.intervals[0] += 1
    with pytest.raises(ValueError, match='positions'):
        scale.to_name(0)


def test_scale_transform_reuses_generalized_scale() -> None:
    transform = ScaleTransform(definition=Scale(notes='CDEFGAB'))
    assert transform.definition.note_numbers == (0, 2, 4, 5, 7, 9, 11)
    assert transform.mapping == ScaleMapping.nearest
    assert transform.degrees == 0
    assert ScaleTransform.model_validate_json(transform.model_dump_json()) == transform


@pytest.mark.parametrize(
    'fields',
    [
        {'definition': {'intervals': [0]}},
        {'degrees': True},
        {'degrees': 2**63},
        {'mapping': 'preserve'},
        {'root': 0, 'intervals': [0, 2, 4]},
    ],
)
def test_scale_transform_rejects_invalid_or_old_definitions(
    fields: dict[str, object],
) -> None:
    with pytest.raises(ValidationError):
        ScaleTransform.model_validate({'definition': {}, **fields})


@pytest.mark.parametrize(
    'source',
    [
        {'frequencies': ['440']},
        {'ratios': ['1']},
        {'intervals': ['3/2'], 'repeat': False},
    ],
)
def test_finite_tunings_reject_period_transforms(source: dict[str, object]) -> None:
    settings = {
        'rhythm': {'kind': 'grid', 'step': '1 beat'},
        'tuning': {'source': source},
        'bend_range': 2,
    }
    assert Arpeggiator.model_validate(settings).tuning is not None
    for transform in [
        {'inversion': 1},
        {'voicing': [1]},
        {'octaves': {'offsets': [1]}},
        {'transposition': {'boundary': 'fold'}},
    ]:
        with pytest.raises(ValidationError, match='finite tunings'):
            Arpeggiator.model_validate({**settings, **transform})


def test_tuning_requires_explicit_bend_range() -> None:
    with pytest.raises(ValidationError, match='bend_range'):
        Arpeggiator.model_validate(
            {
                'rhythm': {'kind': 'grid', 'step': '1 beat'},
                'tuning': {'source': {}},
            }
        )


def test_register_policy_overrides_unused_legacy_folding_for_finite_tuning() -> None:
    arp = Arpeggiator.model_validate(
        {
            'rhythm': {'kind': 'grid', 'step': '1 beat'},
            'tuning': {'source': {'frequencies': ['440']}},
            'bend_range': 2,
            'transposition': {'boundary': 'fold'},
            'register_limits': {'boundary': 'drop'},
        }
    )
    assert arp.register_limits is not None
