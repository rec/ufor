"""Interpolate selected controls and instrument insert parameters between scenes."""

from math import exp, log
from typing import Annotated, Literal, Self

from pydantic import Field, model_validator

from .base import FiniteScalar, Model, unique
from .modulation_contract import Identifier, finite


class ControlTarget(Model):
    kind: Literal['control'] = 'control'
    name: Identifier
    scope: Literal['instrument', 'part', 'trigger']
    control: Identifier
    unit: Literal['ratio'] = 'ratio'
    rule: Literal['linear', 'equal_power', 'mute'] = 'linear'


class InsertTarget(Model):
    kind: Literal['insert'] = 'insert'
    name: Identifier
    processor: Identifier
    parameter: Identifier
    unit: Literal['ratio', 'cents', 'db', 'hz']
    rule: Literal['linear', 'log', 'mute'] = 'linear'

    @model_validator(mode='after')
    def compatible_rule(self) -> Self:
        if (self.unit == 'hz') != (self.rule == 'log'):
            raise ValueError(
                f'{self.name}: log interpolation requires Hz and vice versa'
            )
        if self.rule == 'mute' and self.unit != 'ratio':
            raise ValueError(f'{self.name}: mute needs a separate linear gain ratio')
        return self


class Morph(Model):
    """Two scenes on one pedal, or four corners ordered 00, 10, 01, 11."""

    owner: Identifier
    control: Identifier
    y_control: Identifier | None = None
    targets: list[
        Annotated[ControlTarget | InsertTarget, Field(discriminator='kind')]
    ] = Field(min_length=1)
    scenes: list[dict[Identifier, FiniteScalar]] = Field(min_length=2, max_length=4)

    @model_validator(mode='after')
    def matching_scenes(self) -> Self:
        if self.control == self.y_control:
            raise ValueError('Morph axes need distinct controls')
        count = 2 if self.y_control is None else 4
        if len(self.scenes) != count:
            raise ValueError(f'Expected {count} scenes for these axes')
        unique((t.name for t in self.targets), 'morph target name')
        unique(
            (
                (t.scope, t.control)
                for t in self.targets
                if isinstance(t, ControlTarget)
            ),
            'control destination',
        )
        unique(
            (
                (t.processor, t.parameter)
                for t in self.targets
                if isinstance(t, InsertTarget)
            ),
            'insert destination',
        )
        names = {t.name for t in self.targets}
        for label, scene in zip('ABCD', self.scenes, strict=False):
            if scene.keys() != names:
                raise ValueError(
                    f'Scene {label}: missing {sorted(names - scene.keys())}, '
                    f'unknown {sorted(scene.keys() - names)}'
                )
        for target in self.targets:
            if isinstance(target, ControlTarget) and target.control in (
                self.control,
                self.y_control,
            ):
                raise ValueError(f'{target.name}: a morph cannot write its own axis')
            for scene in self.scenes:
                value = scene[target.name]
                if target.unit == 'hz' and value <= 0:
                    raise ValueError(f'{target.name}: frequency must be positive')
                if target.unit == 'ratio':
                    minimum = -1 if target.rule == 'equal_power' else 0
                    if not minimum <= value <= 1:
                        raise ValueError(
                            f'{target.name}: expected a value in [{minimum}, 1]'
                        )
        return self

    def values(self, x: float, y: float | None = None) -> dict[str, float]:
        """Return destination values, including bipolar pan before panning."""
        if (y is None) != (self.y_control is None):
            raise ValueError('Supply y exactly when y_control is declared')
        if not 0 <= finite(x) <= 1 or (y is not None and not 0 <= finite(y) <= 1):
            raise ValueError('Morph positions must be in [0, 1]')
        a, b = self.scenes[:2]
        result: dict[str, float] = {}
        for target in self.targets:
            name = target.name
            logarithmic = target.rule == 'log'
            value = _blend(a[name], b[name], x, logarithmic)
            if y is not None:
                other = _blend(
                    self.scenes[2][name], self.scenes[3][name], x, logarithmic
                )
                value = _blend(value, other, y, logarithmic)
            result[name] = value
        return result


def _blend(a: float, b: float, t: float, logarithmic: bool) -> float:
    if t == 0 or a == b:
        return a
    if t == 1:
        return b
    if logarithmic:
        # Bound rounding at the ends of the floating-point range.
        lo, hi = sorted((a, b))
        position = t if a < b else 1 - t
        return min(hi, max(lo, exp(log(hi) - (1 - position) * (log(hi) - log(lo)))))
    return (1 - t) * a + t * b
