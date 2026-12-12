"""Lossless SysEx framing shared by Yamaha dump readers."""

from collections.abc import Iterator


def spans(data: bytes) -> Iterator[tuple[int, bytes]]:
    """Yield offsets and spans, retaining opaque and unterminated material."""
    start = 0
    for index, value in enumerate(data):
        if value == 0xF0 and index > start:
            yield start, data[start:index]
            start = index
        elif value == 0xF7:
            yield start, data[start : index + 1]
            start = index + 1
    if start < len(data):
        yield start, data[start:]
