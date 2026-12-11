"""Alternate takes, choking, sustain, and deterministic selection state."""

from collections.abc import Callable
from hashlib import sha256
from typing import Annotated, Self

from pydantic import (
    AliasChoices,
    Field,
    StrictBool,
    ValidationInfo,
    field_validator,
    model_validator,
)
from reccy.configuration import units

from .. import modulation_contract
from ..base import (
    Bipolar,
    Identifier,
    Model,
    NoteKey,
    PositiveSeconds,
    Seconds,
    UnitInterval,
    unique,
)
from ..control import Polarity
from . import enums
from .controls import ControlDeclaration


class Selection(Model):
    name: Identifier
    mode: enums.SelectionMode


class SequencePosition(Model):
    """A position in a part note-on cycle or a slot's shared start cycle."""

    length: int = Field(strict=True, ge=1)
    position: int = Field(strict=True, ge=1)

    @model_validator(mode='after')
    def position_in_cycle(self) -> Self:
        if self.position > self.length:
            raise ValueError('sequence position must not exceed its length')
        return self


class RandomRange(Model):
    """A half-open interval selected by one seeded draw per input event."""

    minimum: UnitInterval = 0
    maximum: UnitInterval = 1

    @model_validator(mode='after')
    def nonempty_range(self) -> Self:
        if self.minimum >= self.maximum:
            raise ValueError('random range must not be empty')
        return self

    def contains(self, value: float) -> bool:
        return self.minimum <= value < self.maximum


class KeyPressureRange(Model):
    """Inclusive bounds on the latest pressure for the triggering key."""

    minimum: UnitInterval = 0
    maximum: UnitInterval = 1

    @model_validator(mode='after')
    def ordered_range(self) -> Self:
        if self.minimum > self.maximum:
            raise ValueError('key pressure minimum must not exceed its maximum')
        return self


class SelectionSequence(Model):
    """One state partition for a named selection set and eligible slot IDs."""

    part: Identifier
    selection: Identifier
    trigger: enums.TriggerKind
    key: NoteKey
    candidates: list[Identifier] = Field(min_length=1)
    counter: int = Field(default=0, ge=0)
    remaining: list[Identifier] = Field(default_factory=list)
    previous: Identifier | None = None

    @model_validator(mode='after')
    def sequence_values(self) -> Self:
        if self.candidates != sorted(self.candidates):
            raise ValueError('candidates must be sorted')
        unique(self.candidates, 'candidate ID')
        if any(c not in self.candidates for c in self.remaining):
            raise ValueError('remaining choices must be candidates')
        unique(self.remaining, 'remaining choice')
        if self.previous is not None and self.previous not in self.candidates:
            raise ValueError('previous choice must be a candidate')
        return self


class SelectionState(Model):
    """Serializable state reset from an explicit performance seed."""

    seed: int = Field(strict=True, ge=0, lt=2**64)
    sequences: list[SelectionSequence] = Field(default_factory=list)
    note_on_counts: dict[Identifier, int] = Field(default_factory=dict)
    slot_sequence_positions: dict[Identifier, dict[Identifier, int]] = Field(
        default_factory=dict, exclude_if=lambda v: not v
    )
    articulations: dict[Identifier, Identifier | None] = Field(default_factory=dict)
    key_latches: dict[Identifier, dict[Identifier, StrictBool]] = Field(
        default_factory=dict, exclude_if=lambda v: not v
    )
    controls: dict[Identifier, dict[Identifier, Bipolar]] = Field(default_factory=dict)
    held_keys: dict[Identifier, dict[Identifier, NoteKey]] = Field(default_factory=dict)
    previous_keys: dict[Identifier, NoteKey] = Field(default_factory=dict)
    key_pressures: dict[Identifier, dict[int, UnitInterval]] = Field(
        default_factory=dict, exclude_if=lambda v: not v
    )

    @model_validator(mode='after')
    def unique_sequences(self) -> Self:
        if any(c < 0 for c in self.note_on_counts.values()):
            raise ValueError('note-on counts must not be negative')
        if any(
            p < 1 for v in self.slot_sequence_positions.values() for p in v.values()
        ):
            raise ValueError('slot sequence positions must be positive')
        unique(
            (
                (s.part, s.selection, s.trigger, s.key, tuple(s.candidates))
                for s in self.sequences
            ),
            'selection state partition',
        )
        return self


AdvanceSelection = Callable[
    [Selection, int, SelectionSequence], tuple[str, SelectionSequence]
]


