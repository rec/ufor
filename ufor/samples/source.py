"""Portable mono signal sources for sampler slots."""

from typing import Annotated, Literal

from pydantic import Field

from ..base import Model


class SineSource(Model):
    kind: Literal['sine'] = 'sine'
    phase_cycles: float = Field(strict=True, ge=0, lt=1, allow_inf_nan=False)


class SilenceSource(Model):
    kind: Literal['silence'] = 'silence'


GeneratedSource = Annotated[SineSource | SilenceSource, Field(discriminator='kind')]
