import json
from pathlib import Path

import pytest
from pydantic import ValidationError

from ufor.time import Rate, TickRange, Timebase, convert_tick

CASES = json.loads(
    (Path(__file__).parents[1] / 'conformance/physical-time.json').read_text()
)


@pytest.mark.parametrize(
    ('tick', 'source_rate', 'destination_rate', 'expected'),
    CASES['conversions'],
)
def test_positions_convert_once_with_even_ties(
    tick: int, source_rate: list[int], destination_rate: list[int], expected: int | None
) -> None:
    source = Timebase(
        name='source', rate=Rate(numerator=source_rate[0], denominator=source_rate[1])
    )
    destination = Timebase(
        name='destination',
        rate=Rate(numerator=destination_rate[0], denominator=destination_rate[1]),
    )
    if expected is None:
        with pytest.raises(ValueError, match='converted position exceeds'):
            convert_tick(tick, source, destination)
    else:
        assert convert_tick(tick, source, destination) == expected


@pytest.mark.parametrize(('text', 'denominator', 'expected'), CASES['rate_spellings'])
def test_authored_rate_spelling_resolves_to_integer_hertz(
    text: str, denominator: int, expected: int | None
) -> None:
    definition = {'numerator': text, 'denominator': denominator}
    if expected is None:
        with pytest.raises(ValidationError):
            Rate.model_validate(definition)
    else:
        assert Rate.model_validate(definition).model_dump(mode='json') == {
            'numerator': expected,
            'denominator': denominator,
        }


@pytest.mark.parametrize('field', ['numerator', 'denominator'])
@pytest.mark.parametrize('value', [0, -1, True, 1.5, 2**63])
def test_rate_components_require_positive_signed_64_bit_integers(
    field: str, value: object
) -> None:
    with pytest.raises(ValidationError):
        Rate.model_validate({'numerator': 1, field: value})


def test_ranges_are_nonempty_and_allow_preroll() -> None:
    assert TickRange(start=-1, end=0).start == -1
    with pytest.raises(ValidationError):
        TickRange(start=1, end=1)
