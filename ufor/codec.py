"""JSON and TOML interchange and schema for portable documents."""

from collections.abc import Mapping
from copy import deepcopy
from json import dumps, loads
from math import isfinite
from typing import Literal

import tomlkit
from pydantic.json_schema import GenerateJsonSchema

from .base import MAX_SCORE_CHARACTERS
from .envelfo_contract import omits_default_record, record_limit
from .number import MAX_INTEGER, MIN_INTEGER
from .samples.processing import SoundSettings
from .score_types import SCORE_ADAPTER, ScoreValue


def migrate_score_v3(
    value: dict[str, object], *, max_records: int = 10000
) -> ScoreValue:
    """Convert one decoded version 3 score to the version 4 asset representation."""
    _check_document_budget(value)
    data = deepcopy(value)
    _migrate_score(data)
    _check_document_budget(data)
    return _portable_score(data, max_records)


def _migrate_score(value: dict[str, object]) -> None:
    if value.get('format') != 'recs' or type(value.get('version')) is not int:
        raise ValueError('migration requires a recs version 3 score')
    if value['version'] != 3:
        raise ValueError('migration requires a recs version 3 score')
    value['version'] = 4
    kind = value.get('kind')
    body = value.get('body')
    if kind in ('instrument', 'recording'):
        _migrate_assets(value.get('assets'))
    elif kind == 'slideshow':
        if not isinstance(body, dict):
            raise ValueError('version 3 slideshow body must be an object')
        _migrate_assets(body.get('assets'))
    elif kind in ('arrangement', 'animation') and isinstance(body, dict):
        parts = body.get('parts')
        if isinstance(parts, list):
            for part in parts:
                child = part.get('score') if isinstance(part, dict) else None
                if isinstance(child, dict) and child.get('version') == 3:
                    _migrate_score(child)


def parse_score(
    text: str, format: Literal['json', 'toml'] = 'toml', *, max_records: int = 10000
) -> ScoreValue:
    """Decode and validate a portable score, defaulting to TOML."""
    data = parse_toml_document(text) if format == 'toml' else _parse_json_document(text)
    return _portable_score(data, max_records)


def parse_toml_document(text: str) -> dict[str, object]:
    """Decode TOML with the shared interchange limits before domain validation."""
    _check_score_characters(text)
    try:
        data = tomlkit.parse(text).unwrap()
    except RecursionError as error:
        raise ValueError('score document is too deeply nested') from error
    _check_document_budget(data)
    _check_toml_values(data)
    return data


def score_toml(value: ScoreValue, *, max_records: int = 10000) -> str:
    data = _score_data(value, max_records, exclude_none=True)
    _check_toml_values(data)
    text = tomlkit.dumps(data)
    _check_score_characters(text)
    return text


def score_json(value: ScoreValue, *, max_records: int = 10000) -> str:
    """Revalidate and write a portable score as JSON."""
    data = _score_data(value, max_records, exclude_none=False)
    return _json_text(data)


def score_schema() -> dict[str, object]:
    return SCORE_ADAPTER.json_schema(schema_generator=_ScoreSchema)


def parse_sound_settings(
    text: str, format: Literal['json', 'toml'], *, max_records: int = 10000
) -> SoundSettings:
    """Decode a standalone portable settings body."""
    data = parse_toml_document(text) if format == 'toml' else _parse_json_document(text)
    return SoundSettings.model_validate(
        data, context={'portable': True, 'max_records': max_records}
    )


def sound_settings_text(
    value: SoundSettings, format: Literal['json', 'toml'], *, max_records: int = 10000
) -> str:
    """Write a canonical portable settings body."""
    settings = SoundSettings.model_validate(
        value, context={'portable': True, 'max_records': max_records}
    )
    data = settings.model_dump(mode='json', exclude_none=format == 'toml')
    for key in ('processing', 'modulation', 'envelope'):
        if omits_default_record(settings, key):
            data.pop(key, None)
    if 'processing' in data:
        for filter, encoded in zip(
            settings.processing.filters, data['processing']['filters'], strict=True
        ):
            if omits_default_record(filter, 'tolerance'):
                del encoded['tolerance']
    _check_document_budget(data)
    if format == 'json':
        return _json_text(data)
    _check_toml_values(data)
    text = tomlkit.dumps(data)
    _check_score_characters(text)
    return text


