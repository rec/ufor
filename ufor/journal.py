"""Portable recording journal semantics. Hosts own persistence and recovery."""

from collections.abc import Mapping
from typing import Literal
from urllib.parse import quote, unquote

from pydantic import Field

from .base import Model


class FileRecord(Model):
    type: Literal['file_started', 'file_finished', 'file_discarded']
    timestamp: str
    stream_id: str
    path: str
    quantity_count: int | None = Field(default=None, ge=0, strict=True)


def audio_stream_id(source: str, track_name: str, capture_id: str | None = None) -> str:
    result = f'audio:{quote(source, safe="-_.~")}:{quote(track_name, safe="-_.~")}'
    return (
        result if capture_id is None else f'{result}:{quote(capture_id, safe="-_.~")}'
    )


def audio_stream_parts(stream_id: str) -> tuple[str, str]:
    prefix, separator, encoded = stream_id.partition(':')
    source, separator2, track_and_capture = encoded.partition(':')
    if prefix != 'audio' or not separator:
        raise ValueError(f'Invalid audio stream ID: {stream_id!r}')
    if not separator2:
        return 'legacy', unquote(encoded)
    track_name, separator3, capture_id = track_and_capture.partition(':')
    if not source or not track_name:
        raise ValueError(f'Invalid audio stream ID: {stream_id!r}')
    if (
        audio_stream_id(
            unquote(source),
            unquote(track_name),
            unquote(capture_id) if separator3 else None,
        )
        != stream_id
    ):
        raise ValueError(f'Non-canonical audio stream ID: {stream_id!r}')
    return unquote(source), unquote(track_name)


def journal_format(
    kind: str, version: object
) -> Literal['current', 'legacy', 'unsupported']:
    """Identify a journal before interpreting its file events."""
    if kind == 'import' and version is None:
        return 'legacy'
    if kind == 'header' and type(version) is int:
        if version in (4, 5):
            return 'current'
        if version == 3:
            return 'legacy'
    return 'unsupported'


def requires_quantity(version: object) -> bool:
    """None denotes a headerless compact record or unversioned import."""
    if version is None:
        return False
    format_name = journal_format('header', version)
    if format_name == 'unsupported':
        raise ValueError(f'Unsupported journal version: {version!r}')
    return format_name == 'current'


def stored_count(
    version: object, quantity_count: object, frame_count: object = None
) -> int:
    """Only legacy records may use a frame position as a stored length."""
    required = requires_quantity(version)
    if quantity_count is None:
        if required:
            raise ValueError('Finished file has no quantity count')
        quantity_count = frame_count
    if type(quantity_count) is not int or quantity_count < 0:
        raise ValueError('Invalid stored quantity count')
    return quantity_count


def is_audio_record(record: Mapping[str, object]) -> bool:
    stream_id = record.get('stream_id')
    return record.get('media_type') == 'audio' or (
        isinstance(stream_id, str) and stream_id.startswith('audio:')
    )


def apply_file_event[T](
    opened: dict[tuple[str, str], T], kind: str, stream_id: str, path: str, record: T
) -> T | None:
    """Pair a finish with an open start. Unmatched finishes are host policy."""
    key = stream_id, path
    if kind == 'file_started':
        if key in opened:
            raise ValueError(f'Duplicate file start for {path}')
        opened[key] = record
    elif kind == 'file_finished':
        return opened.pop(key, None)
    elif kind == 'file_discarded':
        opened.pop(key, None)
    else:
        raise ValueError(f'Unknown file event: {kind}')
    return None
