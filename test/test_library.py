import json
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from pathlib import Path

import pytest
from pydantic import ValidationError
from reccy.runtime.claims import ResourceClaim, ResourceClaimConflict

from ufor import library_files
from ufor.codec import MAX_SCORE_CHARACTERS, parse_score, score_toml
from ufor.envelfo import (
    LFO,
    EnvelfoParameter,
    EnvelfoScore,
    Envelope,
    ParameterReference,
)
from ufor.interface import ScoreReference
from ufor.library import Entry, Library, State
from ufor.musical import OscillatorScore
from ufor.oscillator import Oscillator
from ufor.preset import PresetScore
from ufor.samples.instrument import SampleInstrumentScore
from ufor.selector import (
    LibraryConfig,
    LibraryRegistration,
    ScoreSelector,
    parse_selector,
)
from ufor.synth import SynthInstrumentScore

CASES = json.loads(Path('conformance/selectors.json').read_text())
PYTHON = Path('test/fixtures/library_python')


@pytest.mark.parametrize('declared', [True, False])
def test_materialized_sampler_envelope_checks_its_stage_controls(
    declared: bool,
) -> None:
    raw = json.loads(Path('conformance/instrument.json').read_text())
    body = json.loads(
        Path('conformance/sample-modulation-stage-controls.json').read_text()
    )
    body['slices'] = raw['body']['slices']
    body['slots'][0]['slice'] = body['slices'][0]['name']
    body['slots'][0]['channels'] = raw['body']['slots'][0]['channels']
    raw['body'] = body
    contour = body['groups'][0]['envelfos']
    envelope = Envelope.model_validate(contour['contour'])
    contour['contour'] = {'kind': 'reference', 'score': {'path': 'contour.toml'}}
    if not declared:
        del body['settings']['controls']['shorten']
    score = SampleInstrumentScore.model_validate(raw)
    library = Library(
        [
            Entry(
                library='local',
                address='/contour.toml',
                name='contour',
                sha256='a' * 64,
                score=EnvelfoScore(name='contour', title='Contour', body=envelope),
            ),
            Entry(
                library='local',
                address='/glass.toml',
                name='glass',
                sha256='b' * 64,
                score=score,
            ),
        ]
    )
    if not declared:
        with pytest.raises(ValueError, match='Unknown envelope stage control: shorten'):
            library.materialize('local:glass')
        return
    materialized = library.materialize('local:glass')
    assert isinstance(materialized, SampleInstrumentScore)
    generator = materialized.body.groups[0].envelfos['contour']
    assert isinstance(generator, Envelope)
    assert generator.stage_controls == envelope.stage_controls


@pytest.mark.parametrize('case', CASES['valid'])
def test_selector_conformance(case: dict[str, object]) -> None:
    selector = parse_selector(case['text'])
    assert str(selector) == case['canonical']
    assert selector.model_dump() == {
        k: v for k, v in case.items() if k not in ('text', 'canonical')
    }
    assert parse_selector(str(selector)) == selector


@pytest.mark.parametrize('text', CASES['invalid'])
def test_malformed_selectors_are_rejected(text: str) -> None:
    with pytest.raises(ValueError):
        parse_selector(text)


def test_selectors_are_literal_and_require_all_parts() -> None:
    selector = parse_selector('library:Pretty score#lake#frogs/bali/frog')
    assert selector.matches(
        'library', 'Pretty score', ['#frogs', '#lake'], '/bali/frog.py'
    )
    assert not selector.matches(
        'library', 'pretty score', ['#frogs', '#lake'], '/bali/frog.py'
    )
    assert not selector.matches('library', 'Pretty score', ['#frogs'], '/bali/frog.py')
    assert not selector.matches(
        'library', 'Pretty score', ['#frogs', '#lake'], '/bali/frogs.py'
    )
    assert parse_selector('a.b').matches('library', 'a.b', [], '/a.toml')
    assert not parse_selector('a.b').matches('library', 'axb', [], '/a.toml')


def test_quotes_and_backslashes_do_not_hide_delimiters() -> None:
    assert parse_selector('"a:b"') == ScoreSelector(library='"a', name='b"')
    assert parse_selector('a\\#b') == ScoreSelector(name='a\\', tags=['#b'])


@pytest.mark.parametrize(
    'values', [{}, {'path': 'a.toml', 'selector': 'a'}, {'selector': 'a:b:c'}]
)
def test_score_version_has_exactly_one_selection(values: dict[str, str]) -> None:
    with pytest.raises(ValueError):
        ScoreReference.model_validate(values)


