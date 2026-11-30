import json
from pathlib import Path

import pytest
import tomlkit
from pydantic import ValidationError

from ufor.assets import (
    Asset,
    ContentIdentity,
    DownloadLocation,
    GitFileLocation,
    PythonProviderLocation,
    RelativeFileLocation,
    StreamLocation,
    VolumeFileLocation,
)


@pytest.mark.parametrize('path', ['../a.wav', '/a.wav', 'C:/a.wav', 'https://x/a', '.'])
def test_assets_require_contained_paths(path: str) -> None:
    with pytest.raises(ValidationError):
        RelativeFileLocation(path=path)


def test_finite_asset_identity_round_trips() -> None:
    asset = Asset(
        name='take',
        location=RelativeFileLocation(path='audio/take.wav'),
        encoding='wav',
        content=ContentIdentity(byte_length=44, sha256='a' * 64),
    )
    assert Asset.model_validate_json(asset.model_dump_json()) == asset


@pytest.mark.parametrize('facts', [{}, {'byte_length': 44}, {'sha256': 'a' * 64}])
def test_finite_assets_allow_unmeasured_content_facts(facts: dict[str, object]) -> None:
    asset = Asset.model_validate(
        {
            'name': 'take',
            'location': {'kind': 'relative_file', 'path': 'audio/take.wav'},
            'encoding': 'wav',
            'content': facts,
        }
    )
    assert Asset.model_validate_json(asset.model_dump_json(exclude_none=True)) == asset


def test_authored_byte_lengths_serialize_as_exact_counts() -> None:
    cases = json.loads(Path('conformance/assets.json').read_text())['byte_lengths']
    for authored, canonical in cases['valid']:
        identity = ContentIdentity.model_validate({'byte_length': authored})
        assert identity.byte_length == canonical
        assert identity.model_dump(mode='json')['byte_length'] == canonical
    for invalid in cases['invalid']:
        with pytest.raises(ValidationError):
            ContentIdentity.model_validate({'byte_length': invalid})


@pytest.mark.parametrize(
    'location',
    [
        RelativeFileLocation(path='audio/take.wav'),
        VolumeFileLocation(volume_id='volume-1', path='takes/take.wav'),
        DownloadLocation(url='https://audio.example/take.wav'),
        GitFileLocation(
            repository='git://git.example/audio.git',
            commit='a' * 40,
            path='takes/take.wav',
        ),
    ],
)
def test_encoded_locations_require_content_identity(location: object) -> None:
    with pytest.raises(ValidationError, match='requires content identity'):
        Asset(name='take', location=location, encoding='wav')


@pytest.mark.parametrize(
    'location',
    [
        StreamLocation(url='https://radio.example/live', transport='icecast'),
        PythonProviderLocation(
            module='show_audio.inputs', function='feed', delivery='callback'
        ),
    ],
)
def test_live_locations_reject_content_identity(location: object) -> None:
    with pytest.raises(ValidationError, match='must not declare content identity'):
        Asset(
            name='live',
            location=location,
            encoding='float32',
            content={'byte_length': 4, 'sha256': '0' * 64},
        )


@pytest.mark.parametrize(
    'value',
    [
        {'url': 'take.wav'},
        {'url': 'http://audio.example/take.wav'},
        {'url': 'https://audio.example/take.wav#preview'},
        {'url': 'https://user:secret@audio.example/take.wav'},
    ],
)
def test_downloads_require_secret_free_https_urls(value: dict[str, str]) -> None:
    with pytest.raises(ValidationError):
        DownloadLocation(**value)


@pytest.mark.parametrize('commit', ['main', 'abc123', 'A' * 40])
def test_git_locations_require_full_lowercase_object_ids(commit: str) -> None:
    with pytest.raises(ValidationError):
        GitFileLocation(
            repository='ssh://git@git.example/audio.git',
            commit=commit,
            path='take.wav',
        )


@pytest.mark.parametrize('arguments', [{'bad': (1, 2)}, {'bad': float('inf')}])
def test_provider_arguments_are_json_values(arguments: dict[str, object]) -> None:
    with pytest.raises(ValidationError):
        PythonProviderLocation(
            module='show_audio.generators',
            function='tone',
            delivery='buffer',
            arguments=arguments,
        )


def test_provider_arguments_preserve_recursive_json() -> None:
    location = PythonProviderLocation(
        module='show_audio.generators',
        function='tone',
        delivery='client_buffer',
        arguments={'notes': [60, None, {'enabled': True}], 'gain': 0.5},
    )
    assert (
        PythonProviderLocation.model_validate_json(location.model_dump_json())
        == location
    )


def test_provider_arguments_have_finite_nesting_and_size() -> None:
    nested: object = None
    for _ in range(65):
        nested = [nested]
    with pytest.raises(ValidationError, match='64 levels'):
        PythonProviderLocation(
            module='show_audio.generators',
            function='tone',
            delivery='buffer',
            arguments={'deep': nested},
        )

    with pytest.raises(ValidationError, match='10000 values'):
        PythonProviderLocation(
            module='show_audio.generators',
            function='tone',
            delivery='buffer',
            arguments={'many': [0] * 10000},
        )


@pytest.mark.parametrize(
    'module,function',
    [('show-audio.generators', 'tone'), ('show_audio.generators', 'make.tone')],
)
def test_provider_references_use_python_names(module: str, function: str) -> None:
    with pytest.raises(ValidationError):
        PythonProviderLocation(
            module=module, function=function, delivery='client_buffer'
        )


def test_language_neutral_asset_conformance() -> None:
    cases = json.loads(Path('conformance/assets.json').read_text())
    assert [Asset.model_validate(v).name for v in cases['valid']] == [
        'unmeasured',
        'unhashed',
        'relative',
        'volume',
        'download',
        'git',
        'radio',
        'generated',
        'input',
        'pull',
    ]
    for value in cases['invalid']:
        with pytest.raises(ValidationError):
            Asset.model_validate(value)


def test_every_location_round_trips_through_toml() -> None:
    cases = json.loads(Path('conformance/assets.json').read_text())
    for asset in cases['valid']:
        value = Asset.model_validate(asset)
        data = {'asset': value.model_dump(mode='json', exclude_none=True)}
        text = tomlkit.dumps(data)
        assert Asset.model_validate(tomlkit.parse(text).unwrap()['asset']) == value


def test_shared_location_policy() -> None:
    cases = json.loads(Path('conformance/assets.json').read_text())
    originals = {a['location']['kind']: a for a in cases['valid']}
    for case in cases['location_policy']:
        data = originals[case['kind']]
        asset = data | {
            'location': data['location']
            | {k: v for k, v in case.items() if k != 'valid'}
        }
        if case['valid']:
            Asset.model_validate(asset)
        else:
            with pytest.raises(ValidationError):
                Asset.model_validate(asset)
