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
    time::deserialize_optional_tick,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use crate::lights::{Interpretation, Layout, LayoutUnit, Light, LightStream};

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
    pub route: Option<Identifier>,
    #[serde(default)]
    pub tap: Tap,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<Identifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bus: Option<Identifier>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub start: Option<i64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub end: Option<i64>,
    #[serde(default = "super::unity")]
    pub gain: f64,
    #[serde(default)]
    pub normalize: NormalizeMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tap {
    PreEffect,
    #[default]
    PostEffect,
}

impl MixBinding {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.track.is_some() == self.bus.is_some() {
            return Err(invalid("mix binding requires exactly one track or bus"));
        }
        if self.route.is_some() && (self.bus.is_none() || self.tap != Tap::PostEffect) {
            return Err(invalid(
                "route outputs require their destination bus and no tap override",
            ));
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
