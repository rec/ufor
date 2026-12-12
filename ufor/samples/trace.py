"""Portable semantic actions for prepared sample-instrument performances."""

from collections import Counter
from collections.abc import Callable
from heapq import heappop, heappush
from typing import Annotated, Literal, NotRequired, Self, TypedDict

from pydantic import Field, model_validator
from reccy.configuration import units

from ..base import Identifier, Model, NoteKey, unique
from ..command_schedule import quantized_tick
from ..control import TempoMap
from ..events import (
    ControlChange,
    EnvelfoChange,
    KeyPressure,
    LFOChange,
    PerformanceEvent,
    Release,
    Trigger,
)
from ..instrument_trace import (
    ActiveTrigger,
    ActiveVoice,
    ControlObservation,
    Diagnostic,
    EnvelfoObservation,
    KeyPressureObservation,
    LFOObservation,
    LifecycleSnapshot,
    RetirementCause,
    TriggerContext,
    TriggerRelease,
    VoiceRetirement,
)
from ..instrument_trace import (
    VoiceStart as LifecycleVoiceStart,
)
from ..modulation import ParameterValue
from ..number import MAX_INTEGER, MAX_UNSIGNED
from ..voice_admission import NoteAdmission, VoiceAdmission, plan_retirements
from ..voice_release import (
    KeyRelease,
    PedalChange,
    ReleasePlan,
    ReleaseRequest,
    plan_release,
)
from ..voice_start import PrepareVoiceStart, oscillator_phase, prepare_values
from . import enums
from .controls import ControlDeclaration
from .instrument import (
    ResolvedSlotSettings,
    SampleInstrument,
    SampleSlot,
    Slot,
    resolve_slots,
)
from .processing import ChannelRoute, SamplerSoundSettings
from .selection import (
    AdvanceSelection,
    Articulations,
    ControlTrigger,
    SelectionState,
    Sustain,
    choose,
    random_range_value,
)
from .source import GeneratedSource, NoiseSource, PitchedGeneratedSource
from .variation import ResolvedVariation, Variation, resolve
from .window import SourceWindow


class CallbackAttack(Model):
    """Note-on facts for a voice that still occupies a renderer slot."""

    part: Identifier
    key: NoteKey
    velocity: float = Field(ge=0, le=1)


class CallbackVoice(Model):
    """A renderer allocation at a callback boundary."""

    voice_id: Identifier
    attack: CallbackAttack | None = None


class VoiceStart(LifecycleVoiceStart):
    velocity: float = Field(default=1, ge=0, le=1)
    slice: Identifier | None = Field(default=None, exclude_if=lambda v: v is None)
    start_frame: Annotated[int, units.unit_validator('frame')] | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    alignment_frames: Annotated[int, units.unit_validator('frame')] | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    source: GeneratedSource | None = Field(default=None, exclude_if=lambda v: v is None)
    noise_key: int | None = Field(
        default=None, strict=True, ge=0, lt=2**64, exclude_if=lambda v: v is None
    )
    oscillator_phase_cycles: float | None = Field(
        default=None,
        strict=True,
        ge=0,
        lt=1,
        allow_inf_nan=False,
        exclude_if=lambda v: v is None,
    )
    window: SourceWindow | None = Field(default=None, exclude_if=lambda v: v is None)
    channels: list[ChannelRoute]
    settings: SamplerSoundSettings
    parameters: list[ParameterValue] = Field(default_factory=list)
    variation: ResolvedVariation = ResolvedVariation()

    @model_validator(mode='after')
    def voice_source(self) -> Self:
        coordinates = (self.slice, self.start_frame, self.alignment_frames)
        if self.source is None and any(v is None for v in coordinates):
            raise ValueError('File voice starts require slice and frame coordinates')
        if self.source is not None and any(
            v is not None for v in (*coordinates, self.window)
        ):
            raise ValueError('Generated voice starts do not use file coordinates')
        if isinstance(self.source, NoiseSource) != (self.noise_key is not None):
            raise ValueError(
                'Noise starts require a stream key; other sources forbid it'
            )
        if self.oscillator_phase_cycles is not None and not (
            isinstance(self.source, PitchedGeneratedSource)
            and self.source.phase_cycles == 0
        ):
            raise ValueError(
                'Resolved random phase requires a zero-phase periodic source'
            )
        return self


