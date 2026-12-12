"""Mono, sample-synchronous modular instruments and independent stream patches."""

from dataclasses import dataclass
from enum import StrEnum, auto
from heapq import heapify, heappop, heappush
from math import isfinite
from typing import Annotated, ClassVar, Literal, Self

from pydantic import Field, ValidationInfo, model_validator

from .base import (
    Bipolar,
    FiniteScalar,
    Identifier,
    Model,
    Positive,
    UnitInterval,
    unique,
)
from .number import MAX_INTEGER
from .samples.controls import ControlDeclaration
from .score import Score

Jack = FiniteScalar | Identifier
Count = Annotated[int, Field(strict=True, gt=0, le=MAX_INTEGER)]


class Module(Model):
    name: Identifier
    jacks: ClassVar[dict[str, str]] = {}
    output_unit: ClassVar[str] = 'signal'


class Note(Module):
    kind: Literal['note_pitch', 'note_gate', 'note_on']


class Noise(Module):
    kind: Literal['noise']


class ModularControl(Module):
    kind: Literal['control']
    control: Identifier
    scope: Literal['part', 'trigger'] = 'part'


class Generator(Module):
    kind: Literal['generator']
    binding: Identifier


class AudioInput(Module):
    kind: Literal['audio_input']
    port: Identifier


class ModularOscillator(Module):
    kind: Literal['sine', 'saw']
    frequency_hz: Jack
    jacks = {'frequency_hz': 'hz'}


class WaveguideModel(StrEnum):
    PLUCK = auto()
    BOW = auto()
    REED = auto()
    FLUTE = auto()
    BRASS = auto()


class Waveguide(Module):
    kind: Literal['waveguide']
    model: WaveguideModel
    frequency_hz: Jack
    drive: Jack
    pressure: Jack = 0.5
    position: Jack = 0.25
    damping: Jack = 0.5
    stiffness: Jack = 0
    decay_seconds: Jack = 3
    jacks = dict(
        frequency_hz='hz',
        drive='dimensionless',
        pressure='signal',
        position='signal',
        damping='signal',
        stiffness='signal',
        decay_seconds='signal',
    )


class Spectral(Module):
    kind: Literal['spectral']
    frames: list[list[FiniteScalar]] = Field(min_length=1)
    morph_frames: list[list[FiniteScalar]] | None = Field(
        default=None, exclude_if=lambda v: v is None
    )
    source_rate: Count
    reference_hz: Positive
    frequency_hz: Jack
    position: Jack = 0
    morph: Jack = 0
    tilt: Jack = 0
    phase_speed: Jack = 1
    jacks = dict(
        frequency_hz='hz',
        position='signal',
        morph='signal',
        tilt='signal',
        phase_speed='signal',
    )

    @model_validator(mode='after')
    def spectra(self) -> Self:
        if self.morph_frames == []:
            raise ValueError(f'{self.name}: empty morph bank')
        for frames in (self.frames, self.morph_frames or []):
            for frame in frames:
                if len(frame) != 1539 or min(frame[::3]) < 0 or min(frame[1::3]) < 0:
                    raise ValueError(
                        f'{self.name}: expected 513 magnitude, Hz and phase triples'
                    )
        return self


class Scanned(Module):
    kind: Literal['scanned']
    shape: list[Bipolar] = Field(min_length=3, max_length=256)
    path: list[Annotated[int, Field(strict=True, ge=0)]] | None = Field(
        default=None, min_length=2, max_length=256, exclude_if=lambda v: v is None
    )
    frequency_hz: Jack
    mass: Jack = 1
    tension: Jack = 0.1
    damping: Jack = 0.1
    input: Jack = 0
    jacks = dict(
        frequency_hz='hz',
        mass='signal',
        tension='signal',
        damping='signal',
        input='dimensionless',
    )

    @model_validator(mode='after')
    def indices(self) -> Self:
        if self.path and max(self.path) >= len(self.shape):
            raise ValueError(f'{self.name}: scan path outside ring')
        return self


class PhaseDistortion(Module):
    kind: Literal['phase_distortion']
    frequency_hz: Jack
    breakpoint: Jack = 0.5
    depth: Jack = 1
    resonance: Jack = 1
    jacks = dict(
        frequency_hz='hz', breakpoint='signal', depth='signal', resonance='signal'
    )