def test_selector_versions_and_metadata_round_trip() -> None:
    preset = PresetScore(
        name='quiet frogs',
        title='Quiet frogs',
        tags=['#frogs', '#frogs'],
        score=ScoreReference(selector='my library: pretty score #lake'),
    )
    assert preset.tags == ['#frogs']
    assert preset.score.selector == 'my library:pretty score#lake'
    assert parse_score(score_toml(preset)) == preset
    assert ScoreReference(path='a.toml').key != ScoreReference(selector='a.toml').key


def test_score_toml_rejects_output_above_the_character_limit() -> None:
    score = OscillatorScore(
        name='large', title='a' * MAX_SCORE_CHARACTERS, body=Oscillator()
    )
    with pytest.raises(ValueError, match='score document exceeds .* characters'):
        score_toml(score)


def test_score_toml_rejects_output_above_the_value_limit() -> None:
    score = OscillatorScore(
        name='large',
        title='Large score',
        tags=[f'#tag{i}' for i in range(100_000)],
        body=Oscillator(),
    )
    with pytest.raises(ValueError, match='score document exceeds 100000 values'):
        score_toml(score)


@pytest.mark.parametrize('name', ['a:b', 'a#b', 'a/b', 'a.*b', ' a', 'a '])
def test_reserved_name_characters_are_rejected(name: str) -> None:
    with pytest.raises(ValidationError):
        oscillator(name)


def oscillator(name: str = 'triangle') -> OscillatorScore:
    return OscillatorScore(name=name, title=name, body=Oscillator())


def test_envelfo_library_materializes_relative_references_and_presets() -> None:
    envelfo = EnvelfoScore(
        name='vibrato',
        title='Vibrato',
        parameters={
            'speed': EnvelfoParameter(unit='hz', default=5, minimum=0.1, maximum=20)
        },
        body=LFO(rate=ParameterReference(parameter='speed')),
    )
    raw = json.loads(Path('conformance/synth-instrument.json').read_text())
    raw['body']['voices'][0]['envelfos'] = {
        'first': {'kind': 'reference', 'score': {'path': 'slow.toml'}},
        'second': {
            'kind': 'reference',
            'score': {'path': 'vibrato.toml'},
            'parameters': {'speed': 6},
        },
    }
    raw['body']['voices'][0]['bindings'] = [
        {'name': 'envelfo', 'kind': 'envelfo', 'reference': 'first'}
    ]
    raw['body']['voices'][0]['modulation'] = {
        'sources': [{'name': 'envelfo', 'scope': 'voice', 'minimum': -1, 'maximum': 1}]
    }
    instrument = SynthInstrumentScore.model_validate(raw)
    library = Library(
        [
            Entry(
                library='local',
                address='/vibrato.toml',
                name='vibrato',
                sha256='a' * 64,
                score=envelfo,
            ),
            Entry(
                library='local',
                address='/slow.toml',
                name='slow',
                sha256='b' * 64,
                score=PresetScore(
                    name='slow',
                    title='Slow vibrato',
                    score=ScoreReference(path='vibrato.toml'),
                    parameters={'speed': 2},
                ),
            ),
            Entry(
                library='local',
                address='/patch.toml',
                name='patch',
                score=instrument,
            ),
        ]
    )
    assert not library.diagnostics
    prepared = library.materialize('local:patch')
    assert isinstance(prepared, SynthInstrumentScore)
    first = prepared.body.voices[0].envelfos['first']
    second = prepared.body.voices[0].envelfos['second']
    assert first.model_copy(update={'origin': None}) == LFO(rate=2)
    assert second.model_copy(update={'origin': None}) == LFO(rate=6)
    assert first.origin is not None
    assert first.origin.identity == 'local:/slow.toml'
    assert first.origin.sha256 == 'b' * 64
    assert second.origin is not None
    assert second.origin.identity == 'local:/vibrato.toml'
    assert second.origin.sha256 == 'a' * 64
    assert first is not second
    assert instrument.body.voices[0].envelfos['first'].score is not None


def test_envelfo_library_rejects_references_to_other_score_kinds() -> None:
    raw = json.loads(Path('conformance/synth-instrument.json').read_text())
    raw['body']['voices'][0]['envelfos'] = {
        'first': {'kind': 'reference', 'score': {'path': 'other.toml'}}
    }
    instrument = SynthInstrumentScore.model_validate(raw)
    library = Library(
        [
            Entry(
                library='local',
                address='/other.toml',
                name='other',
                score=oscillator('other'),
            ),
            Entry(
                library='local',
                address='/patch.toml',
                name='patch',
                score=instrument,
            ),
        ]
    )
    with pytest.raises(ValueError, match='requires a envelfo score'):
        library.materialize('local:patch')


