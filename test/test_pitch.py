import json
from fractions import Fraction
from pathlib import Path
from typing import Literal

import pytest

from ufor import codec
from ufor.codec import parse_score, score_toml
from ufor.expression import evaluate
from ufor.musical import OscillatorScore, ScaleScore, TuningScore
from ufor.oscillator import Oscillator
from ufor.scala import parse_scala, scala_text
from ufor.scale import Scale
from ufor.tuning import (
    MAX_TABLE_ENTRIES,
    Computed,
    FrequencyTable,
    IntervalPattern,
    RatioTable,
    Tuning,
)

CASES = json.loads((Path(__file__).parents[1] / 'conformance/pitch.json').read_text())


def test_musical_format_examples_infer_tuning_sources() -> None:
    guide = (Path(__file__).parents[1] / 'doc/musical-format.md').read_text(
        encoding='utf-8'
    )
    absolute, relative = (
        parse_score(s.split('```')[0]) for s in guide.split('```toml')[1:]
    )
    assert isinstance(absolute, TuningScore)
    assert isinstance(relative, TuningScore)
    assert absolute.body.source == FrequencyTable(first_note=69, frequencies=['440'])
    assert relative.body.source == RatioTable(ratios=['1', '3/2'])


@pytest.mark.parametrize('case', CASES['expressions'])
def test_pitch_expression_conformance(case: dict[str, str | float]) -> None:
    value = evaluate(str(case['text']))
    if 'exact' in case:
        assert isinstance(value, Fraction)
        assert value == Fraction(str(case['exact']))
    else:
        assert value == pytest.approx(case['approx'])


@pytest.mark.parametrize('expression', CASES['invalid_expressions'])
def test_pitch_language_rejects_other_operators_and_undefined_values(
    expression: str,
) -> None:
    with pytest.raises(ValueError):
        evaluate(expression)


@pytest.mark.parametrize(
    'expression',
    ['2^100000', '1e100000', '(' * 70 + '1' + ')' * 70, '1' * 4097],
)
def test_pitch_expression_budgets_reject_expensive_input(expression: str) -> None:
    with pytest.raises(ValueError, match='exceeds'):
        evaluate(expression)


@pytest.mark.parametrize('format', ['json', 'toml'])
def test_score_parser_rejects_oversized_input_before_parsing(
    monkeypatch: pytest.MonkeyPatch, format: Literal['json', 'toml']
) -> None:
    monkeypatch.setattr(codec, 'MAX_SCORE_CHARACTERS', 10)
    with pytest.raises(ValueError, match='score document exceeds'):
        parse_score('x' * 11, format)


def test_score_parser_rejects_deep_documents() -> None:
    nested = 'x = ' + '{a = ' * 65 + '1' + '}' * 65
    with pytest.raises(ValueError, match='deeply nested|64 levels'):
        parse_score(nested)
    with pytest.raises(ValueError, match='64 levels'):
        parse_score('[' * 65 + '0' + ']' * 65, 'json')


@pytest.mark.parametrize('value', ['NaN', 'Infinity', '-Infinity', '1e400'])
def test_score_json_parser_rejects_nonfinite_numbers(value: str) -> None:
    with pytest.raises(ValueError, match='JSON numbers must be finite'):
        parse_score('{"value":' + value + '}', 'json')


def test_repeating_ratios_and_intervals_share_conformance_values() -> None:
    for name in ('ratios', 'intervals'):
        case = CASES[name]
        table = (
            RatioTable(ratios=case['values'], repeat_ratio=case['repeat_ratio'])
            if name == 'ratios'
            else IntervalPattern(intervals=case['values'])
        )
        for degree, expected in zip(case['degrees'], case['expected'], strict=True):
            assert table(degree) == Fraction(expected)


def test_equal_temperament_has_one_repeating_adjacent_interval() -> None:
    pattern = IntervalPattern(intervals=['2^(1/12)'])
    assert len(pattern.intervals) == 1
    assert pattern(12) == pytest.approx(2)
    assert pattern(-12) == pytest.approx(0.5)


