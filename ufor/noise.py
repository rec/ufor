"""Portable noise stream identities and scalar reference samples."""

from hashlib import sha256
from sys import float_info

from .base import identifier

_MASK = (1 << 64) - 1
_WHITE_SCALE = 1 << 52
_PINK_LAYERS = 16


def stream_key(seed: int, voice_id: str) -> int:
    """Resolve noise-v1 identity without depending on host hashing or RNG state."""
    if type(seed) is not int or not 0 <= seed < 2**64:
        raise ValueError('Noise seed must be an unsigned 64-bit integer')
    identifier(voice_id)
    payload = b'ufor-noise-v1\0' + seed.to_bytes(8, 'big') + voice_id.encode('utf-8')
    return int.from_bytes(sha256(payload).digest()[:8], 'big')


def white_word(key: int, index: int) -> int:
    """Return one noise-v1 word at a zero-based voice sample index."""
    _validate_position(key, index)
    return _word(key, index)


def white_sample(key: int, index: int) -> float:
    """Return the existing white-noise sample in [-1, 1)."""
    return _numerator(white_word(key, index)) / _WHITE_SCALE


def pink_sample(key: int, index: int) -> float:
    """Return a pink-noise sample without advancing any stream state."""
    _validate_position(key, index)
    total = sum(
        _numerator(_word(_word(key ^ _MASK, i), index >> i))
        for i in range(_PINK_LAYERS)
    )
    return total / (_PINK_LAYERS * _WHITE_SCALE)


def brown_sample(key: int, index: int, previous: float, sample_rate: float) -> float:
    """Advance the brown-noise integrator by one sample."""
    if type(sample_rate) not in (int, float) or not 0 < sample_rate <= float_info.max:
        raise ValueError('Brown noise sample rate must be finite and positive')
    if (
        type(previous) not in (int, float)
        or not -1 <= previous <= 1
        or (index == 0 and previous != 0)
    ):
        raise ValueError(
            'Brown noise needs a previous sample in [-1, 1], zero at onset'
        )
    weight = 64.0 / (64.0 + sample_rate)
    return (1.0 - weight) * previous + weight * white_sample(key, index)


def _validate_position(key: int, index: int) -> None:
    if (
        type(key) is not int
        or type(index) is not int
        or not (0 <= key <= _MASK and 0 <= index <= _MASK)
    ):
        raise ValueError('Noise key and index must be unsigned 64-bit integers')


def _word(key: int, index: int) -> int:
    value = (key + (index + 1) * 0x9E3779B97F4A7C15) & _MASK
    value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & _MASK
    value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & _MASK
    return value ^ (value >> 31)


def _numerator(word: int) -> int:
    return (word >> 11) - _WHITE_SCALE
