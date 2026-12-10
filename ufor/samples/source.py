"""Portable generated signal sources for sampler slots."""

from typing import Annotated, Literal

from pydantic import Field

from ..base import Model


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


PitchedGeneratedSource = (
    SineSource | BandLimitedSource | UnisonSource | OscillatorPairSource
)

GeneratedSource = Annotated[
    PitchedGeneratedSource | SilenceSource | NoiseSource,
    Field(discriminator='kind'),
]


def generated_input_channels(source: GeneratedSource) -> tuple[str, ...]:
    return (
        ('left', 'right')
        if isinstance(source, UnisonSource)
        or isinstance(source, (NoiseSource, OscillatorPairSource))
        and source.stereo
        else ('mono',)
    )
