"""The supported score union, independent of interchange encoding."""

from typing import Annotated

from pydantic import Field, TypeAdapter

from .arpeggiator import ArpeggiatorScore
from .arrangement import ArrangementScore
from .automation import AutomationScore
from .binding import BindingScore
from .broadcast import BroadcastScore
from .envelfo import EnvelfoScore
from .fixture import FixtureScore
from .interface import Part
from .light_animation import AnimationScore
from .modular import ModularScore
from .musical import OscillatorScore, ScaleScore, TuningScore
from .performance_binding import PerformanceBindingScore
from .preset import PresetScore
from .recording import RecordingScore
from .samples.instrument import SampleInstrumentScore
from .sequence import SequenceScore
from .slideshow import SlideshowScore
from .synth import SynthInstrumentScore

ScoreValue = Annotated[
    ArpeggiatorScore
    | ArrangementScore
    | AutomationScore
    | BindingScore
    | PerformanceBindingScore
    | BroadcastScore
    | FixtureScore
    | RecordingScore
    | SequenceScore
    | SlideshowScore
    | ModularScore
    | TuningScore
    | ScaleScore
    | OscillatorScore
    | EnvelfoScore
    | SampleInstrumentScore
    | AnimationScore
    | SynthInstrumentScore
    | PresetScore,
    Field(discriminator='kind'),
]

Part.model_rebuild(_types_namespace={'ScoreValue': ScoreValue})

SCORE_ADAPTER = TypeAdapter(ScoreValue)
