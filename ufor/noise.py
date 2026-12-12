"""Portable noise stream identities and scalar reference samples."""

from hashlib import sha256
from math import cos, log, pi, sqrt, tan
from sys import float_info
from typing import Annotated, Literal, Self

from pydantic import Field, model_validator

from .base import Frequency, Model, identifier
from .modulation import Unit

_MASK = (1 << 64) - 1
_WHITE_SCALE = 1 << 52
_PINK_LAYERS = 16


class Colored(Model):
    kind: Literal['colored']
    slope_db_per_octave: float = Field(ge=-6, le=6)


class Impulses(Model):
    kind: Literal['dust', 'velvet']
    density_hz: Frequency


class RandomSteps(Model):
    kind: Literal['stepped', 'interpolated']
    rate_hz: Frequency


class Lfsr(Model):
    kind: Literal['lfsr']
    bits: Literal[7, 15, 23]


class Crackle(Model):
    kind: Literal['crackle']
    chaos: float = Field(ge=1, le=2)


class BandLimited(Model):
    kind: Literal['band_limited']
    low_hz: Frequency
    high_hz: Frequency

    @model_validator(mode='after')
    def ordered(self) -> Self:
        if self.low_hz >= self.high_hz:
            raise ValueError('Noise band requires low_hz < high_hz')
        return self


class Pitched(Model):
    kind: Literal['pitched']
    frequency_hz: Frequency


type NoiseKind = (
    Literal['white', 'pink', 'brown', 'blue', 'violet', 'binary', 'gaussian']
    | Annotated[
        Colored | Impulses | RandomSteps | Lfsr | Crackle | BandLimited | Pitched,
        Field(discriminator='kind'),
    ]
)


def parameter(source: NoiseKind) -> tuple[str, Unit, float] | None:
    if isinstance(source, Colored):
        return 'slope_db_per_octave', Unit.db, source.slope_db_per_octave
    if isinstance(source, Impulses) and source.kind == 'dust':
        return 'density_hz', Unit.hz, source.density_hz
    if isinstance(source, RandomSteps):
        return 'rate_hz', Unit.hz, source.rate_hz
    if isinstance(source, Pitched):
        return 'frequency_hz', Unit.hz, source.frequency_hz
    return None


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


def memory_size(source: NoiseKind) -> int:
    if isinstance(source, Colored):
        return 12
    if isinstance(source, BandLimited):
        return 8
    if isinstance(source, RandomSteps):
        return 3
    if isinstance(source, Crackle):
        return 2
    return int(isinstance(source, (Lfsr, Pitched)) or source == 'brown')


def coefficients(source: NoiseKind, rate: float) -> list[float]:
    """Prepare rate-dependent constants before sampling a voice."""
    if not 0 < rate <= float_info.max:
        raise ValueError('Noise requires a finite positive sample rate')
    if isinstance(source, Colored):
        return [g / (1 + g) for g in (tan(pi / (2**i)) for i in range(2, 14))]
    if isinstance(source, BandLimited):
        if source.high_hz >= rate / 2:
            raise ValueError('Noise band must be below Nyquist')
        return [tan(pi * f / rate) for f in (source.low_hz, source.high_hz)]
    if isinstance(source, Pitched):
        if not rate / 2**32 <= source.frequency_hz <= rate / 2:
            raise ValueError('Noise period must be between two and 2**32 frames')
        return [float(int(rate / source.frequency_hz + 0.5))]
    if isinstance(source, Impulses):
        if source.density_hz > rate:
            raise ValueError('Impulse density exceeds sample rate')
        if source.kind == 'velvet':
            if source.density_hz < rate / 2**32:
                raise ValueError('Velvet cell exceeds 2**32 frames')
            return [float(int(rate / source.density_hz + 0.5))]
    if isinstance(source, RandomSteps) and source.rate_hz > rate:
        raise ValueError('Step rate exceeds sample rate')
    return []


def sample(
    source: NoiseKind,
    key: int,
    index: int,
    rate: float,
    constants: list[float],
    state: list[float],
    value: float | None = None,
) -> float:
    """Advance one sample with prepared constants and zero-initialized memory."""
    _validate_position(key, index)
    if source == 'white':
        return white_sample(key, index)
    if source == 'pink':
        return pink_sample(key, index)
    if source == 'brown':
        state[0] = brown_sample(key, index, state[0], rate)
        return state[0]
    if source in ('blue', 'violet'):
        draw = pink_sample if source == 'blue' else white_sample
        return (draw(key, index) - draw(key, (index - 1) & _MASK)) * 0.5
    if source == 'binary':
        return 1.0 if _word(key, index) >> 63 else -1.0
    if source == 'gaussian':
        radius = sqrt(-2 * log((1 - white_sample(key, index)) * 0.5))
        return radius * cos(pi * white_sample(key ^ _MASK, index)) / 4
    if isinstance(source, Impulses):
        if source.kind == 'dust':
            density = source.density_hz if value is None else value
            return (
                white_sample(key, index)
                if (_word(key ^ _MASK, index) >> 11) / 2**53 < density / rate
                else 0.0
            )
        cell, offset = divmod(index, int(constants[0]))
        if offset != _word(key, cell) % int(constants[0]):
            return 0.0
        return 1.0 if _word(key ^ _MASK, cell) >> 63 else -1.0
    if isinstance(source, RandomSteps):
        if not index:
            state[1] = white_sample(key, 0)
            state[2] = white_sample(key ^ _MASK, 0)
        out = state[1]
        if source.kind == 'interpolated':
            out += (state[2] - out) * (state[0] / rate)
        state[0] += source.rate_hz if value is None else value
        if state[0] >= rate:
            state[0] -= rate
            state[1], state[2] = state[2], white_sample(key, (index + 1) & _MASK)
        return out
    if isinstance(source, Lfsr):
        register = (
            int(state[0]) if index else 1 + _word(key, 0) % ((1 << source.bits) - 1)
        )
        bit = register & 1
        mask = {7: 0x60, 15: 0x6000, 23: 0x420000}[source.bits]
        state[0] = float((register >> 1) ^ (bit * mask))
        return 1.0 if bit else -1.0
    if isinstance(source, Crackle):
        if not index:
            state[0] = 0.3 + 0.25 * white_sample(key, 0)
        x = abs(source.chaos * state[0] - state[1] - 0.05)
        state[1], state[0] = state[0], x
        return x - state[1]
    if isinstance(source, Pitched):
        length = int(constants[0])
        position = state[0] / rate * length
        left = int(position)
        a = white_sample(key, left % length)
        b = white_sample(key, (left + 1) % length)
        state[0] += source.frequency_hz if value is None else value
        if state[0] >= rate:
            state[0] -= rate
        return a + (b - a) * (position - left)
    x = white_sample(key, index)
    if isinstance(source, Colored):
        slope = source.slope_db_per_octave if value is None else value
        gain = 10.0 ** (slope / 20)
        scale = max(1.0, gain)
        for i, c in enumerate(constants):
            delta = c * (x - state[i])
            low = state[i] + delta
            state[i] = low + delta
            x = (x + (gain - 1) * (x - low)) / scale
        return x
    # Fourth-order Butterworth high-pass followed by fourth-order low-pass.
    for band, g in enumerate(constants):
        for stage, k in enumerate((0.7653668647301796, 1.8477590650225735)):
            i = band * 4 + stage * 2
            high = (x - (k + g) * state[i] - state[i + 1]) / (1 + g * (k + g))
            mid = state[i] + g * high
            low = state[i + 1] + g * mid
            state[i] = mid + g * high
            state[i + 1] = low + g * mid
            x = low if band else high
    return x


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