def setup_library(tmp_path: Path, name: str = 'local') -> Path:
    config = tmp_path / 'library.toml'
    library_files.create_library(name, Path('scores'), config)
    return config


def test_invalid_toml_bodies_do_not_interrupt_or_disambiguate_library(
    tmp_path: Path,
) -> None:
    config = setup_library(tmp_path)
    root = tmp_path / 'scores'
    save(root / 'valid.toml', oscillator('shared'))
    for kind, body in [
        ('scale', 'intervals = 12'),
        ('tuning', 'source.notes_per_octave = "12"'),
    ]:
        (root / f'{kind}.toml').write_text(
            f'kind = "{kind}"\nname = "shared"\ntitle = "title"\n[body]\n{body}\n'
        )
    library = library_files.read_library(config)
    assert [e.address for e in library.find()] == ['/valid.toml']
    assert library.resolve('local:shared/valid.toml').address == '/valid.toml'
    assert not library.find('local:other/valid.toml')
    with pytest.raises(ValueError, match='rejected'):
        library.resolve('local:shared/scale.toml')
    assert [d.code for d in library.diagnostics] == ['invalid', 'invalid']
    with pytest.raises(ValueError, match='ambiguous'):
        library.resolve('shared')


def test_dependency_depth_is_diagnosed_and_configurable() -> None:
    entries = [
        Entry(
            library='local', address='/base.toml', name='triangle', score=oscillator()
        ),
        *[
            Entry(
                library='local',
                address=f'/preset_{i}.toml',
                name=f'preset {i}',
                score=PresetScore(
                    name=f'preset {i}',
                    title=f'Preset {i}',
                    score=ScoreReference(
                        path='base.toml' if i == 0 else f'preset_{i - 1}.toml'
                    ),
                ),
            )
            for i in range(130)
        ],
    ]

    ordered = Library(entries, max_depth=8)
    assert any(d.code == 'depth' for d in ordered.diagnostics)
    assert ordered.entries['local:/preset_129.toml'].state == State.blocked

    entries.reverse()
    limited = Library(entries, max_depth=8)
    assert any(d.code == 'depth' for d in limited.diagnostics)
    assert {k: v.state for k, v in limited.entries.items()} == {
        k: v.state for k, v in ordered.entries.items()
    }
    assert limited.entries['local:/preset_6.toml'].state == State.ready
    assert limited.entries['local:/preset_7.toml'].state == State.rejected
    assert any(d.code == 'depth' for d in Library(entries).diagnostics)
    extended = Library(entries, max_depth=160)
    assert extended.entries['local:/preset_129.toml'].state == State.ready, (
        extended.diagnostics[0].message if extended.diagnostics else ''
    )
    with pytest.raises(ValueError, match='1 through 160'):
        Library(entries, max_depth=0)
    with pytest.raises(ValueError, match='1 through 160'):
        Library(entries, max_depth=161)


