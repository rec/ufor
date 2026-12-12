//! The implemented score kinds, sharing the existing version 4 envelope.
use crate::arpeggiator::{ArpeggiatorScore, ScoreWire as ArpeggiatorScoreWire};
use crate::arrangement::{ArrangementScore, ScoreWire as ArrangementScoreWire};
use crate::automation::AutomationScore;
use crate::binding::{BindingScore, ScoreWire as BindingScoreWire};
use crate::broadcast::{BroadcastScore, ScoreWire as BroadcastScoreWire};
use crate::envelfo::{self, EnvelfoScore, PreparationLimits};
use crate::fixture::{FixtureScore, ScoreWire as FixtureScoreWire};
use crate::light_animation::{AnimationScore, ScoreWire as AnimationScoreWire};
use crate::modular::ModularScore;
use crate::musical::{OscillatorScore, ScaleScore, TuningScore};
use crate::performance_binding::PerformanceBindingScore;
use crate::preset::{PresetScore, ScoreWire as PresetScoreWire};
use crate::recording::{RecordingScore, ScoreWire as RecordingScoreWire};
use crate::samples::assets::{SampleInstrumentScore, SampleScoreWire};
use crate::sequence::SequenceScore;
use crate::slideshow::{ScoreWire as SlideshowScoreWire, SlideshowScore};
use crate::synth::score::{ScoreWire as SynthScoreWire, SynthInstrumentScore};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Debug, PartialEq)]
pub enum Score {
    Tuning(TuningScore),
    Scale(ScaleScore),
    Oscillator(OscillatorScore),
    Envelfo(EnvelfoScore),
    Sequence(SequenceScore),
    Automation(AutomationScore),
    PerformanceBinding(PerformanceBindingScore),
    SynthInstrument(Box<SynthInstrumentScore>),
    Instrument(Box<SampleInstrumentScore>),
    Recording(Box<RecordingScore>),
    Preset(PresetScore),
    Arrangement(Box<ArrangementScore>),
    Fixture(Box<FixtureScore>),
    Slideshow(Box<SlideshowScore>),
    Modular(Box<ModularScore>),
    Arpeggiator(Box<ArpeggiatorScore>),
    Broadcast(Box<BroadcastScore>),
    Binding(Box<BindingScore>),
    Animation(Box<AnimationScore>),
}
impl Score {
    pub fn name(&self) -> &str {
        match self {
            Self::Tuning(v) => v.name(),
            Self::Scale(v) => v.name(),
            Self::Oscillator(v) => v.name(),
            Self::Envelfo(v) => v.name(),
            Self::Sequence(v) => v.name(),
            Self::Automation(v) => v.name(),
            Self::PerformanceBinding(v) => v.name(),
            Self::SynthInstrument(v) => v.name(),
            Self::Instrument(v) => v.name(),
            Self::Recording(v) => v.name(),
            Self::Preset(v) => v.name(),
            Self::Arrangement(v) => v.name(),
            Self::Fixture(v) => v.name(),
            Self::Slideshow(v) => v.name(),
            Self::Modular(v) => &v.name,
            Self::Arpeggiator(v) => v.name(),
            Self::Broadcast(v) => v.name(),
            Self::Binding(v) => v.name(),
            Self::Animation(v) => v.name(),
        }
    }
    pub fn title(&self) -> &str {
        match self {
            Self::Tuning(v) => v.title(),
            Self::Scale(v) => v.title(),
            Self::Oscillator(v) => v.title(),
            Self::Envelfo(v) => v.title(),
            Self::Sequence(v) => v.title(),
            Self::Automation(v) => v.title(),
            Self::PerformanceBinding(v) => v.title(),
            Self::SynthInstrument(v) => v.title(),
            Self::Instrument(v) => v.title(),
            Self::Recording(v) => v.title(),
            Self::Preset(v) => v.title(),
            Self::Arrangement(v) => v.title(),
            Self::Fixture(v) => v.title(),
            Self::Slideshow(v) => v.title(),
            Self::Modular(v) => &v.title,
            Self::Arpeggiator(v) => v.title(),
            Self::Broadcast(v) => v.title(),
            Self::Binding(v) => v.title(),
            Self::Animation(v) => v.title(),
        }
    }
    pub fn tags(&self) -> &[String] {
        match self {
            Self::Tuning(v) => v.tags(),
            Self::Scale(v) => v.tags(),
            Self::Oscillator(v) => v.tags(),
            Self::Envelfo(v) => v.tags(),
            Self::Sequence(v) => v.tags(),
            Self::Automation(v) => v.tags(),
            Self::PerformanceBinding(v) => v.tags(),
            Self::SynthInstrument(v) => v.tags(),
            Self::Instrument(v) => v.tags(),
            Self::Recording(v) => v.tags(),
            Self::Preset(v) => v.tags(),
            Self::Arrangement(v) => v.tags(),
            Self::Fixture(v) => v.tags(),
            Self::Slideshow(v) => v.tags(),
            Self::Modular(v) => &v.tags,
            Self::Arpeggiator(v) => v.tags(),
            Self::Broadcast(v) => v.tags(),
            Self::Binding(v) => v.tags(),
            Self::Animation(v) => v.tags(),
        }
    }
    pub(crate) fn decode<'de, D: Deserializer<'de>>(
        d: D,
        limits: PreparationLimits,
    ) -> Result<Self, D::Error> {
        match ScoreDefinition::deserialize(d)? {
            ScoreDefinition::Tuning(v) => Ok(Self::Tuning(v)),
            ScoreDefinition::Scale(v) => Ok(Self::Scale(v)),
            ScoreDefinition::Oscillator(v) => Ok(Self::Oscillator(v)),
            ScoreDefinition::Envelfo(v) => v
                .prepare(limits)
                .map(Self::Envelfo)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Sequence(v) => {
                v.check_records(limits).map_err(serde::de::Error::custom)?;
                Ok(Self::Sequence(v))
            }
            ScoreDefinition::Automation(v) => {
                // Count the score, timebase and control output with the body.
                v.body()
                    .check_records(limits, 3)
                    .map_err(serde::de::Error::custom)?;
                Ok(Self::Automation(v))
            }
            ScoreDefinition::PerformanceBinding(v) => {
                v.check_records(limits).map_err(serde::de::Error::custom)?;
                Ok(Self::PerformanceBinding(v))
            }
            ScoreDefinition::SynthInstrument(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::SynthInstrument)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Instrument(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Instrument)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Recording(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Recording)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Preset(v) => v
                .prepare(limits)
                .map(Self::Preset)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Arrangement(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Arrangement)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Fixture(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Fixture)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Modular(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Modular)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Slideshow(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Slideshow)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Arpeggiator(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Arpeggiator)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Broadcast(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Broadcast)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Binding(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Binding)
                .map_err(serde::de::Error::custom),
            ScoreDefinition::Animation(v) => v
                .prepare(limits)
                .map(Box::new)
                .map(Self::Animation)
                .map_err(serde::de::Error::custom),
        }
    }
}
impl<'de> Deserialize<'de> for Score {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::decode(d, PreparationLimits::default())
    }
}
impl Serialize for Score {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Tuning(v) => v.serialize(s),
            Self::Scale(v) => v.serialize(s),
            Self::Oscillator(v) => v.serialize(s),
            Self::Envelfo(v) => v.serialize(s),
            Self::Sequence(v) => v.serialize(s),
            Self::Automation(v) => v.serialize(s),
            Self::PerformanceBinding(v) => v.serialize(s),
            Self::SynthInstrument(v) => v.serialize(s),
            Self::Instrument(v) => v.serialize(s),
            Self::Recording(v) => v.serialize(s),
            Self::Preset(v) => v.serialize(s),
            Self::Arrangement(v) => v.serialize(s),
            Self::Fixture(v) => v.serialize(s),
            Self::Slideshow(v) => v.serialize(s),
            Self::Modular(v) => v.serialize(s),
            Self::Arpeggiator(v) => v.serialize(s),
            Self::Broadcast(v) => v.serialize(s),
            Self::Binding(v) => v.serialize(s),
            Self::Animation(v) => v.serialize(s),
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ScoreDefinition {
    Tuning(TuningScore),
    Scale(ScaleScore),
    Oscillator(OscillatorScore),
    Envelfo(envelfo::wire::ScoreWire),
    Sequence(SequenceScore),
    Automation(AutomationScore),
    PerformanceBinding(PerformanceBindingScore),
    SynthInstrument(SynthScoreWire),
    Instrument(SampleScoreWire),
    Recording(RecordingScoreWire),
    Preset(PresetScoreWire),
    Arrangement(Box<ArrangementScoreWire<serde_json::Value>>),
    Fixture(Box<FixtureScoreWire>),
    Slideshow(Box<SlideshowScoreWire>),
    Modular(Box<ModularScore>),
    Arpeggiator(Box<ArpeggiatorScoreWire>),
    Broadcast(Box<BroadcastScoreWire>),
    Binding(Box<BindingScoreWire>),
    Animation(Box<AnimationScoreWire>),
}