class Stochastic(Module):
    kind: Literal['stochastic']
    frequency_hz: Jack
    amplitude_drift: Jack = 0
    time_drift: Jack = 0
    free: bool = Field(False, strict=True)
    gaussian: bool = Field(False, strict=True)
    points: int = Field(2, strict=True, ge=2, le=64)
    jacks = dict(frequency_hz='hz', amplitude_drift='signal', time_drift='signal')


class ModalResonator(Module):
    kind: Literal['modal_resonator']
    input: Jack
    frequency_hz: Jack
    decay_seconds: Jack
    jacks = dict(input='dimensionless', frequency_hz='hz', decay_seconds='signal')


class Formant(Module):
    kind: Literal['formant']
    input: Jack
    frequency_hz: Jack
    bandwidth_hz: Jack
    jacks = dict(input='signal', frequency_hz='hz', bandwidth_hz='hz')


class Harmonic(Module):
    kind: Literal['harmonic']
    frequency_hz: Jack
    ratio: Jack = 1
    detune_cents: Jack = 0
    drift_cents: Jack = 0
    phase: UnitInterval = 0
    jacks = dict(
        frequency_hz='hz', ratio='signal', detune_cents='cents', drift_cents='cents'
    )


class Wavetable(Module):
    kind: Literal['wavetable']
    frequency_hz: Jack
    position: Jack = 0
    cycles: list[list[FiniteScalar]] = Field(min_length=1, max_length=256)
    jacks = dict(frequency_hz='hz', position='signal')

    @model_validator(mode='after')
    def lengths(self) -> Self:
        size = len(self.cycles[0])
        if not 2 <= size <= 2048 or any(len(c) != size for c in self.cycles):
            raise ValueError(f'{self.name}: expected equal cycles of 2 to 2048 samples')
        return self


class Granular(Module):
    kind: Literal['granular']
    samples: list[FiniteScalar] = Field(min_length=1)
    reference_hz: Positive
    frequency_hz: Jack
    position: Jack
    freeze: Jack = 0
    duration_seconds: Jack = 0.1
    density_hz: Jack = 20
    jacks = dict(
        frequency_hz='hz',
        position='signal',
        freeze='signal',
        duration_seconds='signal',
        density_hz='hz',
    )


class ModularAffine(Module):
    kind: Literal['affine']
    input: Jack
    scale: FiniteScalar = 1
    offset: FiniteScalar = 0
    unit: Literal['signal', 'hz', 'cents', 'gain'] = 'signal'
    jacks = {'input': 'dimensionless'}


class Lowpass(Module):
    kind: Literal['lowpass']
    input: Jack
    cutoff_hz: Jack
    jacks = {'input': 'signal', 'cutoff_hz': 'hz'}


class Pitch(Module):
    kind: Literal['pitch']
    base_hz: Jack
    cents: Jack = 0
    jacks = {'base_hz': 'hz', 'cents': 'cents'}
    output_unit = 'hz'


class ModularSum(Module):
    kind: Literal['sum']
    a: Jack
    b: Jack
    jacks = {'a': 'signal', 'b': 'signal'}


class ModularProduct(Module):
    kind: Literal['product']
    input: Jack
    gain: Jack
    jacks = {'input': 'signal', 'gain': 'gain'}


class ModularThreshold(Module):
    kind: Literal['threshold']
    input: Jack
    lower: FiniteScalar
    upper: FiniteScalar
    jacks = {'input': 'signal'}
    output_unit = 'gate'

    @model_validator(mode='after')
    def window(self) -> Self:
        if self.lower >= self.upper:
            raise ValueError(f'{self.name}: lower must be below upper')
        return self


class ModularLatch(Module):
    kind: Literal['latch']
    input: Jack
    gate: Jack
    jacks = {'input': 'signal', 'gate': 'gate'}


class ModularSlew(Module):
    kind: Literal['slew']
    input: Jack
    rise: FiniteScalar = Field(ge=0)
    fall: FiniteScalar = Field(ge=0)
    jacks = {'input': 'signal'}


class ModularQuantize(Module):
    kind: Literal['quantize']
    input: Jack
    step: FiniteScalar = Field(gt=0)
    origin: FiniteScalar = 0
    jacks = {'input': 'signal'}


class ModularGate(Module):
    kind: Literal['and', 'or']
    a: Jack
    b: Jack
    jacks = {'a': 'gate', 'b': 'gate'}
    output_unit = 'gate'


class Invert(Module):
    kind: Literal['not']
    gate: Jack
    jacks = {'gate': 'gate'}
    output_unit = 'gate'


