"""A named public-parameter configuration of another score."""

from typing import Literal, Self

from pydantic import Field, ValidationInfo, model_validator

from .base import FiniteScalar, Identifier
from .interface import ScoreReference
from .score import Score


class PresetScore(Score):
    kind: Literal['preset'] = 'preset'
    score: ScoreReference
    parameters: dict[Identifier, FiniteScalar | str] = Field(default_factory=dict)

    @model_validator(mode='after')
    def preparation_records(self, info: ValidationInfo) -> Self:
        self._check_preparation_records(2 + len(self.parameters), info)
        return self
