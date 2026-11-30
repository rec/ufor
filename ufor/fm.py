"""Portable graph phase-modulation definitions; no audio rendering."""

from typing import Annotated, Self

from pydantic import Field, model_validator
from reccy.configuration import units

from . import control
from .base import Identifier, Model, unique
from .envelfo import Envelope
from .modulation import Target, Unit
from .oscillator import Waveform
from .samples.processing import ResolvedTarget, TargetMinimum
from .segments import Segment


class Operator(Model):
    name: Identifier
    ratio: float = Field(default=1, gt=0)
    tuning_cents: Annotated[float, units.unit_validator('musical_cent')] = 0
    phase_cycles: Annotated[float, units.unit_validator('turn')] = Field(
        default=0, ge=0, lt=1
    )
    waveform: Waveform = Waveform.sine
    envelope: Envelope = Envelope(
        segments=[Segment(duration=0, to=1)],
        release=[Segment(duration=0, to=0)],
    )

    @model_validator(mode='after')
    def envelope_profile(self) -> Self:
        e = self.envelope
        if e.polarity != control.Polarity.unipolar:
            raise ValueError('FM operator amplitude envelopes must be unipolar')
        if e.stage_controls:
            raise ValueError('Stage controls require a sampler amplitude envelope')
        return self


class FMEdge(Model):
    name: Identifier | None = None
    source: Identifier
    destination: Identifier
    index: float = Field(default=0, ge=0)
    delayed: bool = False


class FM(Model):
    """A bounded phase-modulation graph with delayed feedback edges."""

    operators: list[Operator] = Field(min_length=2, max_length=6)
    edges: list[FMEdge] = Field(default_factory=list)
    carrier: Identifier
    carrier_level: float = Field(default=1, ge=0)

    def resolve_target(self, target: Target) -> ResolvedTarget | None:
        """Resolve targets owned by this graph from its authored declarations."""
        if target.name == 'fm' and target.parameter == 'carrier_level':
            return ResolvedTarget(
                unit=Unit.ratio,
                default_value=self.carrier_level,
                minimum=TargetMinimum.nonnegative,
            )
        for operator in self.operators:
            if target.name != f'operator-{operator.name}':
                continue
            if target.parameter == 'ratio':
                return ResolvedTarget(
                    unit=Unit.ratio,
                    default_value=operator.ratio,
                    minimum=TargetMinimum.positive,
                )
            if target.parameter == 'tuning_cents':
                return ResolvedTarget(
                    unit=Unit.cents, default_value=operator.tuning_cents
                )
        if target.parameter == 'index':
            for edge in self.edges:
                if target.name == f'edge-{edge_target_name(edge)}':
                    return ResolvedTarget(
                        unit=Unit.radians,
                        default_value=edge.index,
                        minimum=TargetMinimum.nonnegative,
                    )
        return None

    @model_validator(mode='after')
    def topology(self) -> Self:
        unique((o.name for o in self.operators), 'FM operator')
        names = {o.name for o in self.operators}
        if self.carrier not in names:
            raise ValueError('FM carrier must name an operator')
        if any(e.source not in names or e.destination not in names for e in self.edges):
            raise ValueError('FM edge endpoint must name an operator')
        unique((edge_target_name(e) for e in self.edges), 'FM edge target')
        current = [(e.source, e.destination) for e in self.edges if not e.delayed]
        pending = {name: 0 for name in names}
        successors = {name: [] for name in names}
        for source, destination in current:
            pending[destination] += 1
            successors[source].append(destination)
        ready = [name for name in names if pending[name] == 0]
        visited = 0
        while ready:
            name = ready.pop()
            visited += 1
            for destination in successors[name]:
                pending[destination] -= 1
                if pending[destination] == 0:
                    ready.append(destination)
        if visited != len(names):
            raise ValueError('current-sample FM edges must be acyclic')
        return self


def edge_target_name(edge: FMEdge) -> Identifier:
    """Return the unambiguous modulation target name for an FM edge."""
    return edge.name or f'{edge.source}-{edge.destination}'
