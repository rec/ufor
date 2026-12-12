"""Transport boundaries, ownership, and inert raw capture."""

from json import loads
from pathlib import Path

import pytest

from ufor.events import ControlChange, KeyPressure, MidiEvent, Release, Trigger
from ufor.playback import SequenceSelection, plan_playback, state_at
from ufor.sequence import EventSequence
from ufor.time import TickRange


def test_portable_identifier_limit_counts_characters() -> None:
    data = {'name': 'é' * 4096, 'interval': {'start': 0, 'end': 1}}
    SequenceSelection.model_validate(data, context={'portable': True})
    data['name'] = 'é' * 4097
    SequenceSelection.model_validate(data)
    with pytest.raises(ValueError, match='4096'):
        SequenceSelection.model_validate(data, context={'portable': True})


def sequence() -> EventSequence:
    return EventSequence(
        timebase='clock',
        end=12,
        events=[
            ControlChange(
                tick=0, ordinal=0, scope='part', part='piano', control='gain', value=0.5
            ),
            Trigger(
                tick=1, ordinal=1, part='piano', trigger_id='a', key=60, velocity=0
            ),
            ControlChange(
                tick=2,
                ordinal=2,
                scope='trigger',
                part='piano',
                trigger_id='a',
                control='bend',
                value=0.2,
            ),
            Trigger(tick=4, ordinal=3, part='piano', trigger_id='b', key=60),
            MidiEvent(tick=5, ordinal=4, data=[0x90, 60, 127]),
            Release(tick=6, ordinal=5, part='piano', trigger_id='a'),
            Release(tick=9, ordinal=6, part='piano', trigger_id='b'),
        ],
    )


def test_seek_reconstructs_state_strictly_before_boundary() -> None:
    assert len(state_at(sequence(), 4).triggers) == 1
    assert len(state_at(sequence(), 5).triggers) == 2
    assert len(state_at(sequence(), 7).controls) == 1
    assert state_at(sequence(), 12).triggers == []


def test_loop_closes_each_owned_note_and_preserves_raw_capture() -> None:
    source = sequence()
    loops = plan_playback(
        source,
        SequenceSelection(
            name='phrase', interval=TickRange(start=4, end=9), repetitions=2
        ),
    )
    first, second = loops
    assert [e.kind for e in first.events] == [
        'trigger',
        'control_change',
        'trigger',
        'release',
    ]
    assert first.events[0].velocity == 0
    assert first.controls[0].value == 0.5
    assert first.cleanup[0].tick == second.start == 5
    assert first.cleanup[0].trigger_id != second.cleanup[0].trigger_id
    assert first.events[-1].trigger_id == first.events[0].trigger_id
    assert first.cleanup[0].trigger_id == first.events[2].trigger_id
    assert first.captured[0].data == [0x90, 60, 127]
    assert source.events[4].tick == 5


def test_seek_reconstructs_key_pressure_and_replays_subsequent_changes() -> None:
    source = EventSequence(
        timebase='clock',
        end=6,
        events=[
            KeyPressure(tick=0, ordinal=0, part='piano', key=60, value=0.2),
            KeyPressure(tick=1, ordinal=1, part='piano', key=60, value=0.6),
            Trigger(tick=2, ordinal=2, part='piano', trigger_id='a', key=60),
            KeyPressure(tick=3, ordinal=3, part='piano', key=60, value=0.9),
        ],
    )
    loop = next(
        plan_playback(
            source, SequenceSelection(name='phrase', interval=TickRange(start=2, end=6))
        )
    )
    assert loop.controls == [
        KeyPressure(tick=0, ordinal=0, part='piano', key=60, value=0.6)
    ]
    assert loop.events[1] == KeyPressure(
        tick=1, ordinal=1, part='piano', key=60, value=0.9
    )


def test_omit_active_drops_only_that_notes_controls_and_release() -> None:
    loop = plan_playback(
        sequence(),
        SequenceSelection(
            name='phrase',
            interval=TickRange(start=4, end=9),
            active_notes='omit_active',
        ),
    )
    loop = next(loop)
    assert len(loop.events) == 1
    assert loop.events[0].trigger_id.endswith('-b')
    assert len(loop.cleanup) == 1


def test_note_at_end_is_excluded_and_release_at_start_is_ordered_after_retrigger() -> (
    None
):
    loop = plan_playback(
        sequence(), SequenceSelection(name='phrase', interval=TickRange(start=6, end=9))
    )
    loop = next(loop)
    assert [e.kind for e in loop.events] == [
        'trigger',
        'trigger',
        'control_change',
        'release',
    ]
    assert len(loop.cleanup) == 1
    assert all(e.tick == 0 for e in loop.events)


@pytest.mark.parametrize(
    'event',
    [
        Trigger(tick=3, ordinal=3, part='piano', trigger_id='a', key=61),
        Release(tick=3, ordinal=3, part='piano', trigger_id='missing'),
        ControlChange(
            tick=3,
            ordinal=3,
            scope='trigger',
            part='piano',
            trigger_id='missing',
            control='bend',
            value=0,
        ),
    ],
)
def test_invalid_note_ownership_is_rejected(
    event: Trigger | Release | ControlChange,
) -> None:
    source = EventSequence(
        timebase='clock', end=5, events=[*sequence().events[:3], event]
    )
    with pytest.raises(ValueError):
        plan_playback(
            source, SequenceSelection(name='bad', interval=TickRange(start=0, end=5))
        )


