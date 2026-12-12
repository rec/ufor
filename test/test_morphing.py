import json
from copy import deepcopy
from pathlib import Path
from sys import float_info

import pytest
from pydantic import ValidationError

from ufor.morphing import Morph

CASES = json.loads(Path('conformance/morphing.json').read_text())


def test_missing_target_identifies_the_scene() -> None:
    data = deepcopy(CASES['pedal'])
    del data['scenes'][1]['level']
    with pytest.raises(ValidationError, match='Scene B: missing.*level'):
        Morph.model_validate(data)


def test_pedal_reversal_uses_saved_values() -> None:
    pedal = Morph.model_validate_json(json.dumps(CASES['pedal']))
    assert Morph.model_validate_json(pedal.model_dump_json()) == pedal
    for x in [0, 0.5, 1, 0.75, 0.5, 0.25, 0] * 10:
        assert pedal.values(x) == {'brightness': x, 'level': -12 * x}


def test_xy_corners_and_edges_reproduce_two_scene_moves() -> None:
    pad = Morph.model_validate(CASES['pad'])
    assert pad.values(0.5, 0) == pytest.approx(CASES['midpoint'])
    assert pad.values(0.5, 0.5)['cutoff'] == pytest.approx(800 * 2**0.5)
    for i, scene in enumerate(pad.scenes):
        assert pad.values(i % 2, i // 2) == scene
    for i, j in [(0, 1), (2, 3), (0, 2), (1, 3)]:
        pair = Morph(
            owner=pad.owner,
            control=pad.control,
            targets=pad.targets,
            scenes=[pad.scenes[i], pad.scenes[j]],
        )
        for t in (0, 0.1, 0.7, 1):
            xy = (t, i // 2) if j == i + 1 else (i, t)
            assert pad.values(*xy) == pair.values(t)


def test_log_frequency_handles_extreme_endpoints() -> None:
    data = deepcopy(CASES['pad'])
    data['scenes'][0]['cutoff'] = float_info.min
    data['scenes'][1]['cutoff'] = float_info.max
    pad = Morph.model_validate(data)
    assert pad.values(0, 0)['cutoff'] == float_info.min
    assert pad.values(1, 0)['cutoff'] == float_info.max
    assert pad.values(0.5, 0)['cutoff'] == pytest.approx(2)


@pytest.mark.parametrize('position', [-0.1, 1.1, True, float('nan'), float('inf')])
def test_axes_require_normalized_finite_positions(position: float) -> None:
    with pytest.raises(ValueError):
        Morph.model_validate(CASES['pedal']).values(position)
    with pytest.raises(ValueError):
        Morph.model_validate(CASES['pad']).values(0, position)


def test_axis_count_matches_scene_count_and_position() -> None:
    with pytest.raises(ValueError):
        Morph.model_validate(CASES['pedal']).values(0, 0)
    with pytest.raises(ValueError):
        Morph.model_validate(CASES['pad']).values(0)
    for axis in (None, 'x'):
        with pytest.raises(ValidationError):
            Morph.model_validate(CASES['pad'] | {'y_control': axis})


@pytest.mark.parametrize(
    ('field', 'value'),
    [
        ('cutoff', 0),
        ('cutoff', -1),
        ('pitch', float('inf')),
        ('level', float('-inf')),
        ('pan', -1.1),
        ('color', 1.1),
        ('fade', -0.1),
        ('fade', False),
        ('unknown', 1),
    ],
)
def test_invalid_endpoint(field: str, value: float) -> None:
    data = deepcopy(CASES['pad'])
    data['scenes'][3][field] = value
    with pytest.raises(ValidationError):
        Morph.model_validate(data)


@pytest.mark.parametrize(
    ('index', 'changes'),
    [
        (0, {'rule': 'mute'}),
        (1, {'rule': 'log'}),
        (2, {'rule': 'linear'}),
        (3, {'control': 'x'}),
        (4, {'unit': 'hz'}),
        (5, {'name': 'pan'}),
        (5, {'control': 'color', 'scope': 'trigger'}),
        (1, {'processor': 'trim', 'parameter': 'gain_db'}),
    ],
)
def test_incompatible_or_conflicting_target(
    index: int, changes: dict[str, str]
) -> None:
    data = deepcopy(CASES['pad'])
    data['targets'][index].update(changes)
    with pytest.raises(ValidationError):
        Morph.model_validate(data)
