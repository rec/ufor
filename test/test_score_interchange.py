import json
from pathlib import Path
from typing import Literal

import pytest

from ufor.codec import parse_score, score_json, score_schema, score_toml


def test_every_score_kind_round_trips_in_json_and_toml() -> None:
    root = Path(__file__).resolve().parents[1]
    cases = json.loads((root / 'conformance/score-interchange.json').read_text())
    assert cases.keys() == score_schema()['discriminator']['mapping'].keys()
    for kind, case in cases.items():
        path = root / case['path']
        text = path.read_bytes().decode()
        format: Literal['json', 'toml'] = 'toml' if path.suffix == '.toml' else 'json'
        if 'field' in case:
            text = json.dumps(json.loads(text)[case['field']])
        maximum = case.get('records', 10000)
        score = parse_score(text, format, max_records=maximum)
        assert score.kind == kind
        encoded_json = score_json(score, max_records=maximum)
        encoded_toml = score_toml(score, max_records=maximum)
        assert parse_score(encoded_json, 'json', max_records=maximum) == score, kind
        assert parse_score(encoded_toml, 'toml', max_records=maximum) == score, kind
        if 'records' in case:
            with pytest.raises(ValueError, match='exceeds .* records'):
                parse_score(text, format, max_records=maximum - 1)
            with pytest.raises(ValueError, match='exceeds .* records'):
                score_json(score, max_records=maximum - 1)
