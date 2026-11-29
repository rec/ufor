use super::invalid;
use crate::{
    automation::ControlStream,
    error::Error,
    identifier::Identifier,
    interface::{InputSelection, OutputSelection},
    quantity,
    samples::routing::check_layout,
    sequence::EventStream,
    synth::score::AudioStream,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: Identifier,
    pub stream: Stream,
    pub binding: InputSelection,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub name: Identifier,
    pub stream: Stream,
    pub binding: OutputBinding,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum OutputBinding {
    Part(OutputSelection),
    Mix(MixBinding),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixBinding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<Identifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bus: Option<Identifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
    #[serde(default = "super::unity")]
    pub gain: f64,
    #[serde(default)]
    pub normalize: NormalizeMode,
}

impl MixBinding {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.track.is_some() == self.bus.is_some() {
            return Err(invalid("mix binding requires exactly one track or bus"));
        }
        let start = self.start.unwrap_or(0);
        if start < 0 || self.end.is_some_and(|end| end <= start) {
            return Err(invalid("mix output extent must be nonnegative and ordered"));
        }
        quantity::finite(self.gain)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalizeMode {
    #[default]
    None,
    Limit,
    Normalize,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Stream {
    Audio(AudioStream),
    Event(EventStream),
    Light(LightStream),
    Control(ControlStream),
}

impl Stream {
    pub(super) fn validate(&self, timebase: &Identifier) -> Result<(), Error> {
        let clock = match self {
            Self::Audio(stream) => {
                check_layout(&stream.channels)?;
                &stream.timebase
            }
            Self::Event(stream) => {
                let kinds: BTreeSet<_> = stream.kinds.iter().collect();
                if kinds.is_empty() || kinds.len() != stream.kinds.len() {
                    return Err(invalid("event port requires distinct event kinds"));
                }
                &stream.timebase
            }
            Self::Light(stream) => {
                stream.validate()?;
                &stream.timebase
            }
            Self::Control(stream) => &stream.timebase,
        };
        if clock != timebase {
            return Err(invalid(
                "public input/output references an unknown timebase",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightStream {
    #[serde(default)]
    family: Sampled,
    quantity: LightQuantity,
    pub timebase: Identifier,
    pub components: Vec<Identifier>,
    #[serde(default)]
    pub interpretation: Interpretation,
    pub layout: Layout,
}

impl LightStream {
    fn validate(&self) -> Result<(), Error> {
        let distinct: BTreeSet<_> = self.components.iter().collect();
        if distinct.is_empty() || distinct.len() != self.components.len() {
            return Err(invalid("light port requires distinct components"));
        }
        if self.interpretation == Interpretation::LinearSrgb
            && !self
                .components
                .iter()
                .map(Identifier::as_str)
                .eq(["red", "green", "blue"])
        {
            return Err(invalid(
                "linear_srgb requires red, green, blue in that order",
            ));
        }
        let axes: BTreeSet<_> = self.layout.axes.iter().collect();
        if !(1..=3).contains(&axes.len()) || self.layout.axes.len() != axes.len() {
            return Err(invalid("light layout requires one to three distinct axes"));
        }
        let mut lights = BTreeSet::new();
        for light in &self.layout.lights {
            if !lights.insert(&light.name)
                || light.position.len() != axes.len()
                || light
                    .position
                    .iter()
                    .any(|coordinate| !coordinate.is_finite())
            {
                return Err(invalid("invalid light name or position"));
            }
        }
        if lights.is_empty() {
            return Err(invalid("light layout requires lights"));
        }
        for region in self.layout.regions.values() {
            let unique: BTreeSet<_> = region.iter().collect();
            if unique.is_empty() || unique.len() != region.len() || !unique.is_subset(&lights) {
                return Err(invalid("regions require distinct known light names"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Sampled {
    #[default]
    Sampled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum LightQuantity {
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpretation {
    #[default]
    Drive,
    LinearSrgb,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub name: Identifier,
    pub axes: Vec<Identifier>,
    #[serde(default)]
    pub unit: LayoutUnit,
    #[serde(default = "local_frame")]
    pub frame: Identifier,
    pub lights: Vec<Light>,
    #[serde(default)]
    pub regions: BTreeMap<Identifier, Vec<Identifier>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutUnit {
    #[default]
    Unitless,
    Metres,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Light {
    pub name: Identifier,
    pub position: Vec<f64>,
}

fn local_frame() -> Identifier {
    Identifier::new("local".into()).expect("valid default frame")
}
