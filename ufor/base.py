"""Pure document values, independent of devices and rendering."""

from collections.abc import Hashable, Iterable
from typing import Annotated

from pydantic import (
    AfterValidator,
    BaseModel,
    ConfigDict,
    Field,
    ValidationInfo,
    WithJsonSchema,
)
from reccy.configuration import units

MAX_IDENTIFIER_CHARACTERS = 4096
MAX_SCORE_CHARACTERS = 16 * 1024 * 1024


class Model(BaseModel, frozen=True):
    model_config = ConfigDict(
        extra='forbid', allow_inf_nan=False, validate_default=True
    )


def identifier(value: str) -> str:
    if not value or not value[0].islower():
        raise ValueError('must start with a lowercase letter')
    if any(not (c.islower() or c.isdigit() or c in '-_') for c in value):
        raise ValueError('must contain only lowercase letters, numbers, - or _')
    return value


def unique(values: Iterable[Hashable], label: str) -> None:
    seen: set[Hashable] = set()
    for value in values:
        if value in seen:
            raise ValueError(f'duplicate {label}: {value}')
        seen.add(value)


def _validated_identifier(value: str, info: ValidationInfo) -> str:
    if (
        info.context
        and info.context.get('portable')
        and len(value) > MAX_IDENTIFIER_CHARACTERS
    ):
        raise ValueError('identifier exceeds 4096 characters')
    return identifier(value)


Identifier = Annotated[str, AfterValidator(_validated_identifier)]

Text = Annotated[str, Field(min_length=1)]
NoteKey = Annotated[int, Field(strict=True)]
Bipolar = Annotated[float, Field(strict=True, ge=-1, le=1)]
Frame = Annotated[int, Field(strict=True, ge=0), units.unit_validator('frame')]
FiniteScalar = Annotated[float, Field(strict=True, allow_inf_nan=False)]
Seconds = Annotated[float, Field(strict=True, ge=0), units.unit_validator('second')]
Frequency = Annotated[float, Field(strict=True, gt=0), units.unit_validator('hertz')]
PositiveSeconds = Annotated[
    float, Field(strict=True, gt=0), units.unit_validator('second')
]
Positive = Annotated[float, Field(strict=True, gt=0)]
UnitInterval = Annotated[float, Field(strict=True, ge=0, le=1)]


UnitScalar = Annotated[
    float,
    Field(strict=True, allow_inf_nan=False),
    WithJsonSchema(
        {'anyOf': [{'type': 'number'}, {'type': 'string'}]}, mode='validation'
    ),
]
