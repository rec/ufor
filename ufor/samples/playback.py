"""Sample mappings, traversal settings, and modulation-source definitions."""

from fractions import Fraction
from math import isfinite
from typing import Annotated, Self

from pydantic import (
    Field,
    StrictBool,
    ValidationInfo,
    field_serializer,
    field_validator,
    model_validator,
)
from reccy.configuration import units

from .. import base, control, modulation_contract
from ..number import MAX_INTEGER, MAX_UNSIGNED, cents_to_ratio
from . import enums


class Mapping(base.Model):
    lowest_key: base.NoteKey
    highest_key: base.NoteKey
    reference_pitch_hz: base.Frequency | None = None
    event_key: base.NoteKey | None = None
    minimum_velocity: base.UnitInterval = 0.0
    maximum_velocity: base.UnitInterval = 1.0
    pitch_tracking: StrictBool = True

    @model_validator(mode='after')
    def ordered_ranges(self) -> Self:
        if self.lowest_key > self.highest_key:
            raise ValueError('lowest_key must not exceed highest_key')
        if self.pitch_tracking and self.reference_pitch_hz is None:
            raise ValueError('pitch_tracking requires reference_pitch_hz')
        if self.minimum_velocity > self.maximum_velocity:
            raise ValueError('minimum_velocity must not exceed maximum_velocity')
        return self


class Loop(base.Model):
    start_frame: base.Frame
    end_frame: base.Frame
    mode: enums.LoopMode = enums.LoopMode.until_release
    direction: enums.Direction = enums.Direction.forward
    crossfade_frames: base.Frame = 0
    crossfade_mode: enums.LoopCrossfadeMode = Field(
        default=enums.LoopCrossfadeMode.overlap,
        exclude_if=lambda mode: mode == enums.LoopCrossfadeMode.overlap,
    )
    repeat_count: int | None = Field(default=None, strict=True, ge=0, le=MAX_UNSIGNED)

    @model_validator(mode='after')
    def valid_interval(self) -> Self:
        length = self.end_frame - self.start_frame
        if length < 2:
            raise ValueError('A loop must contain at least two frames')
        if self.direction == enums.Direction.mirror and self.crossfade_frames:
            raise ValueError('Mirror loops cannot crossfade')
        if (
            self.crossfade_mode == enums.LoopCrossfadeMode.overlap
            and self.crossfade_frames
            and (self.crossfade_frames < 2 or 2 * self.crossfade_frames >= length)
        ):
            raise ValueError(
                'Loop crossfade must have at least two frames '
                'and occupy less than half the loop'
            )
        return self


class Playback(base.Model):
    direction: enums.Direction = enums.Direction.forward
    mode: enums.PlaybackMode = enums.PlaybackMode.while_held


class SlotPlayback(base.Model):
    """Per-voice traversal, start timing, and sample-end behavior."""

    direction: enums.Direction | None = None
    mode: enums.PlaybackMode | None = None
    play_count: int | None = Field(default=None, strict=True, ge=1, le=MAX_UNSIGNED + 1)
    repeat_span_frames: int | None = Field(
        default=None,
        strict=True,
        gt=0,
        le=MAX_INTEGER,
        exclude_if=lambda value: value is None,
    )
    start_delay_seconds: Annotated[
        control.Rational, units.unit_validator('second', exact=True)
    ] = Field(default=Fraction(0), ge=0)
    end_fade_seconds: base.Seconds = 0
    end_hold_release_time_constant_seconds: base.PositiveSeconds | None = Field(
        default=None, allow_inf_nan=False, exclude_if=lambda value: value is None
    )

    @model_validator(mode='after')
    def compatible_repeats_and_end_hold(self) -> Self:
        if self.repeat_span_frames is not None:
            if (
                self.play_count is None
                or self.play_count < 2
                or self.direction == enums.Direction.mirror
                or self.end_fade_seconds
            ):
                raise ValueError(
                    'An explicit repeat span requires multiple directional plays '
                    'without end fade'
                )
        elif self.end_hold_release_time_constant_seconds is not None and (
            self.end_fade_seconds
            or self.play_count not in (None, 1)
            or self.mode == enums.PlaybackMode.while_held
            or self.direction == enums.Direction.mirror
        ):
            raise ValueError(
                'Held sample end requires one non-mirrored one_shot without end fade'
            )
        return self

    @field_validator(
        'start_delay_seconds', mode='before', json_schema_input_type=int | float | str
    )
    @classmethod
    def exact_start_delay(cls, value: object, info: ValidationInfo) -> object:
        if type(value) is float:
            if not isfinite(value):
                raise ValueError('Start delay must be finite')
            value = str(value)
        if info.context and info.context.get('portable'):
            return modulation_contract.exact_quantity(value, 'seconds')
        return value

    @field_serializer('start_delay_seconds', when_used='json')
    def write_start_delay(self, value: Fraction) -> str:
        return f'{value} s'


class Slice(base.Model):
    name: base.Identifier
    asset: base.Identifier
    start_frame: base.Frame = 0
    end_frame: base.Frame
    loop: Loop | None = None

    @model_validator(mode='after')
    def contained_intervals(self) -> Self:
        if self.end_frame <= self.start_frame:
            raise ValueError('end_frame must exceed start_frame')
        if self.loop is not None and (
            self.loop.start_frame < self.start_frame
            or self.loop.end_frame > self.end_frame
        ):
            raise ValueError('Loop must be contained in the slice interval')
        return self


def pitch_ratio(
    mapping: Mapping,
    pitch_hz: float | None,
    tuning_cents: float,
    variation_cents: float = 0,
) -> float:
    """Realize pitch without folding in the native/output sample-rate ratio."""
    ratio = 1.0
    if mapping.pitch_tracking:
        if pitch_hz is None:
            raise ValueError('Pitch-tracked sample requires resolved pitch_hz')
        assert mapping.reference_pitch_hz is not None
        ratio = pitch_hz / mapping.reference_pitch_hz
    return tuned_pitch_ratio(ratio, tuning_cents, variation_cents)


def tuned_pitch_ratio(base: float, tuning_cents: float, layer_cents: float) -> float:
    """Apply two layers of cents to a base ratio or an already scaled step."""
    cents = tuning_cents + layer_cents
    if not isfinite(cents):
        raise ValueError('Sample tuning must be finite')
    try:
        ratio = base * cents_to_ratio(cents)
    except OverflowError as error:
        raise ValueError('Sample pitch ratio must be positive and finite') from error
    if not isfinite(ratio) or ratio <= 0:
        raise ValueError('Sample pitch ratio must be positive and finite')
    return ratio


def sample_step(pitch_ratio: float, native_rate: float) -> float:
    """Convert a pitch ratio into cursor units using the decoded asset rate."""
    step = pitch_ratio * native_rate
    if not isfinite(step) or step <= 0 or native_rate <= 0:
        raise ValueError('Sample rate-adjusted pitch step must be positive and finite')
    return step