Action = Annotated[
    VoiceStart
    | VoiceRetirement
    | TriggerContext
    | TriggerRelease
    | ControlObservation
    | KeyPressureObservation
    | LFOObservation
    | EnvelfoObservation
    | Diagnostic,
    Field(discriminator='kind'),
]


class SampleSnapshot(LifecycleSnapshot):
    selection: SelectionState


class SampleTrace(Model):
    seed: int = Field(strict=True, ge=0, lt=2**64)
    actions: list[Action] = Field(default_factory=list)
    snapshots: list[SampleSnapshot] = Field(default_factory=list)

    @model_validator(mode='after')
    def ordered_actions(self) -> Self:
        coordinates = [(a.tick, a.ordinal) for a in self.actions]
        if coordinates != sorted(coordinates):
            raise ValueError('trace actions must be ordered by tick and ordinal')
        unique(
            (a.voice_id for a in self.actions if isinstance(a, VoiceStart)),
            'voice ID',
        )
        return self


class EligibilityContext(TypedDict):
    """Event facts needed to evaluate slot eligibility."""

    trigger: enums.TriggerKind
    key: int | None
    velocity: float
    active_articulation: Identifier | None
    held_keys: list[int]
    previous_key: int | None
    controls: dict[Identifier, float]
    control_event: tuple[Identifier, float] | None
    note_on_count: int
    random_value: float
    key_pressure: NotRequired[float]
    control_value_changed: NotRequired[bool]
    slot_sequence_positions: NotRequired[dict[Identifier, int]]
    key_latches: NotRequired[dict[Identifier, bool]]


def matching_slots(slots: list[Slot], context: EligibilityContext) -> list[Slot]:
    """Filter slots in declaration order against resolved event facts."""
    kind, key, velocity = context['trigger'], context['key'], context['velocity']
    control_event = context['control_event']
    held_keys = set(context['held_keys'])
    pressure = context.get('key_pressure', 0)
    return [
        s
        for s in slots
        if (
            s.trigger == kind
            or kind == enums.TriggerKind.control
            and s.control_trigger is not None
        )
        and (key is None or s.mapping.lowest_key <= key <= s.mapping.highest_key)
        and (
            key is None
            or kind == enums.TriggerKind.control
            or s.mapping.minimum_velocity <= velocity <= s.mapping.maximum_velocity
        )
        and (
            kind != enums.TriggerKind.control
            or s.control_trigger is not None
            and (
                not s.control_trigger.value_change_only
                or context.get('control_value_changed', False)
            )
            and _matches_control_range(s.control_trigger, control_event)
        )
        and (not s.articulations or context['active_articulation'] in s.articulations)
        and all((c.key in held_keys) == c.pressed for c in s.key_conditions)
        and (
            s.key_latch is None
            or context.get('key_latches', {}).get(s.name, s.key_latch.initially_enabled)
        )
        and (s.previous_key is None or context['previous_key'] == s.previous_key)
        and (
            s.key_pressure is None
            or key is not None
            and s.key_pressure.minimum <= pressure <= s.key_pressure.maximum
        )
        and all(
            c.minimum_value <= context['controls'][c.control] <= c.maximum_value
            for c in s.control_conditions
        )
        and (
            s.sequence is None
            or s.sequence.position
            == (
                (context['note_on_count'] - 1) % s.sequence.length + 1
                if s.control_trigger is None
                else context.get('slot_sequence_positions', {}).get(s.name)
            )
        )
        and (s.random_range is None or s.random_range.contains(context['random_value']))
        and (
            kind
            not in (enums.TriggerKind.sustain_press, enums.TriggerKind.sustain_release)
            or s.mapping.event_key == key
        )
    ]


def _matches_control_range(
    trigger: ControlTrigger, event: tuple[Identifier, float] | None
) -> bool:
    return event is not None and any(
        r.control == event[0] and r.minimum_value <= event[1] <= r.maximum_value
        for r in trigger.ranges
    )


