import json
from pathlib import Path
from typing import Literal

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
        score = parse_score(text, format)
        assert score.kind == kind
        assert parse_score(score_json(score), 'json') == score, kind
        assert parse_score(score_toml(score), 'toml') == score, kind