class ModularPulse(Module):
    kind: Literal['pulse']
    gate: Jack
    frames: Count
    jacks = {'gate': 'gate'}
    output_unit = 'gate'


class ModularClock(Module):
    kind: Literal['clock']
    period_frames: Count
    subdivisions: Count = 1
    output_unit = 'gate'

    def edge_frame(self, index: int) -> int:
        """Absolute frame of the zero-based clock edge."""
        frame = index * self.period_frames // self.subdivisions
        if not 0 <= frame <= MAX_INTEGER:
            raise ValueError('Clock edge outside the frame timeline')
        return frame

    @model_validator(mode='after')
    def edges(self) -> Self:
        if self.subdivisions > self.period_frames // 2:
            raise ValueError(f'{self.name}: clock needs a low frame between edges')
        return self


class Delay(Module):
    kind: Literal['delay']
    input: Jack
    jacks = {'input': 'signal'}


Node = Annotated[
    Note
    | Noise
    | ModularControl
    | Generator
    | AudioInput
    | ModularOscillator
    | Waveguide
    | Spectral
    | Scanned
    | PhaseDistortion
    | Stochastic
    | ModalResonator
    | Formant
    | Harmonic
    | Wavetable
    | Granular
    | ModularAffine
    | Lowpass
    | Pitch
    | ModularSum
    | ModularProduct
    | ModularThreshold
    | ModularLatch
    | ModularSlew
    | ModularQuantize
    | ModularGate
    | Invert
    | ModularPulse
    | ModularClock
    | Delay,
    Field(discriminator='kind'),
]


@dataclass(frozen=True)
class Schedule:
    order: tuple[int, ...]
    delays: tuple[int, ...]
    inputs: tuple[dict[str, int | float], ...]
    outputs: dict[str, int]


class ModularPatch(Model):
    modules: list[Node] = Field(min_length=1)
    outputs: dict[Identifier, Identifier] = Field(min_length=1)

    def records(self) -> int:
        return 1 + len(self.outputs) + sum(1 + len(m.jacks) for m in self.modules)

    def prepare(self, sample_rate: int | None = None) -> Schedule:
        if sample_rate is not None and sample_rate <= 0:
            raise ValueError('Sample rate must be positive')
        unique((m.name for m in self.modules), 'module')
        indices = {m.name: i for i, m in enumerate(self.modules)}

        def resolve(name: str, unit: str, path: str) -> int:
            if name not in indices:
                raise ValueError(f'{path}: unknown module {name}')
            index = indices[name]
            source = self.modules[index]
            actual = _unit(source)
            if actual != unit and not (
                unit == 'dimensionless' and actual in ('signal', 'gate')
            ):
                raise ValueError(f'{path}: expected {unit}, got {actual} from {name}')
            return index

        inputs: list[dict[str, int | float]] = []
        delays: list[int] = []
        pending = [0] * len(self.modules)
        readers: list[list[int]] = [[] for _ in self.modules]
        for i, module in enumerate(self.modules):
            if (
                isinstance(module, Waveguide)
                and sample_rate is not None
                and sample_rate > 768000
            ):
                raise ValueError(f'{module.name}: waveguide rate exceeds 768000 Hz')
            row: dict[str, int | float] = {}
            inputs.append(row)
            if isinstance(module, Delay):
                delays.append(i)
            for jack, unit in module.jacks.items():
                value = getattr(module, jack)
                path = f'{module.name}.{jack}'
                if isinstance(value, str):
                    index = resolve(value, unit, path)
                    source = self.modules[index]
                    if isinstance(source, ModularAffine):
                        if isinstance(source.input, float) or source.scale == 0:
                            x = source.input if isinstance(source.input, float) else 0
                            _domain(
                                module,
                                jack,
                                source.offset + source.scale * x,
                                sample_rate,
                                path,
                            )
                    row[jack] = index
                    if not isinstance(module, Delay) and not isinstance(
                        self.modules[index], Delay
                    ):
                        pending[i] += 1
                        readers[index].append(i)
                else:
                    if unit == 'gate' and value not in (0, 1):
                        raise ValueError(f'{path}: expected gate 0 or 1')
                    _domain(module, jack, value, sample_rate, path)
                    row[jack] = float(value)
        outputs = {
            k: resolve(v, 'signal', f'output {k}') for k, v in self.outputs.items()
        }
        ready = [
            i
            for i, n in enumerate(pending)
            if not n and not isinstance(self.modules[i], Delay)
        ]
        heapify(ready)
        order: list[int] = []
        while ready:
            i = heappop(ready)
            order.append(i)
            for child in readers[i]:
                pending[child] -= 1
                if not pending[child]:
                    heappush(ready, child)
        if any(pending):
            i = next(i for i, n in enumerate(pending) if n)
            path = []
            seen = set()
            while i not in seen:
                seen.add(i)
                jack, parent = next(
                    (k, v)
                    for k, v in inputs[i].items()
                    if isinstance(v, int) and pending[v]
                )
                path.append(f'{self.modules[i].name}.{jack}')
                i = parent
            raise ValueError(
                'Instantaneous cycle: ' + ' <- '.join([*path, self.modules[i].name])
            )
        return Schedule(tuple(order), tuple(delays), tuple(inputs), outputs)