def choose(
    selection: Selection,
    state: SelectionState,
    part: str,
    trigger: enums.TriggerKind,
    key: int,
    candidates: list[str],
    *,
    advance: AdvanceSelection | None = None,
) -> tuple[str, SelectionState]:
    """Choose one stable candidate and return its replacement state."""
    ordered = sorted(candidates)
    unique(ordered, 'candidate ID')
    if not ordered:
        raise ValueError('selection requires at least one candidate')
    sequence = next(
        (
            s
            for s in state.sequences
            if (s.part, s.selection, s.trigger, s.key, s.candidates)
            == (part, selection.name, trigger, key, ordered)
        ),
        SelectionSequence(
            part=part,
            selection=selection.name,
            trigger=trigger,
            key=key,
            candidates=ordered,
        ),
    )
    choice, next_sequence = (advance or _advance)(selection, state.seed, sequence)
    sequences = [s for s in state.sequences if s != sequence]
    sequences.append(next_sequence)
    return choice, state.model_copy(update={'sequences': sequences})


def _advance(
    selection: Selection, seed: int, sequence: SelectionSequence
) -> tuple[str, SelectionSequence]:
    candidates = sequence.candidates
    if selection.mode == enums.SelectionMode.cycle:
        choice = candidates[sequence.counter % len(candidates)]
        next_sequence = sequence.model_copy(update={'counter': sequence.counter + 1})
    elif selection.mode == enums.SelectionMode.random:
        choice = candidates[_index(seed, sequence, len(candidates), sequence.counter)]
        next_sequence = sequence.model_copy(update={'counter': sequence.counter + 1})
    else:
        remaining = sequence.remaining
        counter = sequence.counter
        if not remaining:
            remaining, counter = _shuffle(seed, sequence, counter)
        choice = remaining[0]
        next_sequence = sequence.model_copy(
            update={
                'counter': counter,
                'remaining': remaining[1:],
                'previous': choice,
            }
        )
    return choice, next_sequence


def random_range_value(
    seed: int,
    part: str,
    trigger_id: str | None,
    tick: int,
    ordinal: int,
) -> float:
    """Return the shared random condition value for one input event."""
    digest = sha256()
    for value in (
        'sample-random-range-v1',
        str(seed),
        part,
        trigger_id or '',
        str(tick),
        str(ordinal),
    ):
        encoded = value.encode()
        digest.update(len(encoded).to_bytes(4, 'big'))
        digest.update(encoded)
    return int.from_bytes(digest.digest()[:7], 'big') / 2**56


def _shuffle(
    seed: int, sequence: SelectionSequence, counter: int
) -> tuple[list[str], int]:
    candidates = sequence.candidates.copy()
    start = 0
    if len(candidates) > 1 and sequence.previous is not None:
        first_candidates = [c for c in candidates if c != sequence.previous]
        first = first_candidates[
            _index(seed, sequence, len(first_candidates), counter, sequence.previous)
        ]
        candidates.remove(first)
        candidates.insert(0, first)
        counter += 1
        start = 1
    for index in range(len(candidates) - 1, start, -1):
        swap = start + _index(seed, sequence, index - start + 1, counter)
        candidates[index], candidates[swap] = candidates[swap], candidates[index]
        counter += 1
    return candidates, counter


def _index(
    seed: int,
    sequence: SelectionSequence,
    bound: int,
    counter: int,
    excluded: str | None = None,
) -> int:
    values = (
        str(seed),
        sequence.part,
        sequence.selection,
        sequence.trigger.value,
        str(sequence.key),
        *sequence.candidates,
        str(counter),
        excluded or '',
    )
    limit = 1 << 256
    retry = 0
    while True:
        digest = sha256()
        for value in (*values, str(retry)):
            encoded = value.encode()
            digest.update(len(encoded).to_bytes(4, 'big'))
            digest.update(encoded)
        value = int.from_bytes(digest.digest(), 'big')
        acceptable = limit - limit % bound
        if value < acceptable:
            return value % bound
        retry += 1


class Choke(Model):
    group: Identifier
    mode: enums.ChokeMode
    fade_seconds: PositiveSeconds | None = None
    release_time_constant_seconds: Seconds | None = Field(
        default=None, allow_inf_nan=False, exclude_if=lambda v: v is None
    )

    @field_validator('release_time_constant_seconds', mode='before')
    @classmethod
    def portable_release_time_constant(
        cls, value: object, info: ValidationInfo
    ) -> object:
        if value is not None and info.context and info.context.get('portable'):
            return modulation_contract.scalar_quantity(value, 'seconds')
        return value

    @model_validator(mode='after')
    def fade_time_matches_mode(self) -> Self:
        if self.mode == enums.ChokeMode.fade:
            if self.fade_seconds is None:
                raise ValueError('fade requires fade_seconds')
        elif self.fade_seconds is not None:
            raise ValueError('fade_seconds is only allowed for fade')
        if (
            self.release_time_constant_seconds is not None
            and self.mode != enums.ChokeMode.release
        ):
            raise ValueError(
                'release_time_constant_seconds is only allowed for release'
            )
        return self


class VoicePolicy(Model):
    maximum_voices: int = Field(strict=True, gt=0)
    same_key: enums.SameKey = enums.SameKey.stack
    overflow: enums.VoiceOverflow = enums.VoiceOverflow.release_oldest


class VoicePool(Model):
    name: Identifier
    policy: VoicePolicy


