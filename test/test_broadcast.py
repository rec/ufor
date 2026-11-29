import json
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.broadcast import BroadcastScore, provisional_sections


def test_planned_and_aired_programme_keep_live_decisions() -> None:
    data = json.loads(
        (Path(__file__).parents[1] / 'conformance/broadcast.json').read_text()
    )
    score = BroadcastScore.model_validate(data, context={'portable': True})
    assert score.body.sources[2].relay_buffer == 4
    assert score.body.sections[3].start.earliest == 60
    assert score.body.aired is not None
    assert score.body.aired.events[1].action == 'replacement'
    assert score.body.aired.events[2].action == 'submitted'
    assert score.body.aired.events[3].action == 'delivered'
    assert provisional_sections(score.body) == ['closing', 'relay', 'guest']
    data['body']['sections'][3]['start'] = {'kind': 'after', 'section': 'closing'}
    with pytest.raises(ValidationError, match='cycle'):
        BroadcastScore.model_validate(data)


def test_provisional_timing_propagates_in_dependency_order() -> None:
    from ufor.broadcast import Broadcast

    broadcast = Broadcast.model_validate(
        {
            'sources': [{'name': 'source', 'kind': 'recorded'}],
            'sections': [
                {
                    'name': 'third',
                    'source': 'source',
                    'start': {'kind': 'after', 'section': 'second'},
                    'end': {'kind': 'duration', 'duration': 10},
                },
                {
                    'name': 'fixed',
                    'source': 'source',
                    'start': {'kind': 'at', 'tick': 0},
                    'end': {'kind': 'duration', 'duration': 10},
                },
                {
                    'name': 'first',
                    'source': 'source',
                    'start': {'kind': 'cue', 'cue': 'go'},
                    'end': {'kind': 'duration', 'duration': 10},
                },
                {
                    'name': 'second',
                    'source': 'source',
                    'start': {'kind': 'after', 'section': 'first'},
                    'end': {'kind': 'duration', 'duration': 10},
                },
            ],
        }
    )
    assert provisional_sections(broadcast) == ['third', 'first', 'second']


@pytest.mark.parametrize(
    'kind,fields', [('at', {'tick': 0}), ('after', {'section': 'previous'})]
)
@pytest.mark.parametrize('window', ['earliest', 'deadline'])
def test_only_cue_starts_accept_windows(
    kind: str, fields: dict[str, object], window: str
) -> None:
    from ufor.broadcast import StartRule

    with pytest.raises(ValidationError, match='only cue starts'):
        StartRule.model_validate({'kind': kind, **fields, window: 1})
