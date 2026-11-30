import json
from fractions import Fraction
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.envelfo import Envelope
from ufor.envelope import Curve, curve_at, segment_progress
from ufor.segments import Segment


def test_shared_envelope_curves() -> None:
    source = Path(__file__).parents[1] / 'conformance' / 'envelope-curves.json'
    with source.open() as stream:
        cases = json.load(stream)['cases']
    for case in cases:
        curve = Curve.model_validate(case['curve'])
        for query in case['queries']:
            assert curve_at(curve, Fraction(query['at'])) == pytest.approx(
                query['value'], rel=0, abs=1e-14
            ), case['name']


def test_curve_rejects_an_infinite_initial_level() -> None:
    with pytest.raises(ValidationError, match='initial'):
        Curve.model_validate(
            {'initial': float('inf'), 'segments': [{'duration': 1, 'to': 0}]}
        )


@pytest.mark.parametrize(
    'overrides',
    [
        {'progress_table': [0]},
        {'progress_table': [0] * 128 + [1]},
        {'progress_table': [0.1, 1]},
        {'progress_table': [0, 0.9]},
        {'progress_table': [0, 0.6, 0.5, 1]},
        {'progress_table': [0, float('nan'), 1]},
        {'progress_table': [0, True, 1]},
        {'progress_table': [0, 1], 'curve': 2},
    ],
)
def test_segment_rejects_invalid_sampled_progress(overrides: dict[str, object]) -> None:
    with pytest.raises(ValidationError):
        Segment.model_validate({'duration': '1 s', 'to': 1} | overrides)


def test_sampled_progress_uses_preparation_budget_and_leaves_legacy_wire_intact() -> (
    None
):
    knots = [i / 127 for i in range(128)]
    staged = {'duration': '1 s', 'to': 1, 'progress_table': knots}
    document = {'segments': [staged]}
    parsed = Envelope.model_validate(
        document, context={'portable': True, 'max_records': 130}
    )
    segment = parsed.segments[0]
    assert isinstance(segment, Segment)
    assert segment_progress(0, segment) == 0
    assert segment_progress(1, segment) == 1
    assert Segment.model_validate_json(segment.model_dump_json()) == segment
    with pytest.raises(ValidationError, match='exceeds 129 records'):
        Envelope.model_validate(
            document, context={'portable': True, 'max_records': 129}
        )
    legacy = Segment.model_validate({'duration': '1 s', 'to': 1, 'curve': -2})
    assert 'progress_table' not in legacy.model_dump(mode='json')
