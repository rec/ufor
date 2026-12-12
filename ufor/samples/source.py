"""Portable generated signal sources for sampler slots."""

from itertools import pairwise
from typing import Annotated, Literal, Self

from pydantic import Field, model_validator

from ..base import FiniteScalar, Identifier, Model, Positive, UnitInterval
from ..number import MAX_INTEGER


class SineSource(Model):
    kind: Literal['sine'] = 'sine'
    phase_cycles: float = Field(strict=True, ge=0, lt=1, allow_inf_nan=False)


class BandLimitedSource(Model):
    """A periodic source with harmonic limits set by output rate and resolved pitch."""

    kind: Literal['band_limited'] = 'band_limited'
    waveform: Literal['triangle', 'square', 'saw']
    phase_cycles: float = Field(strict=True, ge=0, lt=1, allow_inf_nan=False)


class SilenceSource(Model):
    kind: Literal['silence'] = 'silence'


class NoiseSource(Model):
    """White noise with bounded samples and no pitch-dependent clock."""

    kind: Literal['noise'] = 'noise'
    distribution: Literal['uniform', 'sum_of_four_uniforms']
    peak: float = Field(strict=True, gt=0, le=1, allow_inf_nan=False)
    stereo: bool = Field(default=False, strict=True, exclude_if=lambda v: not v)


class UnisonVoice(Model):
    detune_cents: float = Field(strict=True, ge=-12000, le=12000, allow_inf_nan=False)
    left_gain: float = Field(strict=True, ge=-1, le=1, allow_inf_nan=False)
    right_gain: float = Field(strict=True, ge=-1, le=1, allow_inf_nan=False)


class UnisonSource(Model):
    """Periodic voices with a shared onset phase and explicit stereo gains."""

    kind: Literal['unison'] = 'unison'
    waveform: Literal['sine', 'triangle', 'square', 'saw']
    phase_cycles: float = Field(strict=True, ge=0, lt=1, allow_inf_nan=False)
    voices: list[UnisonVoice] = Field(min_length=2, max_length=9)


class OscillatorPairSource(Model):
    """Two equal waveforms with shared onset phase and ring or frequency modulation."""

    kind: Literal['oscillator_pair'] = 'oscillator_pair'
    waveform: Literal['sine', 'triangle', 'square', 'saw']
    phase_cycles: float = Field(strict=True, ge=0, lt=1, allow_inf_nan=False)
    mode: Literal['ring', 'frequency']
    modulator_detune_cents: float = Field(
        strict=True, ge=-12000, le=12000, allow_inf_nan=False
    )
    depth: float = Field(strict=True, ge=0, le=100, allow_inf_nan=False)
    stereo: bool = Field(default=False, strict=True, exclude_if=lambda v: not v)


class WavetableSource(Model):
    kind: Literal['wavetable'] = 'wavetable'
    cycles: list[Identifier] = Field(min_length=1, max_length=256)
    phase_cycles: FiniteScalar = Field(default=0, ge=0, lt=1)
    scan: UnitInterval = 0


class GranularSource(Model):
    kind: Literal['granular'] = 'granular'
    slice: Identifier
    position: UnitInterval = 0
    freeze: UnitInterval = 0
    duration_seconds: FiniteScalar = Field(default=0.1, ge=0.001, le=2)
    density_hz: FiniteScalar = Field(default=20, ge=0.1, le=1000)


class AmplitudePoint(Model):
    frame: int = Field(strict=True, ge=0, le=MAX_INTEGER)
    value: FiniteScalar = Field(ge=0)


class Partial(Model):
    frequency_hz: Positive
    phase_cycles: FiniteScalar = Field(default=0, ge=0, lt=1)
    gain: FiniteScalar
    amplitude: list[AmplitudePoint] = Field(min_length=1)

    @model_validator(mode='after')
    def ordered_points(self) -> Self:
        if self.amplitude[0].frame or any(
            a.frame >= b.frame for a, b in pairwise(self.amplitude)
        ):
            raise ValueError('Partial frames must increase strictly from zero')
        return self


class PartialsSource(Model):
    kind: Literal['partials'] = 'partials'
    frame_rate_hz: int = Field(strict=True, gt=0, le=MAX_INTEGER)
    partials: list[Partial] = Field(min_length=1, max_length=256)
    residual_slice: Identifier | None = Field(
        default=None, exclude_if=lambda v: v is None
    )


PitchedGeneratedSource = (
    SineSource
    | BandLimitedSource
    | UnisonSource
    | OscillatorPairSource
    | WavetableSource
)

GeneratedSource = Annotated[
    PitchedGeneratedSource
    | SilenceSource
    | NoiseSource
    | GranularSource
    | PartialsSource,
    Field(discriminator='kind'),
]


def source_slices(source: GeneratedSource) -> list[str]:
    if isinstance(source, WavetableSource):
        return source.cycles
    if isinstance(source, GranularSource):
        return [source.slice]
    if isinstance(source, PartialsSource) and source.residual_slice is not None:
        return [source.residual_slice]
    return []


def generated_input_channels(source: GeneratedSource) -> tuple[str, ...]:
    return (
        ('left', 'right')
        if isinstance(source, UnisonSource)
        or isinstance(source, (NoiseSource, OscillatorPairSource))
        and source.stereo
        else ('mono',)
    )
