"""A named public-parameter configuration of another score."""

from typing import Literal

from pydantic import Field

from .base import FiniteScalar, Identifier
from .interface import ScoreReference
from .score import Score


class PresetScore(Score):
    kind: Literal['preset'] = 'preset'
    score: ScoreReference
    parameters: dict[Identifier, FiniteScalar | str] = Field(default_factory=dict)