class NoteVoicePool(Model):
    name: Identifier
    templates: list[Identifier] = Field(min_length=1)
    maximum_voices: int = Field(strict=True, gt=0)
    victim: enums.NoteVoiceVictim = enums.NoteVoiceVictim.oldest


class Sustain(Model):
    control: Identifier
    threshold: UnitInterval = Field(default=0.5, gt=0)

    def validate_control(self, declaration: ControlDeclaration) -> None:
        if declaration.polarity != Polarity.unipolar:
            raise ValueError('Sustain requires a unipolar control')

    def initially_pressed(self, declaration: ControlDeclaration) -> bool:
        self.validate_control(declaration)
        return declaration.default >= self.threshold


class KeySwitch(Model):
    key: NoteKey
    articulation: Identifier | None = None
    behavior: enums.KeyBehavior = enums.KeyBehavior.latched
    consume: StrictBool = True
    preserve_selection: StrictBool = Field(
        default=False, exclude_if=lambda value: not value
    )

    @model_validator(mode='after')
    def consistent_selection(self) -> Self:
        if self.preserve_selection and self.articulation is not None:
            raise ValueError(
                'A keyswitch cannot select an articulation and preserve selection'
            )
        return self


class ControlSwitch(Model):
    control: Identifier
    minimum_value: Bipolar
    maximum_value: Bipolar
    articulation: Identifier

    @model_validator(mode='after')
    def ordered_range(self) -> Self:
        if self.minimum_value > self.maximum_value:
            raise ValueError('minimum_value must not exceed maximum_value')
        return self


class ControlCondition(Model):
    """Inclusive eligibility range for a named control at an event boundary."""

    control: Identifier
    minimum_value: Bipolar = 0.0
    maximum_value: Bipolar = 1.0

    @model_validator(mode='after')
    def ordered_range(self) -> Self:
        if self.minimum_value > self.maximum_value:
            raise ValueError('minimum_value must not exceed maximum_value')
        return self


class KeyCondition(Model):
    """Require a key to be physically pressed or released in this part."""

    key: NoteKey
    pressed: StrictBool


class KeyLatchEdge(Model):
    key: NoteKey
    enabled: StrictBool


class KeyLatch(Model):
    """Set eligibility on articulation changes and physical key edges."""

    initially_enabled: StrictBool = False
    articulations: list[Identifier] = Field(
        default_factory=list,
        validation_alias=AliasChoices('articulations', 'articulation'),
        exclude_if=lambda value: not value,
    )
    press: list[KeyLatchEdge] = Field(default_factory=list)
    release: list[KeyLatchEdge] = Field(default_factory=list)

    @property
    def articulation(self) -> Identifier | None:
        """Return the single target for consumers of the earlier latch API."""
        return self.articulations[0] if len(self.articulations) == 1 else None

    @field_validator('articulations', mode='before')
    @classmethod
    def read_single_articulation(cls, value: object) -> object:
        if value is None:
            return []
        if isinstance(value, str):
            return [value]
        return value

    @model_validator(mode='after')
    def distinct_conditions(self) -> Self:
        unique(self.articulations, 'key latch articulations')
        unique((e.key for e in self.press), 'key latch press')
        unique((e.key for e in self.release), 'key latch release')
        return self


class ControlTrigger(ControlCondition):
    """Start a voice on a matching part-control message, without a note."""

    pitch_hz: Annotated[float, units.unit_validator('hertz')] = Field(
        strict=True, gt=0, allow_inf_nan=False
    )
    velocity: UnitInterval
    additional_ranges: list[ControlCondition] = Field(
        default_factory=list, exclude_if=lambda value: not value
    )
    value_change_only: StrictBool = Field(
        default=False, exclude_if=lambda value: not value
    )

    @property
    def ranges(self) -> list[ControlCondition]:
        return [self, *self.additional_ranges]

    @model_validator(mode='after')
    def distinct_controls(self) -> Self:
        unique((r.control for r in self.ranges), 'triggering control')
        return self


class Articulations(Model):
    ids: list[Identifier]
    default: Identifier | None = None
    keys: list[KeySwitch] = Field(default_factory=list)
    controls: list[ControlSwitch] = Field(default_factory=list)

    @model_validator(mode='after')
    def valid_switches(self) -> Self:
        unique(self.ids, 'articulation ID')
        unique((k.key for k in self.keys), 'keyswitch key')
        references = [
            self.default,
            *(k.articulation for k in self.keys),
            *(c.articulation for c in self.controls),
        ]
        if missing := {r for r in references if r is not None} - set(self.ids):
            raise ValueError(f'Unknown articulations: {sorted(missing)}')
        previous: ControlSwitch | None = None
        for switch in sorted(self.controls, key=lambda c: (c.control, c.minimum_value)):
            if (
                previous is not None
                and switch.control == previous.control
                and switch.minimum_value <= previous.maximum_value
            ):
                raise ValueError(
                    f'Overlapping articulation ranges for control {switch.control}'
                )
            previous = switch
        return self