class Stream(ModularPatch):
    inputs: list[Identifier] = Field(default_factory=list)
    controls: dict[Identifier, ControlDeclaration] = Field(default_factory=dict)
    end_frame: Count | None = Field(default=None, exclude_if=lambda v: v is None)

    def prepare_offline(self, sample_rate: int) -> Schedule:
        if self.end_frame is None:
            raise ValueError('Offline streams require end_frame')
        return self.prepare(sample_rate)

    @model_validator(mode='after')
    def ports(self) -> Self:
        unique(self.inputs, 'audio input')
        ports = set(self.inputs)
        for module in self.modules:
            if isinstance(module, (Note, Generator)) or (
                isinstance(module, ModularControl) and module.scope == 'trigger'
            ):
                raise ValueError(f'{module.name}: voice source in stream')
            if isinstance(module, AudioInput) and module.port not in ports:
                raise ValueError(f'{module.name}: unknown input {module.port}')
            if (
                isinstance(module, ModularControl)
                and module.control not in self.controls
            ):
                raise ValueError(f'{module.name}: unknown control {module.control}')
        return self


class ModularScore(Score):
    kind: Literal['modular'] = 'modular'
    body: Stream

    @model_validator(mode='after')
    def connections(self, info: ValidationInfo) -> Self:
        self._check_preparation_records(
            self.body.records() + len(self.body.inputs) + len(self.body.controls), info
        )
        self.body.prepare()
        return self


def _unit(module: Node) -> str:
    if isinstance(module, ModularAffine):
        return module.unit
    if isinstance(module, Note):
        return 'hz' if module.kind == 'note_pitch' else 'gate'
    return module.output_unit


def _domain(
    module: Node, jack: str, value: float, sample_rate: int | None, path: str
) -> None:
    if not isfinite(value):
        raise ValueError(f'{path}: nonfinite value')
    if jack == 'frequency_hz' and isinstance(module, ModalResonator):
        valid = value > 0
    elif jack == 'frequency_hz' and isinstance(module, Waveguide):
        valid = value >= 20 and (sample_rate is None or value <= sample_rate / 8)
    elif jack in ('frequency_hz', 'cutoff_hz'):
        valid = (
            value > 0 or value == 0 and isinstance(module, (ModularOscillator, Scanned))
        ) and (sample_rate is None or value < sample_rate / 2)
    elif jack == 'decay_seconds' and isinstance(module, Waveguide):
        valid = 0.01 <= value <= 60
    elif jack in ('base_hz', 'ratio', 'decay_seconds', 'bandwidth_hz'):
        valid = value > 0
    elif jack == 'breakpoint':
        valid = 0 < value < 1
    elif jack == 'density_hz':
        valid = 0.1 <= value <= 1000 and (sample_rate is None or value <= sample_rate)
    elif jack in _LIMITS:
        low, high = _LIMITS[jack]
        valid = low <= value <= high
    else:
        return
    if not valid:
        raise ValueError(f'{path}: invalid constant {value}')


_LIMITS = {
    'drive': (-1, 1),
    'tilt': (-1, 1),
    'pressure': (0, 1),
    'position': (0, 1),
    'damping': (0, 1),
    'stiffness': (0, 1),
    'depth': (0, 1),
    'time_drift': (0, 1),
    'amplitude_drift': (0, 1),
    'morph': (0, 1),
    'tension': (0, 1),
    'freeze': (0, 1),
    'phase_speed': (0, 2),
    'mass': (0.25, 4),
    'resonance': (1, 16),
    'detune_cents': (-12700, 12700),
    'drift_cents': (0, 12700),
    'duration_seconds': (0.001, 2),
}