def _json_text(data: object) -> str:
    text = dumps(data, ensure_ascii=False, allow_nan=False, separators=(',', ':'))
    _check_score_characters(text)
    return text


class _ScoreSchema(GenerateJsonSchema):
    def fraction_schema(self, schema: Mapping[str, object]) -> dict[str, object]:
        # Pydantic 2.14 added numeric branches to Fraction validation schemas.
        return {
            'type': 'string',
            'format': 'fraction',
            **{k: schema[k] for k in ('ge', 'gt', 'le', 'lt') if k in schema},
        }


def _parse_json_document(text: str) -> object:
    _check_score_characters(text)
    try:
        data = loads(
            text,
            parse_float=_finite_json_float,
            parse_constant=_finite_json_float,
            object_pairs_hook=_unique_object,
        )
    except RecursionError as error:
        raise ValueError('score document is too deeply nested') from error
    _check_document_budget(data)
    return data


def _unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate JSON key {key!r}')
        result[key] = value
    return result


def _finite_json_float(text: str) -> float:
    value = float(text)
    if not isfinite(value):
        raise ValueError('JSON numbers must be finite')
    return value


def _portable_score(value: object, max_records: int) -> ScoreValue:
    return SCORE_ADAPTER.validate_python(
        value, context={'portable': True, 'max_records': record_limit(max_records)}
    )


def _score_data(
    value: ScoreValue, max_records: int, *, exclude_none: bool
) -> dict[str, object]:
    context = {'portable': True}
    validated = _portable_score(value.model_dump(context=context), max_records)
    data = validated.model_dump(mode='json', exclude_none=exclude_none, context=context)
    _check_document_budget(data)
    return data


def _check_score_characters(text: str) -> None:
    if len(text) > MAX_SCORE_CHARACTERS:
        raise ValueError('score document exceeds 16777216 characters')


def _check_document_budget(value: object) -> None:
    remaining = 100000

    def visit(item: object, depth: int) -> None:
        nonlocal remaining
        remaining -= 1
        if depth > 64 or remaining < 0:
            raise ValueError('score document exceeds 100000 values or 64 levels')
        if isinstance(item, (list, dict)):
            if len(item) > remaining:
                raise ValueError('score document exceeds 100000 values or 64 levels')
            for child in item.values() if isinstance(item, dict) else item:
                visit(child, depth + 1)

    visit(value, 0)


def _check_toml_values(value: object) -> None:
    if type(value) is int and not MIN_INTEGER <= value <= MAX_INTEGER:
        raise ValueError(
            'TOML cannot represent integers outside signed 64-bit range; use JSON'
        )
    if isinstance(value, list):
        if any(v is None for v in value):
            raise ValueError(
                'TOML cannot represent null array arguments; use JSON to preserve them'
            )
        for item in value:
            _check_toml_values(item)
    elif isinstance(value, dict):
        for item in value.values():
            _check_toml_values(item)


def _migrate_assets(value: object) -> None:
    if not isinstance(value, list):
        raise ValueError('version 3 score assets must be an array')
    for asset in value:
        if not isinstance(asset, dict):
            raise ValueError('version 3 asset must be an object')
        if 'location' in asset or 'content' in asset:
            raise ValueError('version 3 asset must use path, byte_length, and sha256')
        try:
            path = asset.pop('path')
            byte_length = asset.pop('byte_length')
            sha256 = asset.pop('sha256')
        except KeyError as e:
            raise ValueError(f'version 3 asset is missing {e.args[0]}') from e
        asset['location'] = {'kind': 'relative_file', 'path': path}
        asset['content'] = {'byte_length': byte_length, 'sha256': sha256}
