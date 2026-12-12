from __future__ import annotations

import re
import string
from collections.abc import Callable, Iterable, Iterator, Mapping
from contextlib import suppress
from itertools import islice
from typing import Annotated, Self

from pydantic import BeforeValidator, Field, model_validator
from reccy.configuration import units

from .accidentals import AccidentalNames, Accidentals
from .base import MAX_SCORE_CHARACTERS, Model
from .number import NoteNumber, PitchNumber
from .tuning import MAX_TABLE_ENTRIES

INTERVALS = [int(i) for i in '2212221']


@BeforeValidator
def validate_intervals(it: object) -> list[int]:
    if not isinstance(it, Iterable) or isinstance(it, (Mapping, bytes, bytearray)):
        raise ValueError('intervals must be text or a sequence of intervals')
    intervals, errors = [], []
    for c in it:
        if isinstance(c, bool) or not isinstance(c, (int, str)):
            errors.append(f'{c!r} is not an integer interval')
            continue
        if isinstance(c, str) and c.isspace():
            continue
        try:
            amount = units.magnitude(c, 'semitone', exact=True)
            if isinstance(c, str) and '/' in str(amount):
                raise ValueError('interval must be an integer')
            i = int(str(amount))
        except ValueError:
            errors.append(f'{c=} is not a number')
        else:
            if i < 0:
                errors.append(f'{c=} is less than 0')
            else:
                intervals.append(i)
    if not intervals:
        errors.append('No valid intervals')
    if errors:
        raise ValueError(*errors)
    return intervals