def test_finite_tables_and_intervals_reject_both_outside_boundaries() -> None:
    frequencies = FrequencyTable(frequencies=['440', '660'], first_note=69)
    assert frequencies(69) == 440
    assert frequencies(70) == 660
    ratios = RatioTable(ratios=['1', '3/2'])
    intervals = IntervalPattern(intervals=['3/2'], repeat=False)
    assert ratios(1) == intervals(1) == Fraction(3, 2)
    for table, indexes in (
        (frequencies, [68, 71]),
        (ratios, [-1, 2]),
        (intervals, [-1, 2]),
    ):
        for index in indexes:
            with pytest.raises(ValueError, match='outside'):
                table(index)


def test_mts_sized_frequency_table_remains_finite() -> None:
    tuning = Tuning(source=Computed())
    table = FrequencyTable(frequencies=[str(tuning(i)) for i in range(128)])
    assert table(69) == 440
    with pytest.raises(ValueError, match='outside'):
        table(128)


def test_tuning_anchors_ratios_but_does_not_transpose_absolute_tables() -> None:
    tuning = Tuning(
        source=RatioTable(ratios=['1', '5/4'], repeat_ratio='2'), root_frequency='440/3'
    )
    assert tuning(70) == pytest.approx(440 / 3 * 5 / 4)
    absolute = Tuning(
        source=FrequencyTable(frequencies=['440'], first_note=69),
        root_frequency='100',
        detune_cents=1200,
    )
    assert absolute(69) == 880


def test_computed_limit_is_a_maximum_denominator() -> None:
    computed = Computed(denominator_limit=5)
    assert computed(4) == Fraction(5, 4)
    assert computed.as_ratios()(16) == Fraction(5, 2)


def test_tuning_preserves_exact_ratios_without_detuning() -> None:
    tuning = Tuning(source=RatioTable(ratios=['1', '5/4']), root_frequency='440/3')
    assert isinstance(tuning(70), Fraction)
    assert tuning(70) == Fraction(550, 3)
    for degree, expected in [
        (-12, Fraction(1, 2)),
        (0, Fraction(1)),
        (12, Fraction(2)),
    ]:
        assert isinstance(Computed()(degree), Fraction)
        assert Computed()(degree) == expected


def test_scala_preserves_fractions_and_converts_decimal_cents() -> None:
    table = parse_scala('! example\nExample\n3\n5/4\n700.0\n2\n', name='example.scl')
    assert table(0) == 1
    assert table(1) == Fraction(5, 4)
    assert table(2) == pytest.approx(2 ** (700 / 1200))
    assert table(3) == 2
    assert table(-3) == Fraction(1, 2)
    exported = scala_text(table)
    assert '\n5/4\n' in exported
    round_tripped = parse_scala(exported)
    for degree in range(len(table.ratios)):
        assert round_tripped(degree) == pytest.approx(table(degree))
    with pytest.raises(ValueError, match='count'):
        parse_scala('Example\n2\n2\n')
    with pytest.raises(ValueError, match='repeating'):
        scala_text(RatioTable(ratios=['1']))


def test_shared_scala_interchange() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/scala.json').read_text()
    )
    for case in vectors['valid']:
        table = parse_scala(case['source'], name=case['name'])
        assert table.name == case['name']
        assert table.description == case['description']
        assert table.ratios == case['ratios']
        assert table.repeat_ratio == case['repeat_ratio']
        text = scala_text(table)
        assert text == case['exported']
        restored = parse_scala(text, name=case['name'])
        for lookup in case['lookups']:
            for candidate in (table, restored):
                pitch = candidate(lookup['degree'])
                if 'exact' in lookup:
                    assert pitch == Fraction(lookup['exact'])
                else:
                    assert float(pitch) == pytest.approx(lookup['approx'], abs=1e-14)
    for text in vectors['invalid_text']:
        with pytest.raises(ValueError):
            parse_scala(text)
    for definition in vectors['invalid_export']:
        table = RatioTable.model_validate(definition)
        with pytest.raises(ValueError):
            scala_text(table)


