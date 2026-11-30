"""Common score header. Domain bodies add their own required fields."""

from typing import Literal

from pydantic import Field, ValidationInfo, field_validator

from .base import Model
from .envelfo_contract import record_limit
from .selector import ScoreName, Tags


class Score(Model):
    format: Literal['recs'] = 'recs'
    version: Literal[4] = 4
    name: ScoreName
    title: str = Field(min_length=1)
    tags: Tags = Field(default_factory=list)

    @field_validator('version', mode='before')
    @classmethod
    def integer_version(cls, value: object) -> object:
        if not isinstance(value, int) or isinstance(value, bool):
            raise ValueError('version must be integer 4')
        return value

    def _check_preparation_records(self, count: int, info: ValidationInfo) -> None:
        if info.context and info.context.get('portable'):
            maximum = record_limit(info.context.get('max_records', 10000))
            if count > maximum:
                raise ValueError(
                    f'{type(self).__name__} preparation exceeds {maximum} records'
                )