class Scale(Model):
    """A generalized musical Scale, where the default is "regular tuning".

    The common Western scale has
    * 12 equal-tempered semitones per octave
    * Note names CDEFGAB, with intervals of 2212221 semitones between them
    * FLAT to lower pitch by a semitone, SHARP to raise it

    Scale generalizes this to allow more or less than 12 notes per octave, N-just limit,
    custom tunings, different note names and intervals.
    """

    note_names: str = string.ascii_uppercase
    root: str = 'C'
    begin: str = 'A'
    end: str = 'G'
    notes: str | None = None
    intervals: Annotated[list[int], validate_intervals] = Field(
        default_factory=lambda: list(INTERVALS)
    )
    accidentals: Accidentals = Accidentals.whole
    offset: Annotated[int, units.unit_validator('semitone')] = 0

    @model_validator(mode='after')
    def _validate_note_name_range(self) -> Self:
        fields = 'begin', 'root', 'end'
        if missing := [f for f in fields if getattr(self, f) not in self.note_names]:
            raise ValueError(', '.join(missing) + ' must be present in note_names')
        b, r, e = (self.note_names.index(i) for i in (self.begin, self.root, self.end))
        if not b <= r <= e:
            raise ValueError('begin, root, and end must be ordered in note_names')
        self._check_expansion()
        return self

    def _check_expansion(self) -> int:
        positions = characters = period = 0
        for _, interval in self._steps(self.names):
            period += interval
            positions += max(1, interval)
            if positions > MAX_TABLE_ENTRIES:
                raise ValueError('scale exceeds 10000 positions')
            characters += 2 * max(1, interval)
            # Each intermediate pair spells j and interval-j steps.
            if self.accidentals == Accidentals.whole:
                characters += interval * (interval - 1)
            elif self.accidentals == Accidentals.half:
                characters += 2 * (interval**2 // 4)
            if characters > MAX_SCORE_CHARACTERS:
                raise ValueError('scale exceeds spelling character limit')
        return period

    def to_name(self, note_number: NoteNumber, use_sharp: bool = True) -> str:
        numbers = self._positions()
        if not numbers:
            raise ValueError('scale has no playable positions')
        octave, offset = divmod(note_number - self.offset, len(numbers))
        flat, sharp = self._spelling_at(numbers[offset])
        return f'{sharp if use_sharp else flat}{octave}'

    def _spelling_at(self, position: int) -> tuple[str, str]:
        names = self.names
        for i, (note, interval) in enumerate(self._steps(names)):
            # A zero interval still has a spelling in the editable table.
            if position == 0:
                return note, note
            if position < interval:
                return self.accidental_names.flat_sharp_names(
                    note, names[(i + 1) % len(names)], interval, position
                )
            position -= max(1, interval)
        raise ValueError('scale position out of range')

    def to_number(self, s: str) -> NoteNumber:
        note, octave_text = self._split_note_octave(s)
        numbers = self._positions()
        if not numbers:
            raise ValueError('scale has no playable positions')
        for index, pair in enumerate(self._spellings()):
            if note not in pair:
                continue
            with suppress(ValueError):
                note_number = numbers.index(index)
                return note_number + self.offset + len(numbers) * int(octave_text)
            break

        raise ValueError(f'Bad number {s=}')

    def frequency(
        self, tuning: Callable[[int], PitchNumber], note_number: NoteNumber
    ) -> float:
        return float(tuning(self.tuning_number(note_number)))

    @property
    def names(self) -> str:
        a = self.note_names
        begin, root, end = a.index(self.begin), a.index(self.root), a.index(self.end)
        return a[root : end + 1] + a[begin:root]

    @property
    def octave_length(self) -> int:
        return sum(i for _, i in self._steps(self.names))

    @property
    def note_count(self) -> int:
        return len(self._positions())

    def tuning_number(self, note_number: NoteNumber) -> NoteNumber:
        numbers = self._positions()
        if not numbers:
            raise ValueError('scale has no playable positions')
        if self.notes is None:
            return note_number
        octave, offset = divmod(note_number - self.offset, len(numbers))
        return numbers[offset] + self.octave_length * octave + self.offset

    def _steps(self, names: str) -> Iterator[tuple[str, int]]:
        if not self.intervals:
            raise ValueError('No valid intervals')
        for i, note in enumerate(names):
            yield note, self.intervals[i % len(self.intervals)]

    @property
    def _note_re(self) -> re.Pattern:
        pat = rf'[{re.escape(self.names)}]'
        if self.accidental_names.symbols:
            pat += rf'[{re.escape(self.accidental_names.symbols)}]*'
        return re.compile(rf'({pat})')

    def _positions(self) -> range | tuple[int, ...]:
        period = self._check_expansion()
        if self.notes is None:
            return range(period)
        return tuple(i for i, _ in self._playable(period))

    def _playable(self, period: int) -> Iterator[tuple[int, tuple[str, str]]]:
        if self.notes is None:
            yield from enumerate(islice(self._spellings(), period))
            return
        text = self.accidental_names.canonical(self.notes)
        allowed = {m.group() for m in self._note_re.finditer(text)} or set(self.names)
        for i, pair in enumerate(self._spellings()):
            if pair[0] in allowed or pair[1] in allowed:
                yield i, pair

    @property
    def flats_sharps(self) -> tuple[tuple[str, ...], tuple[str, ...]]:
        period = self._check_expansion()
        return _columns(p for _, p in self._playable(period))

    @property
    def note_numbers(self) -> tuple[NoteNumber, ...]:
        return tuple(self._positions())

    @property
    def all_flats_sharps(self) -> tuple[tuple[str, ...], tuple[str, ...]]:
        self._check_expansion()
        return _columns(self._spellings())

    def _spellings(self) -> Iterator[tuple[str, str]]:
        names = self.names
        accidentals = self.accidental_names
        for i, (note, interval) in enumerate(self._steps(names)):
            yield note, note
            if interval > 1:
                next_note = names[(i + 1) % len(names)]
                for j in range(1, interval):
                    yield accidentals.flat_sharp_names(note, next_note, interval, j)

    @property
    def accidental_names(self) -> AccidentalNames:
        return AccidentalNames(self.accidentals)

    def _split_note_octave(self, s: str) -> tuple[str, str]:
        return self.accidental_names.split_note(s, self.names)


def _columns(
    pairs: Iterable[tuple[str, str]],
) -> tuple[tuple[str, ...], tuple[str, ...]]:
    flats, sharps = [], []
    for flat, sharp in pairs:
        flats.append(flat)
        sharps.append(sharp)
    return tuple(flats), tuple(sharps)