def test_empty_sequence_and_invalid_selection() -> None:
    source = EventSequence(timebase='clock', start=-10, end=10)
    loop = plan_playback(
        source, SequenceSelection(name='silence', interval=TickRange(start=-5, end=5))
    )
    loop = next(loop)
    assert loop.events == loop.controls == loop.cleanup == loop.captured == []
    with pytest.raises(ValueError):
        plan_playback(
            source, SequenceSelection(name='bad', interval=TickRange(start=-11, end=5))
        )
    with pytest.raises(ValueError):
        state_at(source, True)


def test_portable_loop_example() -> None:
    case = loads(Path('conformance/sequence-playback.json').read_text())
    loops = plan_playback(
        EventSequence.model_validate(case['sequence']),
        SequenceSelection.model_validate(case['selection']),
    )
    assert [
        dict(
            start=x.start,
            end=x.end,
            trigger_id=x.events[0].trigger_id,
            trigger_tick=x.events[0].tick,
            release_tick=x.cleanup[0].tick,
        )
        for x in loops
    ] == case['expected']


def test_shared_playback_destination_bounds() -> None:
    case = loads(Path('conformance/sequence-playback.json').read_text())[
        'destination_bounds'
    ]
    source = EventSequence.model_validate(case['sequence'])
    selection = SequenceSelection.model_validate(case['selection'])
    assert list(plan_playback(source, selection))[-1].end == case['final_end']
    overflow = SequenceSelection.model_validate(
        case['selection'] | {'repetitions': case['overflow_repetitions']}
    )
    with pytest.raises(ValueError, match='signed 64-bit ticks'):
        plan_playback(source, overflow)


@pytest.mark.parametrize('mode', ['retrigger_active', 'omit_active'])
def test_shared_playback_preserves_control_order_and_capture(mode: str) -> None:
    case = loads(Path('conformance/sequence-playback.json').read_text())['mixed']
    selection = SequenceSelection.model_validate(
        case['selection'] | {'active_notes': mode}
    )
    source = EventSequence.model_validate(case['sequence'])
    plan = next(plan_playback(source, selection)).model_dump(mode='json')
    fields = {
        'controls': ('ordinal', 'control', 'value'),
        'events': ('kind', 'tick', 'ordinal', 'part', 'trigger_id'),
        'captured': ('kind', 'tick', 'ordinal'),
        'cleanup': ('part', 'trigger_id', 'ordinal'),
    }
    assert {k: [[e[f] for f in v] for e in plan[k]] for k, v in fields.items()} == case[
        mode
    ]


def test_reused_ids_and_independent_parts_keep_distinct_ownership() -> None:
    source = EventSequence(
        timebase='clock',
        end=5,
        events=[
            Trigger(tick=0, ordinal=0, part='left', trigger_id='a', key=60),
            Trigger(tick=0, ordinal=1, part='right', trigger_id='a', key=60),
            Release(tick=1, ordinal=2, part='left', trigger_id='a'),
            Trigger(tick=2, ordinal=3, part='left', trigger_id='a', key=60),
        ],
    )
    loop = plan_playback(
        source, SequenceSelection(name='both', interval=TickRange(start=0, end=5))
    )
    loop = next(loop)
    assert len(loop.events) == 4
    assert {e.part for e in loop.cleanup} == {'left', 'right'}


def test_control_snapshot_does_not_carry_later_changes_into_next_loop() -> None:
    source = EventSequence(
        timebase='clock',
        end=5,
        events=[
            ControlChange(
                tick=2, ordinal=0, scope='instrument', control='gain', value=0.7
            ),
        ],
    )
    loops = plan_playback(
        source,
        SequenceSelection(
            name='reset', interval=TickRange(start=0, end=5), repetitions=2
        ),
    )
    first, second = loops
    assert first.controls == second.controls == []
    assert first.events[0].tick == 2
    assert second.events[0].tick == 7


def test_last_iteration_id_length_is_checked_before_playback() -> None:
    source = EventSequence(
        timebase='clock',
        end=2,
        events=[Trigger(tick=0, ordinal=0, part='p', trigger_id='é' * 4085, key=60)],
    )
    selection = SequenceSelection(
        name='a', interval=TickRange(start=1, end=2), repetitions=10
    )
    assert len(list(plan_playback(source, selection))) == 10
    longer = selection.model_copy(update={'repetitions': 11})
    with pytest.raises(ValueError, match='4096'):
        plan_playback(source, longer)
    omitted = longer.model_copy(update={'active_notes': 'omit_active'})
    assert not next(plan_playback(source, omitted)).events


def test_large_repetition_count_is_lazy() -> None:
    loops = plan_playback(
        EventSequence(timebase='clock', end=1),
        SequenceSelection(
            name='long', interval=TickRange(start=0, end=1), repetitions=10**9
        ),
    )

    assert next(loops).iteration == 0
    assert next(loops).iteration == 1