def prepare(
    instrument: SampleInstrument,
    events: list[PerformanceEvent],
    seed: int,
    *,
    tempo_map: TempoMap | None = None,
    sample_rate: int | None = None,
    eligible_slots: Callable[[EligibilityContext], list[Identifier]] | None = None,
    advance_selection: AdvanceSelection | None = None,
    admit_voices: Callable[[VoiceAdmission], list[VoiceRetirement]] = plan_retirements,
    release_plan: Callable[[ReleaseRequest], ReleasePlan] = plan_release,
    prepare_start: PrepareVoiceStart = prepare_values,
    slot_settings: Callable[
        [SampleInstrument], dict[Identifier, ResolvedSlotSettings]
    ] = resolve_slots,
    draw_random_range: Callable[
        [int, str, str | None, int, int], float
    ] = random_range_value,
    resolve_variation: Callable[
        [Variation, int, Identifier, Identifier | None, int, int, Identifier],
        ResolvedVariation,
    ] = resolve,
    validate_event: Callable[[PerformanceEvent], None] | None = None,
    prepare_keyswitches: Callable[
        [Articulations], dict[int, tuple[Identifier | None, bool]]
    ]
    | None = None,
    prepare_sustain: Callable[
        [Sustain, ControlDeclaration], bool
    ] = Sustain.initially_pressed,
) -> SampleTrace:
    """Resolve selection, linked takes, releases, and chokes without rendering.

    An optional eligibility evaluator returns matching slot names in declaration
    order. An optional selection evaluator advances a single take partition.
    The supplied draw functions resolve stateless event and per-voice values.
    A keyswitch preparer validates the latched profile and returns its lookup.
    This function owns event state and the order of partitions in snapshots.
    """
    instrument = SampleInstrument.model_validate(instrument.model_dump())
    if instrument.logical_release_checks_callback_attacks:
        raise ValueError('logical release requires renderer callback voice state')
    validate_event = validate_event or instrument.validate_event
    articulations = instrument.settings.articulations
    keyswitches: dict[int, tuple[Identifier | None, bool]] = {}
    preserving_keys: set[int] = set()
    if articulations is not None:
        preserving_keys = {k.key for k in articulations.keys if k.preserve_selection}
        if prepare_keyswitches is not None:
            keyswitches = prepare_keyswitches(articulations)
        elif articulations.controls:
            raise ValueError('control-driven articulations are unsupported')
        elif any(k.behavior != enums.KeyBehavior.latched for k in articulations.keys):
            raise ValueError('momentary keyswitches are unsupported')
        else:
            keyswitches = {
                k.key: (k.articulation, k.consume) for k in articulations.keys
            }
    events = sorted(events, key=lambda e: (e.tick, e.ordinal))
    unique(((e.tick, e.ordinal) for e in events), 'event coordinate')
    has_grid = any(
        isinstance(s, SampleSlot) and s.onset_grid is not None for s in instrument.slots
    )
    if has_grid and (
        tempo_map is None
        or type(sample_rate) is not int
        or not 0 < sample_rate <= MAX_INTEGER
    ):
        raise ValueError('Sampler onset grids require a host tempo map and sample rate')
    occupied = {e.tick: e.ordinal for e in events} if has_grid else {}
    pending: list[tuple[int, int, int, Identifier, Identifier]] = []
    onsets: dict[
        tuple[str, str], dict[tuple[int, int, int], tuple[Trigger, list[Slot]]]
    ] = {}
    actions: list[Action] = []
    state = SelectionState(seed=seed)
    voices: list[ActiveVoice] = []
    triggers: list[ActiveTrigger] = []
    latest_key_velocities: dict[tuple[Identifier, int], float] = {}
    sustain: dict[Identifier, bool] = {}
    next_voice = 0
    resolved_slots = slot_settings(instrument)
    pools = {p.name: p.policy for p in instrument.voice_pools}
    slot_pools = {s.name: s.voice_pool for s in instrument.slots}
    requires_admission = bool(
        pools
        or instrument.note_voice_pools
        or instrument.settings.voice_policy
        or any(s.chokes for s in instrument.slots)
    )
    slices = {s.name: s for s in instrument.slices}
    selections = {s.name: s for s in instrument.settings.selections}
    slots_by_name = {s.name: s for s in instrument.slots}
    key_latches = {
        s.name: s.key_latch for s in instrument.slots if s.key_latch is not None
    }
    track_held_keys = bool(key_latches) or any(
        s.key_conditions for s in instrument.slots
    )
    control_defaults = {n: c.default for n, c in instrument.settings.controls.items()}
    key_pressure_control = instrument.settings.key_pressure_control
    sustain_definition = instrument.settings.sustain
    initially_pressed = sustain_definition is not None and prepare_sustain(
        sustain_definition, instrument.settings.controls[sustain_definition.control]
    )
    playback_modes = {
        s.name: (s.playback.mode or instrument.settings.playback.mode)
        if isinstance(s, SampleSlot)
        else enums.PlaybackMode.while_held
        for s in instrument.slots
    }

    def controls_at(
        part: Identifier, event: PerformanceEvent
    ) -> dict[Identifier, float]:
        controls = control_defaults | state.controls.get(part, {})
        return controls | event.controls if isinstance(event, Trigger) else controls

    sequenced_control_slots = [
        s
        for s in instrument.slots
        if s.sequence is not None and s.control_trigger is not None
    ]

    def update_key_latches(part: Identifier, key: int, *, pressed: bool) -> None:
        nonlocal state
        if not key_latches:
            return
        previous = state.articulations.get(
            part, articulations.default if articulations is not None else None
        )
        switch = (
            keyswitches.get(key) if pressed and key not in preserving_keys else None
        )
        changed: dict[Identifier, bool] = {}
        for name, latch in key_latches.items():
            edges = latch.press if pressed else latch.release
            action = next((e.enabled for e in edges if e.key == key), None)
            if action is None and switch is not None:
                if switch[0] in latch.articulations:
                    action = True
                elif previous in latch.articulations:
                    action = False
            if action is not None:
                changed[name] = action
        if changed:
            state = state.model_copy(
                update={
                    'key_latches': state.key_latches
                    | {part: state.key_latches.get(part, {}) | changed}
                }
            )

    def selected_slots(
        part: Identifier,
        kind: enums.TriggerKind,
        key: int | None,
        velocity: float,
        event: PerformanceEvent,
        *,
        control_value_changed: bool = False,
        without_attack: bool = False,
    ) -> list[Slot]:
        nonlocal state
        active = (
            state.articulations.get(part, articulations.default)
            if articulations is not None
            else None
        )
        context = EligibilityContext(
            trigger=kind,
            key=key,
            velocity=velocity,
            active_articulation=active,
            held_keys=list(state.held_keys.get(part, {}).values()),
            key_latches=state.key_latches.get(part, {}),
            previous_key=state.previous_keys.get(part),
            controls=controls_at(part, event),
            control_event=(event.control, event.value)
            if isinstance(event, ControlChange)
            else (key_pressure_control, event.value)
            if isinstance(event, KeyPressure) and key_pressure_control is not None
            else None,
            control_value_changed=control_value_changed,
            note_on_count=state.note_on_counts.get(part, 0),
            random_value=draw_random_range(
                seed,
                part,
                getattr(event, 'trigger_id', None),
                event.tick,
                event.ordinal,
            ),
            key_pressure=(
                state.key_pressures.get(part, {}).get(key, 0) if key is not None else 0
            ),
        )
        if sequenced_control_slots and kind in (
            enums.TriggerKind.start,
            enums.TriggerKind.control,
        ):
            positions = state.slot_sequence_positions.get(part, {}).copy()
            for slot in sequenced_control_slots:
                assert slot.sequence is not None and slot.control_trigger is not None
                if (
                    kind == enums.TriggerKind.start
                    and slot.trigger == kind
                    and key is not None
                    and slot.mapping.lowest_key <= key <= slot.mapping.highest_key
                    or kind == enums.TriggerKind.control
                    and (
                        key is None
                        or slot.mapping.lowest_key <= key <= slot.mapping.highest_key
                    )
                    and _matches_control_range(
                        slot.control_trigger, context['control_event']
                    )
                    and (
                        slot.random_range is None
                        or slot.random_range.contains(context['random_value'])
                    )
                ):
                    positions[slot.name] = (
                        positions.get(slot.name, 0) % slot.sequence.length + 1
                    )
            context['slot_sequence_positions'] = positions
            if positions:
                state = state.model_copy(
                    update={
                        'slot_sequence_positions': state.slot_sequence_positions
                        | {part: positions}
                    }
                )
        eligible = (
            matching_slots(instrument.slots, context)
            if eligible_slots is None
            else [slots_by_name[n] for n in eligible_slots(context)]
        )
        if without_attack:
            eligible = [s for s in eligible if s.logical_release_without_attack]
        selected = [s for s in eligible if resolved_slots[s.name].selection is None]
        for selection in selections.values():
            candidates = [
                s
                for s in eligible
                if resolved_slots[s.name].selection == selection.name
            ]
            if candidates:
                assert key is not None
                choice, state = choose(
                    selection,
                    state,
                    part,
                    kind,
                    key,
                    sorted({s.take or s.name for s in candidates}),
                    advance=advance_selection,
                )
                selected.extend(s for s in candidates if (s.take or s.name) == choice)
        return selected

    def retire(
        voice: ActiveVoice,
        event: PerformanceEvent,
        cause: RetirementCause,
        action: Literal['release', 'stop', 'fade'],
        fade_seconds: float | None = None,
    ) -> None:
        actions.append(
            VoiceRetirement(
                tick=event.tick,
                ordinal=event.ordinal,
                voice_id=voice.voice_id,
                cause=cause,
                action=action,
                fade_seconds=fade_seconds,
            )
        )
        voices.remove(voice)

    def start_slots(
        slots: list[Slot],
        event: PerformanceEvent,
        part: Identifier,
        trigger_id: Identifier | None,
        key: int | None,
        pitch_hz: float | None = None,
        velocity: float = 1,
        *,
        dispatch: tuple[int, int] | None = None,
    ) -> None:
        nonlocal next_voice
        tick, ordinal = dispatch or (event.tick, event.ordinal)
        window_values = (
            controls_at(part, event)
            if any(
                isinstance(s, SampleSlot)
                and s.source_window is not None
                and s.source_window.captures_onset
                for s in slots
            )
            else {}
        )
        playable: list[tuple[Slot, SourceWindow | None]] = []
        for slot in slots:
            window = None
            if (
                isinstance(slot, SampleSlot)
                and slot.source_window is not None
                and slot.source_window.captures_onset
            ):
                window = slot.source_window.capture(
                    slices[slot.slice],
                    slot.playback.direction or instrument.settings.playback.direction,
                    instrument.settings.controls,
                    window_values,
                )
                if window is None:
                    continue
            playable.append((slot, window))
        if slots and requires_admission:
            retirements = admit_voices(
                VoiceAdmission(
                    tick=tick,
                    ordinal=ordinal,
                    part=part,
                    key=key,
                    voices=voices,
                    chokes=[
                        c
                        for s in slots
                        if not (
                            instrument.suppress_delayed_release_chokes
                            and s.trigger == enums.TriggerKind.logical_release
                            and isinstance(event, ControlChange)
                        )
                        for c in s.chokes
                    ],
                    count=len(playable),
                    policy=instrument.settings.voice_policy
                    if any(
                        s.trigger
                        in (enums.TriggerKind.start, enums.TriggerKind.control)
                        for s, _ in playable
                    )
                    else None,
                    pool_counts=dict(
                        Counter(
                            s.voice_pool
                            for s, _ in playable
                            if s.voice_pool is not None
                        )
                    ),
                    pools=pools,
                    pool_by_template=slot_pools,
                    note_admission=NoteAdmission(
                        velocity=event.velocity,
                        velocities={
                            t.trigger_id: t.velocity for t in triggers if t.part == part
                        },
                        incoming=[s.name for s, _ in playable],
                        pools=instrument.note_voice_pools,
                    )
                    if instrument.note_voice_pools and isinstance(event, Trigger)
                    else None,
                )
            )
            if retirements:
                actions.extend(retirements)
                retired = {r.voice_id for r in retirements}
                voices[:] = [v for v in voices if v.voice_id not in retired]
        for slot, window in playable:
            voice_velocity = event.velocity if isinstance(event, Trigger) else velocity
            voice_pitch = event.pitch_hz if isinstance(event, Trigger) else pitch_hz
            if (
                isinstance(event, (ControlChange, KeyPressure))
                and trigger_id is None
                and slot.control_trigger is not None
            ):
                voice_velocity = slot.control_trigger.velocity
                voice_pitch = slot.control_trigger.pitch_hz
            voice_id = f'voice-{next_voice}'
            next_voice += 1
            source = None if isinstance(slot, SampleSlot) else slot.source
            voice_pitch, envelfo_key, noise_key = prepare_start(
                seed, voice_id, voice_pitch, 0.0, isinstance(source, NoiseSource)
            )
            sample_slice = slices[slot.slice] if isinstance(slot, SampleSlot) else None
            resolved_variation = resolve_variation(
                slot.variation,
                seed,
                part,
                trigger_id,
                event.tick,
                event.ordinal,
                (
                    slot.take
                    if trigger_id is not None and slot.take is not None
                    else slot.name
                ),
            )
            actions.append(
                VoiceStart(
                    tick=tick,
                    ordinal=ordinal,
                    voice_id=voice_id,
                    part=part,
                    trigger_id=trigger_id,
                    template=slot.name,
                    key=key,
                    velocity=voice_velocity,
                    pitch_hz=voice_pitch,
                    slice=sample_slice.name if sample_slice is not None else None,
                    start_frame=sample_slice.start_frame + slot.alignment_frames
                    if sample_slice is not None
                    else None,
                    alignment_frames=slot.alignment_frames
                    if sample_slice is not None
                    else None,
                    source=source,
                    noise_key=noise_key,
                    oscillator_phase_cycles=oscillator_phase(seed, voice_id)
                    if not isinstance(slot, SampleSlot) and slot.random_phase
                    else None,
                    window=window,
                    channels=slot.channels,
                    settings=resolved_slots[slot.name].settings,
                    variation=resolved_variation,
                    envelfo_key=envelfo_key,
                )
            )
            voices.append(
                ActiveVoice(
                    voice_id=voice_id,
                    part=part,
                    trigger_id=trigger_id,
                    template=slot.name,
                    key=key,
                    template_trigger=slot.trigger,
                    choke_group=slot.choke_group,
                )
            )

    def queue_onset(event: Trigger, selected: list[Slot]) -> None:
        groups: dict[int, list[Slot]] = {}
        for slot in selected:
            tick = event.tick
            if isinstance(slot, SampleSlot) and (grid := slot.onset_grid) is not None:
                assert tempo_map is not None and sample_rate is not None
                due = quantized_tick(
                    tempo_map,
                    sample_rate,
                    event.tick,
                    grid.period_beats,
                    grid.offset_beats,
                )
                if due is None:
                    continue
                tick = due
            groups.setdefault(tick, []).append(slot)
        for tick, slots in groups.items():
            if tick == event.tick:
                start_slots(slots, event, event.part, event.trigger_id, event.key)
            else:
                owner = (event.part, event.trigger_id)
                position = (tick, event.tick, event.ordinal)
                onsets.setdefault(owner, {})[position] = (event, slots)
                heappush(pending, (*position, *owner))

    def flush_pending(before: int | None) -> None:
        while pending and (before is None or pending[0][0] < before):
            tick, start, order, part, identity = heappop(pending)
            owner = (part, identity)
            # A release invalidates the whole occurrence. Reusing its ID
            # cannot match the original event coordinate.
            entries = onsets.get(owner)
            if (
                not entries
                or (queued := entries.pop((tick, start, order), None)) is None
            ):
                continue
            event, slots = queued
            if not entries:
                del onsets[owner]
            ordinal = occupied.get(tick, -1) + 1
            if ordinal > MAX_UNSIGNED:
                raise ValueError(
                    'scheduled event ordinal exceeds the unsigned 64-bit range'
                )
            occupied[tick] = ordinal
            start_slots(
                slots,
                event,
                event.part,
                event.trigger_id,
                event.key,
                dispatch=(tick, ordinal),
            )

    def start_sustain(
        kind: enums.TriggerKind, event: ControlChange, part: Identifier
    ) -> None:
        keys = {
            s.mapping.event_key
            for s in instrument.slots
            if s.trigger == kind and s.mapping.event_key is not None
        }
        for key in sorted(keys):
            start_slots(
                selected_slots(part, kind, key, event.value, event),
                event,
                part,
                None,
                key,
                velocity=event.value,
            )

    def update_trigger(trigger: ActiveTrigger, **changes: object) -> ActiveTrigger:
        updated = trigger.model_copy(update=changes)
        triggers[triggers.index(trigger)] = updated
        return updated

    def start_voices(trigger: ActiveTrigger) -> list[ActiveVoice]:
        return [
            voice
            for voice in voices
            if voice.part == trigger.part
            and voice.trigger_id == trigger.trigger_id
            and voice.template_trigger == enums.TriggerKind.start
        ]

    def release_logically(index: int, event: PerformanceEvent) -> None:
        trigger = triggers[index]
        velocity = trigger.release_velocity
        if velocity is None:
            velocity = trigger.velocity
        has_attack = bool(start_voices(trigger))
        if instrument.logical_release_at_note_off:
            selected = [
                slots_by_name[n]
                for n in trigger.logical_release_templates
                if has_attack or slots_by_name[n].logical_release_without_attack
            ]
        else:
            selected = selected_slots(
                trigger.part,
                enums.TriggerKind.logical_release,
                trigger.key,
                velocity,
                event,
                without_attack=not has_attack,
            )
        start_slots(
            selected,
            event,
            trigger.part,
            trigger.trigger_id,
            trigger.key,
            trigger.pitch_hz,
            velocity=velocity,
        )
        for voice in start_voices(trigger):
            if playback_modes[voice.template] != enums.PlaybackMode.one_shot:
                retire(voice, event, RetirementCause.logical_release, 'release')
        update_trigger(trigger, logical_released=True)

    for event in events:
        flush_pending(event.tick)
        validate_event(event)
        if isinstance(event, LFOChange):
            actions.append(
                LFOObservation(
                    tick=event.tick,
                    ordinal=event.ordinal,
                    name=event.name,
                    action=event.action,
                    rate=event.rate,
                    position=event.position,
                    offset=event.offset,
                )
            )
        elif isinstance(event, EnvelfoChange):
            actions.append(
                EnvelfoObservation(
                    tick=event.tick,
                    ordinal=event.ordinal,
                    name=event.name,
                    target=event.target,
                    op=event.op,
                    part=event.part,
                    trigger_id=event.trigger_id,
                    action=event.action,
                    position=event.position,
                    offset=event.offset,
                )
            )
        elif isinstance(event, KeyPressure):
            state = state.model_copy(
                update={
                    'key_pressures': state.key_pressures
                    | {
                        event.part: state.key_pressures.get(event.part, {})
                        | {event.key: event.value}
                    }
                }
            )
            if key_pressure_control is not None:
                actions.append(
                    KeyPressureObservation(
                        tick=event.tick,
                        ordinal=event.ordinal,
                        part=event.part,
                        key=event.key,
                        control=key_pressure_control,
                        value=event.value,
                    )
                )
                start_slots(
                    selected_slots(
                        event.part,
                        enums.TriggerKind.control,
                        event.key,
                        1,
                        event,
                        control_value_changed=True,
                    ),
                    event,
                    event.part,
                    None,
                    None,
                )
        elif isinstance(event, ControlChange):
            control_value_changed = False
            actions.append(
                ControlObservation(
                    tick=event.tick,
                    ordinal=event.ordinal,
                    control=event.control,
                    value=event.value,
                    scope=event.scope,
                    part=event.part,
                    trigger_id=event.trigger_id,
                )
            )
            if event.scope == 'part' and event.part is not None:
                previous = state.controls.get(event.part, {}).get(
                    event.control, control_defaults.get(event.control)
                )
                control_value_changed = event.value != previous
                state = state.model_copy(
                    update={
                        'controls': state.controls
                        | {
                            event.part: state.controls.get(event.part, {})
                            | {event.control: event.value}
                        }
                    }
                )
            if (
                sustain_definition is not None
                and event.scope == 'part'
                and event.control == sustain_definition.control
                and event.part is not None
            ):
                part = event.part
                plan = release_plan(
                    ReleaseRequest(
                        triggers=triggers,
                        event=PedalChange(
                            part=part,
                            was_pressed=sustain.get(part, initially_pressed),
                            value=event.value,
                            threshold=sustain_definition.threshold,
                        ),
                    )
                )
                assert plan.sustain_pressed is not None
                sustain[part] = plan.sustain_pressed
                for index in plan.logical_indices:
                    release_logically(index, event)
                if plan.sustain_trigger is not None:
                    start_sustain(plan.sustain_trigger, event, part)
            if event.scope == 'part' and event.part is not None:
                start_slots(
                    selected_slots(
                        event.part,
                        enums.TriggerKind.control,
                        None,
                        1,
                        event,
                        control_value_changed=control_value_changed,
                    ),
                    event,
                    event.part,
                    None,
                    None,
                )
        elif isinstance(event, Release):
            onsets.pop((event.part, event.trigger_id), None)
            plan = release_plan(
                ReleaseRequest(
                    triggers=triggers,
                    event=KeyRelease(
                        part=event.part,
                        trigger_id=event.trigger_id,
                        sustain_pressed=sustain.get(event.part, initially_pressed),
                    ),
                )
            )
            if plan.unknown_release:
                actions.append(
                    Diagnostic(
                        tick=event.tick,
                        ordinal=event.ordinal,
                        code='unknown-release',
                        message=f'No active trigger {event.trigger_id}',
                    )
                )
            elif plan.physical_index is not None:
                trigger = triggers[plan.physical_index]
                update_key_latches(trigger.part, trigger.key, pressed=False)
                actions.append(
                    TriggerRelease(
                        tick=event.tick,
                        ordinal=event.ordinal,
                        part=event.part,
                        trigger_id=event.trigger_id,
                    )
                )
                if track_held_keys:
                    held = dict(state.held_keys.get(trigger.part, {}))
                    held.pop(trigger.trigger_id, None)
                    state = state.model_copy(
                        update={'held_keys': state.held_keys | {trigger.part: held}}
                    )
                release_velocity = latest_key_velocities.get(
                    (trigger.part, trigger.key)
                )
                velocity = (
                    trigger.velocity if release_velocity is None else release_velocity
                )
                trigger = update_trigger(
                    trigger, physically_released=True, release_velocity=release_velocity
                )
                has_attack = bool(start_voices(trigger))
                if instrument.logical_release_at_note_off:
                    trigger = update_trigger(
                        trigger,
                        logical_release_templates=[
                            s.name
                            for s in selected_slots(
                                trigger.part,
                                enums.TriggerKind.logical_release,
                                trigger.key,
                                velocity,
                                event,
                                without_attack=not has_attack,
                            )
                        ],
                    )
                if has_attack or (
                    instrument.physical_release_without_attack
                    and not keyswitches.get(trigger.key, (None, False))[1]
                ):
                    start_slots(
                        selected_slots(
                            trigger.part,
                            enums.TriggerKind.release,
                            trigger.key,
                            velocity,
                            event,
                        ),
                        event,
                        trigger.part,
                        trigger.trigger_id,
                        trigger.key,
                        trigger.pitch_hz,
                        velocity=velocity,
                    )
                for index in plan.logical_indices:
                    release_logically(index, event)
        elif isinstance(event, Trigger):
            consume = False
            update_key_latches(event.part, event.key, pressed=True)
            if (switch := keyswitches.get(event.key)) is not None:
                articulation, consume = switch
                if event.key not in preserving_keys:
                    state = state.model_copy(
                        update={
                            'articulations': state.articulations
                            | {event.part: articulation}
                        }
                    )
            previous = next(
                (
                    t
                    for t in triggers
                    if (t.part, t.trigger_id) == (event.part, event.trigger_id)
                ),
                None,
            )
            if previous is not None:
                if not previous.logical_released or any(
                    (v.part, v.trigger_id) == (event.part, event.trigger_id)
                    for v in voices
                ):
                    raise ValueError('trigger ID is still active in this part')
                triggers.remove(previous)
            if track_held_keys:
                state = state.model_copy(
                    update={
                        'held_keys': state.held_keys
                        | {
                            event.part: state.held_keys.get(event.part, {})
                            | {event.trigger_id: event.key}
                        }
                    }
                )
            onset_controls = control_defaults | event.controls
            if key_pressure_control is not None:
                onset_controls[key_pressure_control] = state.key_pressures.get(
                    event.part, {}
                ).get(event.key, 0)
            actions.append(
                TriggerContext(
                    tick=event.tick,
                    ordinal=event.ordinal,
                    part=event.part,
                    trigger_id=event.trigger_id,
                    velocity=event.velocity,
                    controls=onset_controls,
                    key=event.key if key_pressure_control is not None else None,
                )
            )
            if any(
                s.sequence is not None and s.control_trigger is None
                for s in instrument.slots
            ):
                counts = state.note_on_counts | {
                    event.part: state.note_on_counts.get(event.part, 0) + 1
                }
                state = state.model_copy(update={'note_on_counts': counts})
            selected = (
                []
                if consume
                else selected_slots(
                    event.part,
                    enums.TriggerKind.start,
                    event.key,
                    event.velocity,
                    event,
                )
            )
            if instrument.release_velocity_from_latest_key and not consume:
                latest_key_velocities[event.part, event.key] = event.velocity
            triggers.append(
                ActiveTrigger(
                    part=event.part,
                    trigger_id=event.trigger_id,
                    key=event.key,
                    velocity=event.velocity,
                    pitch_hz=event.pitch_hz,
                    templates=[slot.name for slot in selected],
                )
            )
            if has_grid:
                queue_onset(event, selected)
            else:
                start_slots(selected, event, event.part, event.trigger_id, event.key)
            if any(s.previous_key is not None for s in instrument.slots):
                state = state.model_copy(
                    update={
                        'previous_keys': state.previous_keys | {event.part: event.key}
                    }
                )
    flush_pending(None)
    position = (events[-1].tick, events[-1].ordinal) if events else (0, 0)
    if actions:
        position = max(position, (actions[-1].tick, actions[-1].ordinal))
    return SampleTrace(
        seed=seed,
        actions=actions,
        snapshots=[
            SampleSnapshot(
                tick=position[0],
                ordinal=position[1],
                selection=state,
                voices=voices,
                triggers=triggers,
            )
        ],
    )