def test_scala_rejects_oversized_imports() -> None:
    with pytest.raises(ValueError, match='characters'):
        parse_scala(' ' * codec.MAX_SCORE_CHARACTERS + 'Example\n1\n2\n')
    with pytest.raises(ValueError, match='tuning table entries'):
        parse_scala(f'Example\n{MAX_TABLE_ENTRIES + 1}\n2\n')


@pytest.mark.parametrize(
    'document',
    [
        TuningScore(
            name='tuning',
            title='Ratios',
            body=Tuning(source=RatioTable(ratios=['1', '5/4'], repeat_ratio='2')),
        ),
        ScaleScore(name='scale', title='Notes', body=Scale()),
        OscillatorScore(
            name='oscillator',
            title='Triangle',
            body=Oscillator(key_scale_db_per_12_steps=6),
        ),
    ],
)
def test_musical_documents_round_trip_through_common_codec(
    document: TuningScore | ScaleScore | OscillatorScore,
) -> None:
    assert parse_score(score_toml(document)) == document


def test_oscillator_gain_uses_decibels_per_twelve_note_steps() -> None:
    oscillator = Oscillator(key_scale_db_per_12_steps=20, key_scale_note=60)
    assert oscillator.gain(60) == 1
    assert oscillator.gain(72) == 10
    assert oscillator.gain(48) == 0.1
    with pytest.raises(ValueError):
        Oscillator(duty_cycle=1.1)


@pytest.mark.parametrize('period', [[2, 0, 3], [3, 5, 1]])
@pytest.mark.parametrize('selection', [None, 'C D# E'])
def test_scalar_spelling_matches_the_edited_scale(
    period: list[int], selection: str | None
) -> None:
    scale = Scale(begin='C', end='E', notes=selection, offset=3)
    scale.intervals[:] = period
    for sharp in (False, True):
        for i, name in enumerate(scale.flats_sharps[sharp]):
            note = i + scale.offset - scale.note_count
            assert scale.to_name(note, sharp) == f'{name}-1'
            assert (
                scale.tuning_number(note)
                == scale.note_numbers[i] + scale.offset - scale.octave_length
            )


def test_empty_interval_edit_does_not_expand_a_scale() -> None:
    scale = Scale()
    scale.intervals.clear()
    with pytest.raises(ValueError, match='No valid intervals'):
        scale.to_name(0)


def test_scale_names_and_pitch_mapping_include_negative_notes() -> None:
    scale = Scale(offset=12)
    for note in range(-100, 100):
        assert scale.to_number(scale.to_name(note)) == note
    white_notes = Scale(notes='CDEFGAB')
    assert white_notes.to_name(7) == 'C1'
    assert white_notes.tuning_number(7) == 12
    half = Scale(
        note_names='CD',
        begin='C',
        root='C',
        end='D',
        intervals=[5, 5],
        accidentals='half',
    )
    assert half.to_name(1) == 'C^0'
    assert half.to_number('D♭0') == 3


def test_shared_scales_preserve_names_and_tuning_coordinates() -> None:
    vectors = json.loads(
        (Path(__file__).parents[1] / 'conformance/scale.json').read_text()
    )
    for case in vectors['valid']:
        scale = Scale.model_validate(case['input'])
        assert scale.names == case['names']
        assert scale.octave_length == case['octave_length']
        assert scale.note_count == case['note_count']
        if 'all_spellings' in case:
            assert [list(p) for p in zip(*scale.all_flats_sharps, strict=True)] == case[
                'all_spellings'
            ]
            assert [list(p) for p in zip(*scale.flats_sharps, strict=True)] == case[
                'playable_spellings'
            ]
        for lookup in case['lookups']:
            number = lookup['number']
            assert scale.to_name(number) == lookup['sharp']
            assert scale.to_name(number, use_sharp=False) == lookup['flat']
            assert scale.tuning_number(number) == lookup['tuning']
            for name in ('sharp', 'flat', 'alias'):
                if name in lookup:
                    assert scale.to_number(lookup[name]) == number
    for case in vectors['invalid']:
        with pytest.raises(ValueError):
            Scale.model_validate(case)