def save(path: Path, score: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(score_toml(score))


def test_create_and_read_preserve_configuration_and_use_relative_roots(
    tmp_path: Path,
) -> None:
    config = tmp_path / 'nested/library.toml'
    config.parent.mkdir()
    config.write_text('# café\n', encoding='utf-8')
    library_files.create_library('local', Path('scores'), config)
    library_files.create_library('second', Path('../second'), config)
    assert '# café' in config.read_text(encoding='utf-8')
    assert (tmp_path / 'nested/scores').is_dir()
    assert (tmp_path / 'second').is_dir()
    save(tmp_path / 'nested/scores/z.toml', oscillator('z'))
    save(tmp_path / 'nested/scores/a.toml', oscillator('a'))
    save(tmp_path / 'second/first.toml', oscillator('second'))
    assert [e.name for e in library_files.read_library(config).find()] == [
        'a',
        'z',
        'second',
    ]
    before = config.read_bytes()
    with pytest.raises(ValueError, match='unique'):
        library_files.create_library('local', Path('unused'), config)
    assert config.read_bytes() == before
    assert not (config.parent / 'unused').exists()


def test_rejected_files_and_probes_count_towards_total_bytes(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    library_files.create_library('second', Path('other'), config)
    for name in ('a', 'b'):
        (tmp_path / 'scores' / f'{name}.toml').write_bytes(b'x' * 257)
    save(tmp_path / 'other/good.toml', oscillator())
    library = library_files.read_library(
        config, max_file_bytes=256, max_total_bytes=config.stat().st_size + 513
    )
    assert list(library.entries) == ['local:/a.toml', 'local:/b.toml']
    assert 'max_file_bytes' in library.diagnostics[0].message
    assert 'max_total_bytes' in library.diagnostics[1].message


def test_partial_directory_is_discarded(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    root = tmp_path / 'scores'
    save(root / 'good.toml', oscillator())
    (root / 'nested').mkdir()
    for name in ('a', 'b'):
        save(root / 'nested' / f'{name}.toml', oscillator())
    monkeypatch.setattr(library_files, 'MAX_DISCOVERY_ENTRIES', 3)
    library = library_files.read_library(config)
    assert list(library.entries) == ['local:/good.toml']
    assert library.diagnostics[0].code == 'limit'


def test_replacement_during_open_is_not_compiled(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    original = tmp_path / 'scores/tone.py'
    original.write_text('raise RuntimeError("original")')
    replacement = tmp_path / 'replacement.py'
    replacement.write_text('raise RuntimeError("replacement")')
    open_file = os.open

    def replace_before_open(path: Path, flags: int) -> int:
        assert path == original
        replacement.replace(original)
        return open_file(path, flags)

    monkeypatch.setattr(os, 'open', replace_before_open)
    result = library_files.read_library(config)
    assert 'score changed during open' in result.diagnostics[0].message
    assert not result.find()


def test_library_writer_can_decline_to_wait(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    with ResourceClaim(config.with_name('library.toml.lock')):
        with pytest.raises(ResourceClaimConflict):
            library_files.create_library('other', Path('other'), config, timeout=0)
    assert not (tmp_path / 'other').exists()


def test_library_reader_enforces_file_and_byte_budgets(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/a.toml', oscillator('a'))
    save(tmp_path / 'scores/b.toml', oscillator('b'))
    config_size = config.stat().st_size
    score_size = (tmp_path / 'scores/a.toml').stat().st_size

    count_limited = library_files.read_library(config, max_files=1)
    assert len(count_limited.entries) == 1
    assert any(
        d.code == 'limit' and 'max_files' in d.message
        for d in count_limited.diagnostics
    )

    byte_limited = library_files.read_library(
        config, max_file_bytes=max(config_size, score_size - 1)
    )
    assert any(
        d.code == 'limit' and 'max_file_bytes' in d.message
        for d in byte_limited.diagnostics
    )

    total_limited = library_files.read_library(
        config, max_total_bytes=config_size + score_size - 1
    )
    assert any(
        d.code == 'limit' and 'max_total_bytes' in d.message
        for d in total_limited.diagnostics
    )

    with pytest.raises(ValueError, match='configuration exceeds'):
        library_files.read_library(config, max_file_bytes=1)


@pytest.mark.skipif(not hasattr(os, 'mkfifo'), reason='POSIX named pipes')
def test_library_discovery_counts_only_regular_score_files(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    root = tmp_path / 'scores'
    score = root / 'b.toml'
    save(score, oscillator('valid'))
    os.mkfifo(root / 'a.toml')
    assert library_files.score_files(root, config, 'local', [], max_files=1) == [score]


def test_failed_config_replacement_preserves_existing_file(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    before = config.read_bytes()

    def interrupt(source: Path, destination: Path) -> None:
        raise KeyboardInterrupt

    monkeypatch.setattr(Path, 'replace', interrupt)
    with pytest.raises(KeyboardInterrupt):
        library_files.create_library('second', Path('second'), config)
    assert config.read_bytes() == before
    assert not list(tmp_path.glob('.library-*.toml'))


def test_concurrent_config_updates_keep_every_registration(tmp_path: Path) -> None:
    config = tmp_path / 'library.toml'

    def register(index: int) -> None:
        library_files.create_library(
            f'library-{index}', Path(f'scores-{index}'), config
        )

    with ThreadPoolExecutor(max_workers=8) as executor:
        list(executor.map(register, range(8)))
    import tomlkit

    document = tomlkit.parse(config.read_text())
    assert {item['name'] for item in document['libraries']} == {
        f'library-{i}' for i in range(8)
    }


def test_default_config_is_optional_and_explicit_config_is_exclusive(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv('HOME', str(tmp_path))
    monkeypatch.setenv('USERPROFILE', str(tmp_path))
    assert library_files.read_library().find() == []
    assert not (tmp_path / '.config').exists()
    library_files.create_library('default')
    save(tmp_path / '.config/ufor/scores/default.toml', oscillator('default'))
    local = setup_library(tmp_path)
    save(tmp_path / 'scores/local.toml', oscillator('local'))
    assert [e.name for e in library_files.read_library().find()] == ['default']
    assert [e.name for e in library_files.read_library(local).find()] == ['local']
    with pytest.raises(FileNotFoundError):
        library_files.read_library(tmp_path / 'missing.toml')


def test_cycle_rejects_the_closing_score_and_blocks_dependents(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    for name, target in [('a', 'b'), ('b', 'c'), ('c', 'a')]:
        save(
            tmp_path / f'scores/{name}.toml',
            PresetScore(name=name, title=name, score=ScoreReference(selector=target)),
        )
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    result = library_files.read_library(config)
    assert [e.name for e in result.find()] == ['good']
    assert result.entries['local:/c.toml'].state == State.rejected
    assert result.entries['local:/a.toml'].state == State.blocked
    assert result.entries['local:/b.toml'].state == State.blocked
    cycles = [d for d in result.diagnostics if d.code == 'cycle']
    assert len(cycles) == 1
    assert cycles[0].cycle == [
        'local:/a.toml',
        'local:/b.toml',
        'local:/c.toml',
        'local:/a.toml',
    ]
    assert cycles[0].field == 'score'
    save(tmp_path / 'scores/c.toml', oscillator('c'))
    assert len(library_files.read_library(config).find()) == 4


def test_forward_references_and_nonplayable_presets(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    save(
        tmp_path / 'scores/a.toml',
        PresetScore(
            name='first',
            title='First',
            tags=['#preset'],
            score=ScoreReference(selector='second'),
        ),
    )
    save(
        tmp_path / 'scores/b.toml',
        PresetScore(
            name='second', title='Second', score=ScoreReference(path='nested/osc.toml')
        ),
    )
    save(tmp_path / 'scores/nested/osc.toml', oscillator('original'))
    result = library_files.read_library(config)
    first = result.resolve('first')
    assert isinstance(first.resolved, OscillatorScore)
    assert first.resolved.name == 'first'
    assert first.resolved.tags == ['#preset']
    assert first.content_origin == 'local:/nested/osc.toml'
    assert first.resolved.body == result.resolve('original').resolved.body
    with pytest.raises(ValueError, match='cannot be instantiated'):
        result.composition('first')


def test_ambiguity_does_not_fall_back_after_a_body_is_rejected(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/good.toml', oscillator('same'))
    invalid = oscillator('same').model_dump(mode='json') | {'kind': 'unknown'}
    import tomlkit

    (tmp_path / 'scores/bad.toml').write_text(tomlkit.dumps(invalid))
    save(
        tmp_path / 'scores/ref.toml',
        PresetScore(name='ref', title='Ref', score=ScoreReference(selector='same')),
    )
    result = library_files.read_library(config)
    assert len(result.find('same')) == 1
    with pytest.raises(ValueError, match='ambiguous'):
        result.resolve('same')
    assert result.entries['local:/ref.toml'].state == State.rejected


@pytest.mark.parametrize('override', ['true', 'false', 'inf', '-inf', 'nan'])
def test_preset_toml_rejects_nonnumeric_or_nonfinite_overrides(override: str) -> None:
    with pytest.raises(ValidationError, match='parameters'):
        parse_score(
            'kind = "preset"\nname = "level"\ntitle = "Level"\n'
            f'parameters = {{ gain = {override} }}\nscore = {{ selector = "target" }}\n'
        )


def test_library_rejects_out_of_range_toml_integers(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    score = Path('conformance/composition/sequences/piano.toml').read_text()
    (tmp_path / 'scores/bad.toml').write_text(
        score.replace('ordinal = 1', 'ordinal = 9223372036854775808')
    )
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    result = library_files.read_library(config)
    assert result.resolve('good').state == State.ready
    assert result.entries['local:/bad.toml'].state == State.rejected
    assert 'signed 64-bit range' in result.diagnostics[0].message


def test_extensionless_address_reserves_failed_python_candidates(
    tmp_path: Path,
) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/same.toml', oscillator())
    shutil.copyfile(PYTHON / 'syntax.txt', tmp_path / 'scores/same.py')
    result = library_files.read_library(config)
    with pytest.raises(ValueError, match='ambiguous'):
        result.resolve('/same')
    assert result.resolve('/same.toml').name == 'triangle'


def test_python_classes_are_retained_without_construction_or_module_collisions(
    tmp_path: Path,
) -> None:
    config = setup_library(tmp_path)
    for directory in ('a', 'b'):
        target = tmp_path / f'scores/{directory}/oscillator.py'
        target.parent.mkdir()
        shutil.copyfile(PYTHON / 'oscillator.py', target)
    modules = set(sys.modules)
    result = library_files.read_library(config)
    entries = result.find('#python')
    assert len(entries) == 2
    assert entries[0].python_class is not entries[1].python_class
    assert entries[0].python_class.__module__ != entries[1].python_class.__module__
    assert all(isinstance(e.resolved, OscillatorScore) for e in entries)
    assert not list(tmp_path.rglob('__pycache__'))
    assert not [m for m in set(sys.modules) - modules if m.startswith('_ufor_score_')]


def test_concurrent_python_score_reads_leave_modules_isolated(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    shutil.copyfile(PYTHON / 'oscillator.py', tmp_path / 'scores/oscillator.py')
    modules = set(sys.modules)
    with ThreadPoolExecutor(max_workers=8) as executor:
        libraries = list(executor.map(library_files.read_library, [config] * 8))
    entries = [library.resolve('Python triangle') for library in libraries]
    assert all(not library.diagnostics for library in libraries)
    assert len({entry.python_class for entry in entries}) == 8
    assert not [m for m in set(sys.modules) - modules if m.startswith('_ufor_score_')]


@pytest.mark.parametrize(
    'fixture', ['import_failure.py', 'imported_only.py', 'multiple.py', 'syntax.txt']
)
def test_python_failure_does_not_stop_other_entries(
    tmp_path: Path, fixture: str
) -> None:
    config = setup_library(tmp_path)
    shutil.copyfile(PYTHON / fixture, tmp_path / 'scores/bad.py')
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    result = library_files.read_library(config)
    assert [e.name for e in result.find()] == ['good']
    assert result.diagnostics[0].address == '/bad.py'


def test_python_preset_declares_dependencies_and_preserves_implementation(
    tmp_path: Path,
) -> None:
    config = setup_library(tmp_path)
    shutil.copyfile(PYTHON / 'preset.py', tmp_path / 'scores/a.py')
    shutil.copyfile(PYTHON / 'oscillator.py', tmp_path / 'scores/z.py')
    result = library_files.read_library(config)
    assert (
        result.resolve('Python preset').python_class
        is not result.resolve('Python triangle').python_class
    )
    assert result.resolve('Python preset').python_class.__name__ == 'LocalPreset'
    assert result.resolve('Python preset').content_origin == 'local:/z.py'


def test_user_interrupt_is_not_swallowed(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    shutil.copyfile(PYTHON / 'interrupt.py', tmp_path / 'scores/interrupt.py')
    with pytest.raises(KeyboardInterrupt):
        library_files.read_library(config)


def test_hashes_apply_to_exact_selected_file_bytes(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    file = tmp_path / 'scores/source.toml'
    save(file, oscillator())
    pin = sha256(file.read_bytes()).hexdigest()
    save(
        tmp_path / 'scores/preset.toml',
        PresetScore(
            name='pinned',
            title='Pinned',
            score=ScoreReference(selector='triangle', sha256=pin),
        ),
    )
    assert library_files.read_library(config).resolve('pinned').state == State.ready
    file.write_text(file.read_text() + '\n')
    result = library_files.read_library(config)
    assert result.entries['local:/preset.toml'].state == State.rejected
    assert any('digest mismatch' in d.message for d in result.diagnostics)


def test_symlinks_and_unreadable_roots_do_not_stop_good_roots(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    try:
        (tmp_path / 'scores/link.toml').symlink_to(tmp_path / 'scores/good.toml')
        (tmp_path / 'scores/loop').symlink_to(
            tmp_path / 'scores', target_is_directory=True
        )
    except OSError as error:
        if getattr(error, 'winerror', None) == 1314:
            pytest.skip('Windows symlink creation requires Developer Mode or privilege')
        raise
    import tomlkit

    config.write_text(
        tomlkit.dumps(
            LibraryConfig(
                libraries=[
                    LibraryRegistration(name='missing', root='absent'),
                    LibraryRegistration(name='local', root='scores'),
                ]
            ).model_dump()
        )
    )
    result = library_files.read_library(config)
    assert [e.name for e in result.find()] == ['good']
    assert [d.code for d in result.diagnostics].count('symlink') == 2
    assert any(d.code == 'io' for d in result.diagnostics)


def test_unreadable_directory_entry_does_not_stop_other_scores(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    save(tmp_path / 'scores/bad.toml', oscillator('bad'))
    original = Path.is_symlink

    def is_symlink(path: Path) -> bool:
        if path.name == 'bad.toml':
            raise PermissionError('entry denied')
        return original(path)

    monkeypatch.setattr(Path, 'is_symlink', is_symlink)
    result = library_files.read_library(config)
    assert [e.name for e in result.find()] == ['good']
    assert any(d.address == '/bad.toml' and d.code == 'io' for d in result.diagnostics)


def test_relative_references_cannot_escape_the_library(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    save(
        tmp_path / 'scores/preset.toml',
        PresetScore(
            name='escape', title='Escape', score=ScoreReference(path='../outside.toml')
        ),
    )
    result = library_files.read_library(config)
    assert result.entries['local:/preset.toml'].state == State.rejected
    assert 'escapes its library' in result.diagnostics[0].message


def test_example_library_presets_composition_and_nonplayable_scores() -> None:
    result = library_files.read_library(Path('conformance/library/library.toml'))
    assert not result.diagnostics
    expected = json.loads(Path('conformance/library/expected.json').read_text())
    assert [
        {'name': e.name, 'address': e.address, 'tags': e.tags} for e in result.find()
    ] == expected
    assert (
        result.resolve('my library: pretty score #frogs #lake /pretty').address
        == '/pretty.toml'
    )
    for name, default in [
        ('pretty score', 1),
        ('quiet frogs', 0.25),
        ('half frogs', 0.5),
    ]:
        assert result.composition(name).parts['root'].parameters == {
            'brightness': default
        }
    root = 'root'
    assert result.composition('half frogs', {'brightness': 0.75}).parts[
        root
    ].parameters == {'brightness': 0.75}
    pond = result.composition('pond')
    assert pond.parts['root/left'].parameters == {'brightness': 0.25}
    assert pond.parts['root/right'].parameters == {'brightness': 0.5}
    assert result.resolve('western').resolved.kind == 'tuning'
    assert result.resolve('half frogs').content_origin == 'my library:/pretty.toml'


@pytest.mark.parametrize('parameters', [{'missing': 1.0}, {'brightness': 3.0}])
def test_invalid_preset_settings_reject_only_affected_scores(
    tmp_path: Path, parameters: dict[str, float]
) -> None:
    shutil.copytree('conformance/library', tmp_path / 'library')
    file = tmp_path / 'library/scores/quiet.toml'
    score = parse_score(file.read_text())
    save(file, score.model_copy(update={'parameters': parameters}))
    result = library_files.read_library(tmp_path / 'library/library.toml')
    assert result.entries['my library:/quiet.toml'].state == State.rejected
    assert result.entries['my library:/half.toml'].state == State.blocked
    assert result.resolve('pretty score').state == State.ready


def test_cross_library_cycles_and_unqualified_ambiguity(tmp_path: Path) -> None:
    config = setup_library(tmp_path, 'first')
    (tmp_path / 'other').mkdir()
    config.write_text(
        config.read_text() + '\n[[libraries]]\nname = "second"\nroot = "other"\n'
    )
    save(
        tmp_path / 'scores/a.toml',
        PresetScore(name='a', title='A', score=ScoreReference(selector='second:b')),
    )
    save(
        tmp_path / 'other/b.toml',
        PresetScore(name='b', title='B', score=ScoreReference(selector='first:a')),
    )
    save(tmp_path / 'scores/one.toml', oscillator())
    save(tmp_path / 'other/two.toml', oscillator())
    save(
        tmp_path / 'scores/ambiguous.toml',
        PresetScore(
            name='ambiguous',
            title='Ambiguous',
            score=ScoreReference(selector='triangle'),
        ),
    )
    result = library_files.read_library(config)
    assert result.entries['second:/b.toml'].state == State.rejected
    assert result.entries['first:/a.toml'].state == State.blocked
    assert result.entries['first:/ambiguous.toml'].state == State.rejected
    assert next(d.cycle for d in result.diagnostics if d.code == 'cycle') == [
        'first:/a.toml',
        'second:/b.toml',
        'first:/a.toml',
    ]
    assert len(result.find('triangle')) == 2


@pytest.mark.parametrize('selector, code', [('self', 'cycle'), ('absent', 'reference')])
def test_self_reference_and_missing_dependency(
    tmp_path: Path, selector: str, code: str
) -> None:
    config = setup_library(tmp_path)
    save(
        tmp_path / 'scores/self.toml',
        PresetScore(name='self', title='Self', score=ScoreReference(selector=selector)),
    )
    result = library_files.read_library(config)
    assert result.entries['local:/self.toml'].state == State.rejected
    assert result.diagnostics[0].code == code
    report = result.readiness(['local:/missing.toml'])
    assert [r.key for r in report.warnings] == ['local:/self.toml']
    assert [r.key for r in report.failures] == ['local:/missing.toml']
    assert not result.readiness(['local:/self.toml']).ok


def test_config_inside_root_is_not_a_score(tmp_path: Path) -> None:
    config = tmp_path / 'library.toml'
    config.write_text('[[libraries]]\nname = "local"\nroot = "."\n')
    save(tmp_path / 'tone.toml', oscillator())
    result = library_files.read_library(config)
    assert not result.diagnostics
    assert len(result.find()) == 1


def test_root_permission_failure_is_reported_and_other_roots_continue(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/tone.toml', oscillator())
    config.write_text(
        '[[libraries]]\nname = "denied"\nroot = "denied"\n' + config.read_text()
    )
    is_dir = Path.is_dir

    def directory(path: Path) -> bool:
        if path == tmp_path / 'denied':
            raise PermissionError('denied root')
        return is_dir(path)

    monkeypatch.setattr(Path, 'is_dir', directory)
    result = library_files.read_library(config)
    assert result.resolve('triangle').state == State.ready
    assert result.diagnostics[0].code == 'io'


def test_config_with_parent_components_is_excluded(tmp_path: Path) -> None:
    (tmp_path / 'nested').mkdir()
    config = tmp_path / 'library.toml'
    config.write_text('[[libraries]]\nname = "local"\nroot = "."\n')
    assert not library_files.read_library(tmp_path / 'nested/../library.toml').entries


def test_directory_junction_is_not_traversed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    save(tmp_path / 'scores/good.toml', oscillator('good'))
    junction = tmp_path / 'scores/junction'
    save(junction / 'outside.toml', oscillator('outside'))

    def is_junction(path: Path) -> bool:
        return path == junction

    monkeypatch.setattr(Path, 'is_junction', is_junction)
    result = library_files.read_library(config)
    assert [e.name for e in result.find()] == ['good']
    assert [(d.address, d.code) for d in result.diagnostics] == [
        ('/junction', 'symlink')
    ]


def test_directory_junction_cannot_be_a_library_root(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = setup_library(tmp_path)
    root = tmp_path / 'scores'
    before = config.read_bytes()

    def is_junction(path: Path) -> bool:
        return path == root

    monkeypatch.setattr(Path, 'is_junction', is_junction)
    result = library_files.read_library(config)
    assert not result.find()
    assert result.diagnostics[0].code == 'symlink'
    with pytest.raises(ValueError, match='junction'):
        library_files.create_library('linked', root, config)
    assert config.read_bytes() == before


@pytest.mark.skipif(sys.platform != 'win32', reason='Windows directory junctions')
def test_windows_junction_loop_is_skipped(tmp_path: Path) -> None:
    config = setup_library(tmp_path)
    root = tmp_path / 'scores'
    save(root / 'good.toml', oscillator('good'))
    junction = root / 'loop'
    subprocess.run(
        ['cmd', '/c', 'mklink', '/J', str(junction), str(root)],
        check=True,
        capture_output=True,
    )
    try:
        result = library_files.read_library(config)
        assert [e.name for e in result.find()] == ['good']
        assert [(d.address, d.code) for d in result.diagnostics] == [
            ('/loop', 'symlink')
        ]
    finally:
        junction.rmdir()


def test_unicode_library_uses_utf8_and_preserves_content_identity(
    tmp_path: Path,
) -> None:
    config = tmp_path / 'bibliothèque.toml'
    root = tmp_path / 'mélodies'
    library_files.create_library('été', root, config)
    score = oscillator('café 🎵')
    contents = score_toml(score).encode('utf-8')
    (root / 'été.toml').write_bytes(contents)
    result = library_files.read_library(config)
    entry = result.resolve('été:café 🎵')
    assert entry.score == score
    assert entry.address == '/été.toml'
    assert entry.sha256 == sha256(contents).hexdigest()
