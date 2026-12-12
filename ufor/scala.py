"""Scala scale text conversion. File discovery and encoding belong to the host."""

from .base import MAX_SCORE_CHARACTERS
from .expression import evaluate
from .number import ratio_to_cents
from .tuning import MAX_TABLE_ENTRIES, RatioTable


def parse_scala(text: str, name: str = '') -> RatioTable:
    if len(text) > MAX_SCORE_CHARACTERS:
        raise ValueError(f'Scala scale exceeds {MAX_SCORE_CHARACTERS} characters')
    lines = [s for i in text.splitlines() if (s := i.strip()) and not s.startswith('!')]
    if len(lines) < 3:
        raise ValueError('Scala scale requires a description, count and pitches')
    description, count_text, *pitches = lines
    digits = count_text.removeprefix('+')
    if not digits.isascii() or not digits.isdecimal():
        raise ValueError('Scala pitch count must be an ASCII integer')
    digits = digits.lstrip('0') or '0'
    if (
        len(digits) > len(str(MAX_TABLE_ENTRIES))
        or (count := int(digits)) > MAX_TABLE_ENTRIES
    ):
        raise ValueError(f'Scala exceeds {MAX_TABLE_ENTRIES} tuning table entries')
    if count != len(pitches):
        raise ValueError('Scala pitch count does not match the entries')
    entries = [_pitch(i.split()[0]) for i in pitches]
    return RatioTable(
        ratios=['1', *entries[:-1]],
        repeat_ratio=entries[-1],
        name=name,
        description=description,
    )


def scala_text(table: RatioTable) -> str:
    if not table.ratios or table.repeat_ratio is None or evaluate(table.ratios[0]) != 1:
        raise ValueError('Scala export requires a repeating table beginning at unison')
    description = table.description or 'Untitled'
    if (
        description.strip() != description
        or description.startswith('!')
        or len(f'! {table.name} '.splitlines()) != 1
        or len(description.splitlines()) != 1
    ):
        raise ValueError('Scala metadata must fit a comment and a description line')
    entries = [_scala_pitch(i) for i in [*table.ratios[1:], table.repeat_ratio]]
    text = '\n'.join(
        [
            f'! {table.name}',
            '!',
            description,
            str(len(entries)),
            '!',
            *entries,
            '',
        ]
    )
    if len(text) > MAX_SCORE_CHARACTERS:
        raise ValueError(f'Scala scale exceeds {MAX_SCORE_CHARACTERS} characters')
    return text


def _pitch(text: str) -> str:
    # In Scala a decimal point marks cents. Integer and fraction entries are ratios.
    return f'2^({text}/1200)' if '.' in text else text


def _scala_pitch(expression: str) -> str:
    value = evaluate(expression)
    # Scala accepts fractions of integers. Non-rational powers use cents.
    if isinstance(value, float):
        return f'{ratio_to_cents(value):.12f}'
    return str(value)
