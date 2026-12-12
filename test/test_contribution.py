from pathlib import Path

import pytest

from ufor.contribution import Contribution


def test_elapsed_pause_and_resume() -> None:
    path = Path(__file__).parents[1] / 'conformance/contribution.json'
    segment = Contribution.model_validate_json(path.read_bytes()).playback[0]
    assert segment.session_ticks() == [144000, 384000]
    data = segment.model_dump(exclude={'anchor', 'session_timebase'})
    assert type(segment).model_validate(data).session_ticks() is None
    with pytest.raises(ValueError, match='ordered'):
        type(segment).model_validate(data | {'events': segment.events[::-1]})


@pytest.mark.parametrize('path', ['../take', '/take', 'C:/take', 'a//b'])
def test_requires_portable_paths(path: str) -> None:
    with pytest.raises(ValueError, match='declared root'):
        Contribution.model_validate(
            dict(
                version=1, host='recs', run='a', files=[dict(path=path, role='session')]
            )
        )
