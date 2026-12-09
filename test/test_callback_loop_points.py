import json
from pathlib import Path

import pytest

from ufor.samples.enums import Direction
from ufor.samples.instrument import SampleInstrument, SampleSlot


@pytest.mark.parametrize('direction', [Direction.forward, Direction.backward])
def test_callback_loop_points_resolve_in_playback_order(direction: Direction) -> None:
    fixture = Path(__file__).parents[1] / 'conformance/sample-callback-loop-points.json'
    case = json.loads(fixture.read_text())
    raw = case['instrument']
    if direction == Direction.backward:
        raw['slices'] = [case['backward_slice']]
        raw['slots'][0]['playback'] = {'direction': 'backward'}
    instrument = SampleInstrument.model_validate(raw)
    (slot,) = instrument.slots
    (source,) = instrument.slices
    assert isinstance(slot, SampleSlot)
    assert slot.loop_point_controls is not None
    for callback in case['callbacks']:
        points = slot.loop_point_controls.resolve(
            source, direction, case['asset_frames'], callback['controls']
        )
        assert [points.start_frame, points.end_frame, points.pre_entry_fade_frames] == (
            callback[direction]
        )

    raw['slots'][0]['source_window'] = case['onset_window']
    assert SampleInstrument.model_validate(raw).slots[0].source_window is not None
    raw['slots'][0]['source_window']['loop_policy'] = 'capture_containing_loop'
    with pytest.raises(ValueError, match='an unchanged end'):
        SampleInstrument.model_validate(raw)
    authored_mode = raw['slices'][0]['loop']['mode']
    raw['slices'][0]['loop']['mode'] = 'until_release'
    raw['slots'][0]['source_window']['loop_exit_release_time_constant_seconds'] = 0.001
    assert SampleInstrument.model_validate(raw).slots[0].source_window is not None
    raw['slices'][0]['loop']['mode'] = authored_mode
    del raw['slots'][0]['source_window']
    raw['settings']['controls']['start'] = {'polarity': 'bipolar'}
    with pytest.raises(ValueError, match='requires? a declared unipolar control'):
        SampleInstrument.model_validate(raw)
