import json
from pathlib import Path

import pytest

from ufor import journal
from ufor.observations import PlaybackObservation, validate_order
from ufor.time import Timebase


def test_elapsed_time_advances_while_playback_holds() -> None:
    data = json.loads(Path('conformance/observations.json').read_text())
    clock = Timebase.model_validate(data['timebase'])
    events = [PlaybackObservation.model_validate(e) for e in data['observations']]
    validate_order(events, 'slide')
    pause, resume = events
    assert pause.playback_tick == resume.playback_tick
    assert resume.elapsed(clock) - pause.elapsed(clock) == 5
    with pytest.raises(ValueError, match='ordered'):
        validate_order([resume, pause], 'slide')
    with pytest.raises(ValueError, match='duplicate'):
        validate_order([pause, pause], 'slide')


def test_capture_identity_and_stored_quantity() -> None:
    data = json.loads(Path('conformance/observations.json').read_text())['journal']
    stream = journal.audio_stream_id(data['source'], data['track'])
    assert stream == data['stream_id']
    assert journal.audio_stream_parts(stream) == ('Mic:1', 'L/R')
    assert (
        journal.stored_count(
            data['version'], data['quantity_count'], data['frame_count']
        )
        == 480000
    )
    with pytest.raises(ValueError, match='quantity'):
        journal.stored_count(4, None, 173280000)
    assert journal.stored_count(3, None, 480000) == 480000


def test_discard_and_finish_close_only_the_matching_stream() -> None:
    opened: dict[tuple[str, str], int] = {}
    journal.apply_file_event(opened, 'file_started', 'a', 'take', 1)
    journal.apply_file_event(opened, 'file_started', 'b', 'take', 2)
    journal.apply_file_event(opened, 'file_discarded', 'a', 'take', 3)
    assert journal.apply_file_event(opened, 'file_finished', 'a', 'take', 4) is None
    assert journal.apply_file_event(opened, 'file_finished', 'b', 'take', 5) == 2
    assert not opened


def test_only_known_journals_allow_legacy_lengths() -> None:
    assert journal.journal_format('header', 3) == 'legacy'
    assert journal.journal_format('import', None) == 'legacy'
    assert journal.journal_format('header', None) == 'unsupported'
    assert journal.stored_count(None, None, 123) == 123
    for version in (4, 5):
        assert journal.journal_format('header', version) == 'current'
        with pytest.raises(ValueError, match='quantity'):
            journal.stored_count(version, None, 123)


@pytest.mark.parametrize('version', [1, 2, 6, True, 4.0, '5'])
def test_unsupported_journals_do_not_inherit_length_rules(version: object) -> None:
    for kind in ('header', 'import'):
        assert journal.journal_format(kind, version) == 'unsupported'
    for quantity in (None, 42):
        with pytest.raises(ValueError, match='Unsupported journal version'):
            journal.stored_count(version, quantity, 123)
