from json import loads
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.references import RecordSelector


def test_record_selectors_preserve_literal_names_and_channel_indices() -> None:
    cases = loads(
        (Path(__file__).parents[1] / 'conformance/record-selectors.json').read_text()
    )
    for value in cases['valid']:
        selector = RecordSelector.model_validate(value)
        text = selector.model_dump_json(exclude_none=True)
        assert loads(text) == value
        assert RecordSelector.model_validate_json(text) == selector
    for value in cases['invalid']:
        with pytest.raises(ValidationError):
            RecordSelector.model_validate(value)
