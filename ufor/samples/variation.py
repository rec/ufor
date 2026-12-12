"""Deterministic per-voice sample variation."""

from typing import Annotated

from pydantic import Field
from reccy.configuration import units

from ..base import Frame, Identifier, Model, Seconds
from ..number import MAX_INTEGER
from . import draw


class Variation(Model):
    """Maximum independent variation applied when one voice starts."""

    delay_seconds: Seconds = Field(default=0, allow_inf_nan=False)
    offset_frames: Frame = Field(default=0, le=MAX_INTEGER)
    pitch_cents: Annotated[float, units.unit_validator('musical_cent')] = Field(
        default=0, strict=True, ge=0, allow_inf_nan=False
    )
    gain_db: Annotated[float, units.unit_validator('decibel')] = Field(
        default=0, strict=True, ge=0, allow_inf_nan=False
    )


class ResolvedVariation(Model):
    delay_seconds: Seconds = 0
    offset_frames: Frame = Field(default=0, le=MAX_INTEGER)
    pitch_cents: Annotated[float, units.unit_validator('musical_cent')] = Field(
        default=0, strict=True
    )
    gain_db: Annotated[float, units.unit_validator('decibel')] = Field(
        default=0, strict=True
    )


def resolve(
    variation: Variation,
    seed: int,
    part: Identifier,
    trigger_id: Identifier | None,
    tick: int,
    ordinal: int,
    identity: Identifier,
) -> ResolvedVariation:
    """Resolve one stateless, block-independent variation draw."""
    values = (
        'sample-variation-v1',
        str(seed),
        part,
        trigger_id or '',
        str(tick),
        str(ordinal),
        identity,
    )
    return ResolvedVariation(
        delay_seconds=variation.delay_seconds
        * _unit_interval(*values, 'delay_seconds'),
        offset_frames=draw.uniform_integer(
            variation.offset_frames + 1, *values, 'offset_frames'
        ),
        pitch_cents=variation.pitch_cents
        * (2 * _unit_interval(*values, 'pitch_cents') - 1),
        gain_db=variation.gain_db * (2 * _unit_interval(*values, 'gain_db') - 1),
    )


def _unit_interval(*values: str) -> float:
    return (draw.digest(*values) >> 203) / (1 << 53)