@pytest.mark.parametrize(
    'table, field, note, replacement, expected',
    [
        (RatioTable(ratios=['1', '5/4']), 'ratios', 1, '3/2', Fraction(3, 2)),
        (FrequencyTable(frequencies=['440', '550']), 'frequencies', 1, '660', 660),
        (IntervalPattern(intervals=['5/4']), 'intervals', 1, '3/2', Fraction(3, 2)),
    ],
)
def test_table_edits_are_reflected_in_evaluation(
    table: RatioTable | FrequencyTable | IntervalPattern,
    field: str,
    note: int,
    replacement: str,
    expected: Fraction | int,
) -> None:
    table(note)
    getattr(table, field)[-1] = replacement
    assert table(note) == expected
    document = TuningScore(name='edited', title='Edited', body=Tuning(source=table))
    assert parse_score(score_toml(document)).body.source(note) == expected


@pytest.mark.parametrize(
    'settings',
    [
        {'intervals': [0]},
        {'notes': 'nonsense'},
        {'notes': 'C nonsense'},
    ],
)
def test_scale_accepts_tuney_editing_states(settings: dict[str, object]) -> None:
    Scale.model_validate(settings)


def test_scale_rejects_misspelled_fields() -> None:
    with pytest.raises(ValueError, match='Extra inputs are not permitted'):
        Scale.model_validate({'intervlas': [1]})


def test_scale_rejects_negative_intervals() -> None:
    with pytest.raises(ValueError):
        Scale(intervals=[-1])


@pytest.mark.parametrize('value', [1.9, 1.0, True, False])
def test_scale_rejects_noninteger_interval_values(value: object) -> None:
    with pytest.raises(ValueError, match='not an integer interval'):
        Scale.model_validate({'intervals': [value]})


def test_scale_repeated_intervals_and_edits_keep_pitch_mapping_consistent() -> None:
    scale = Scale(intervals=[2])
    assert scale.octave_length == 14
    assert scale.to_number(scale.to_name(14)) == 14
    scale.intervals[0] = 1
    assert scale.octave_length == 7
    assert scale.to_name(7) == 'C1'


def test_scalar_table_lookup_checks_only_the_selected_expression() -> None:
    absolute = FrequencyTable(frequencies=['440', '880'])
    relative = RatioTable(ratios=['1', '3/2'], repeat_ratio='2')
    absolute.frequencies[1] = relative.ratios[1] = '0'
    assert absolute(0) == 440
    assert relative(-2) == Fraction(1, 2)
    for table in (absolute, relative):
        with pytest.raises(ValueError):
            table(1)
        with pytest.raises(ValueError):
            Tuning(source=table)


def test_serializing_an_edited_definition_revalidates_it() -> None:
    document = TuningScore(
        name='edited', title='Edited', body=Tuning(source=RatioTable(ratios=['1']))
    )
    document.body.source.ratios[0] = '-1'
    with pytest.raises(ValueError):
        score_toml(document)


def test_oscillator_and_lfo_share_exact_duty_cycle() -> None:
    from ufor.envelfo import LFO

    for value in ('1/3', 0.1, 0, 1):
        oscillator = Oscillator(duty_cycle=value)
        assert (
            oscillator.duty_cycle
            == LFO(rate=1, duty_cycle=oscillator.duty_cycle).duty_cycle
        )
    assert Oscillator(duty_cycle='1/3').duty_cycle == Fraction(1, 3)


@pytest.mark.parametrize('version', [True, 1.0])
def test_document_version_requires_an_integer(version: bool | float) -> None:
    with pytest.raises(ValueError, match='version must be integer'):
        TuningScore(
            name='tuning',
            title='Tuning',
            version=version,
            body=Tuning(source=Computed()),
        )
