//! Semantic fixture cues, raw frame declarations, and offline patch validation.

use crate::{
    envelfo::PreparationLimits, error::Error, identifier::Identifier, interface::ParameterValue,
    modulation::Unit, musical::header, quantity, time::Timebase,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FixtureScore(ScoreWire<FixtureShow>);

impl FixtureScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }

    pub fn timebase(&self) -> &Timebase {
        &self.0.timebase
    }

    pub fn body(&self) -> &FixtureShow {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for FixtureScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FixtureShow(ShowWire<f64, CueValue>);

impl FixtureShow {
    pub fn profile(&self) -> &FixtureProfile {
        &self.0.profile
    }

    pub fn fixtures(&self) -> &[Identifier] {
        &self.0.fixtures
    }

    pub fn cues(&self) -> &[FixtureCue] {
        &self.0.cues
    }

    pub fn compositors(&self) -> &[Compositor] {
        &self.0.compositors
    }

    pub fn raw_dmx(&self) -> Option<&RawDmxCapture> {
        self.0.raw_dmx.as_ref()
    }
}

impl<'de> Deserialize<'de> for FixtureShow {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ShowWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "P: Deserialize<'de>, V: Deserialize<'de>")
)]
pub(crate) struct ShowWire<P, V> {
    profile: FixtureProfile<P>,
    fixtures: Vec<Identifier>,
    #[serde(default)]
    cues: Vec<FixtureCue<V>>,
    #[serde(default)]
    compositors: Vec<Compositor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_dmx: Option<RawDmxCapture>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct FixtureProfile<T = f64> {
    pub name: Identifier,
    pub parameters: Vec<FixtureParameter<T>>,
    #[serde(default)]
    pub channels: Vec<ChannelEncoding<T>>,
    #[serde(default)]
    pub stop: StopBehavior,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureParameter<T = f64> {
    pub name: Identifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum: Option<T>,
    #[serde(default)]
    pub choices: Vec<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelEncoding<T = f64> {
    pub parameter: Identifier,
    pub slots: Vec<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum: Option<T>,
    #[serde(default)]
    pub values: BTreeMap<Identifier, u8>,
    #[serde(default)]
    pub byte_order: ByteOrder,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ByteOrder {
    #[default]
    CoarseFine,
    FineCoarse,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StopBehavior {
    Blackout,
    Fade {
        #[serde(deserialize_with = "deserialize_tick")]
        duration: i64,
    },
    #[default]
    Hold,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureCue<T = CueValue> {
    #[serde(deserialize_with = "deserialize_tick")]
    pub tick: i64,
    pub ordinal: u64,
    pub fixture: Identifier,
    pub parameter: Identifier,
    pub value: T,
    #[serde(default = "score_source")]
    pub source: Identifier,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum CueValue {
    Number(f64),
    Choice(Identifier),
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Compositor {
    pub parameter: Identifier,
    pub rule: CompositeRule,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompositeRule {
    Maximum,
    Override,
    ColorBlend,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RawDmxCapture {
    pub patch_contract: Identifier,
    pub frames: Vec<RawDmxFrame>,
    #[serde(default)]
    pub synchronization: Synchronization,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub measured_skew_ticks: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RawDmxFrame {
    #[serde(deserialize_with = "deserialize_tick")]
    pub tick: i64,
    pub universe: i64,
    pub slots: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Synchronization {
    #[default]
    None,
    ArtnetSync,
    Scheduled,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PixelPatch {
    pub light: Identifier,
    pub device: Identifier,
    pub index: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FixturePatch {
    pub fixture: Identifier,
    pub universe: i64,
    #[serde(default = "default_universe_offset")]
    pub universe_offset: i64,
    pub start_slot: u16,
}

impl FixturePatch {
    pub fn wire_universe(&self) -> Result<i64, Error> {
        if self.universe < 1 {
            return Err(invalid("display universe must be positive"));
        }
        let wire = self
            .universe
            .checked_add(self.universe_offset)
            .ok_or(Error::ArithmeticRange)?;
        if wire < 0 {
            return Err(invalid("patch creates a negative Art-Net wire universe"));
        }
        Ok(wire)
    }
}

/// Check complete coverage and disjoint physical footprints for a logical show.
pub fn patch_fixtures<'a>(
    show: &FixtureShow,
    patches: &'a [FixturePatch],
) -> Result<BTreeMap<&'a Identifier, &'a FixturePatch>, Error> {
    let mut result = BTreeMap::new();
    for patch in patches {
        if result.insert(&patch.fixture, patch).is_some() {
            return Err(invalid("duplicate patched fixture"));
        }
    }
    if result.len() != show.fixtures().len()
        || show
            .fixtures()
            .iter()
            .any(|name| !result.contains_key(name))
    {
        return Err(invalid("every logical fixture requires one physical patch"));
    }
    let mut occupied = BTreeSet::new();
    for patch in patches {
        let wire = patch.wire_universe()?;
        if !(1..=512).contains(&patch.start_slot) {
            return Err(invalid(
                "fixture start slot must be within the DMX universe",
            ));
        }
        for relative in show
            .profile()
            .channels
            .iter()
            .flat_map(|channel| &channel.slots)
        {
            let absolute = i32::from(patch.start_slot) + i32::from(*relative) - 1;
            if !(1..=512).contains(&absolute) {
                return Err(invalid("fixture footprint exceeds the DMX universe"));
            }
            if !occupied.insert((wire, absolute)) {
                return Err(invalid("fixture patches overlap"));
            }
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire<T = ShowWire<ParameterValue, ParameterValue>> {
    #[serde(default = "format")]
    format: String,
    #[serde(default = "version")]
    version: i64,
    #[serde(default = "kind")]
    kind: String,
    name: String,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    timebase: Timebase,
    body: T,
}

impl ScoreWire {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<FixtureScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "fixture" {
            return Err(invalid("expected a recs version 4 fixture score"));
        }
        let body = self.body.prepare(limits)?;
        Ok(FixtureScore(ScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            tags: header(&self.name, &self.title, self.tags)?,
            name: self.name,
            title: self.title,
            timebase: self.timebase,
            body,
        }))
    }
}

impl ShowWire<ParameterValue, ParameterValue> {
    fn prepare(self, limits: PreparationLimits) -> Result<FixtureShow, Error> {
        let records = 4
            + self.fixtures.len()
            + self.cues.len()
            + self.compositors.len()
            + self
                .profile
                .parameters
                .iter()
                .map(|p| 1 + p.choices.len())
                .sum::<usize>()
            + self
                .profile
                .channels
                .iter()
                .map(|c| 1 + c.values.len())
                .sum::<usize>()
            + self
                .raw_dmx
                .as_ref()
                .map_or(0, |capture| 1 + capture.frames.len());
        if records > limits.max_records() {
            return Err(Error::Limit("fixture score records"));
        }
        let profile = self.profile.prepare()?;
        let fixtures: BTreeSet<_> = self.fixtures.iter().collect();
        if fixtures.is_empty() || fixtures.len() != self.fixtures.len() {
            return Err(invalid("fixture names must be nonempty and distinct"));
        }
        let parameters: BTreeMap<_, _> = profile.parameters.iter().map(|p| (&p.name, p)).collect();
        let mut composited = BTreeSet::new();
        for compositor in &self.compositors {
            if !parameters.contains_key(&compositor.parameter) {
                return Err(invalid("compositor references an unknown parameter"));
            }
            if !composited.insert(&compositor.parameter) {
                return Err(invalid("duplicate composited parameter"));
            }
        }
        let mut seen_ordinals = BTreeSet::new();
        let mut writers = BTreeSet::new();
        let mut previous = None;
        let mut cues = Vec::with_capacity(self.cues.len());
        for cue in self.cues {
            let coordinate = (cue.tick, cue.ordinal);
            if !seen_ordinals.insert(cue.ordinal) || previous.is_some_and(|p| p > coordinate) {
                return Err(invalid("fixture cues require ordered unique ordinals"));
            }
            previous = Some(coordinate);
            let parameter = parameters
                .get(&cue.parameter)
                .filter(|_| fixtures.contains(&cue.fixture))
                .ok_or_else(|| invalid("fixture cue references an unknown fixture or parameter"))?;
            if !composited.contains(&cue.parameter)
                && !writers.insert((cue.tick, cue.fixture.clone(), cue.parameter.clone()))
            {
                return Err(invalid("competing fixture writers require a compositor"));
            }
            let value = match (parameter.unit, parameter.minimum, parameter.maximum) {
                (Some(unit), Some(minimum), Some(maximum)) => {
                    let value = cue.value.resolve(unit)?;
                    if !(minimum..=maximum).contains(&value) {
                        return Err(invalid("fixture cue is outside its numeric domain"));
                    }
                    CueValue::Number(value)
                }
                _ => match cue.value {
                    ParameterValue::Text(text) => {
                        let choice = Identifier::new(text)?;
                        if !parameter.choices.contains(&choice) {
                            return Err(invalid("fixture cue has an unsupported discrete value"));
                        }
                        CueValue::Choice(choice)
                    }
                    ParameterValue::Number(_) => {
                        return Err(invalid("fixture cue has an unsupported discrete value"));
                    }
                },
            };
            cues.push(FixtureCue {
                tick: cue.tick,
                ordinal: cue.ordinal,
                fixture: cue.fixture,
                parameter: cue.parameter,
                value,
                source: cue.source,
            });
        }
        if let Some(capture) = &self.raw_dmx {
            capture.validate()?;
        }
        Ok(FixtureShow(ShowWire {
            profile,
            fixtures: self.fixtures,
            cues,
            compositors: self.compositors,
            raw_dmx: self.raw_dmx,
        }))
    }
}

impl FixtureProfile<ParameterValue> {
    fn prepare(self) -> Result<FixtureProfile, Error> {
        if self.parameters.is_empty() {
            return Err(invalid("fixture profile requires a parameter"));
        }
        let parameters: Vec<_> = self
            .parameters
            .into_iter()
            .map(FixtureParameter::prepare)
            .collect::<Result<_, _>>()?;
        let by_name: BTreeMap<_, _> = parameters.iter().map(|p| (&p.name, p)).collect();
        if by_name.len() != parameters.len() {
            return Err(invalid("duplicate fixture parameter"));
        }
        let mut occupied = BTreeSet::new();
        let mut encoded = BTreeSet::new();
        let mut channels = Vec::with_capacity(self.channels.len());
        for channel in self.channels {
            let parameter = by_name
                .get(&channel.parameter)
                .ok_or_else(|| invalid("channel encoding references an unknown parameter"))?;
            if !encoded.insert(channel.parameter.clone()) {
                return Err(invalid("duplicate encoded parameter"));
            }
            if !(1..=2).contains(&channel.slots.len()) {
                return Err(invalid("channel encoding requires one or two DMX slots"));
            }
            for &slot in &channel.slots {
                if !(1..=512).contains(&slot) || !occupied.insert(slot) {
                    return Err(invalid("profile channel slots must be distinct DMX slots"));
                }
            }
            let (minimum, maximum) = if parameter.choices.is_empty() {
                let unit = parameter.unit.expect("numeric parameter supplies unit");
                let resolve = |value: &ParameterValue| value.resolve(unit);
                let minimum = channel.minimum.as_ref().map(resolve).transpose()?;
                let maximum = channel.maximum.as_ref().map(resolve).transpose()?;
                if !channel.values.is_empty()
                    || (minimum, maximum) != (parameter.minimum, parameter.maximum)
                {
                    return Err(invalid("numeric encoding must match its parameter domain"));
                }
                (minimum, maximum)
            } else {
                if channel.minimum.is_some()
                    || channel.maximum.is_some()
                    || channel.slots.len() != 1
                    || channel.values.len() != parameter.choices.len()
                    || parameter
                        .choices
                        .iter()
                        .any(|choice| !channel.values.contains_key(choice))
                {
                    return Err(invalid(
                        "discrete encoding requires all choices and one byte slot",
                    ));
                }
                (None, None)
            };
            channels.push(ChannelEncoding {
                parameter: channel.parameter,
                slots: channel.slots,
                minimum,
                maximum,
                values: channel.values,
                byte_order: channel.byte_order,
            });
        }
        Ok(FixtureProfile {
            name: self.name,
            parameters,
            channels,
            stop: self.stop,
        })
    }
}

impl FixtureParameter<ParameterValue> {
    fn prepare(self) -> Result<FixtureParameter, Error> {
        let (minimum, maximum) = match (&self.minimum, &self.maximum, self.choices.is_empty()) {
            (Some(min), Some(max), true) => {
                let unit = self
                    .unit
                    .ok_or_else(|| invalid("numeric fixture parameter requires a unit"))?;
                let minimum = min.resolve(unit)?;
                let maximum = max.resolve(unit)?;
                if minimum >= maximum {
                    return Err(invalid("fixture parameter range must increase"));
                }
                (Some(minimum), Some(maximum))
            }
            (None, None, false) => {
                let choices: BTreeSet<_> = self.choices.iter().collect();
                if choices.len() != self.choices.len() {
                    return Err(invalid("duplicate fixture choice"));
                }
                (None, None)
            }
            _ => {
                return Err(invalid(
                    "fixture parameter needs one valid numeric or discrete domain",
                ));
            }
        };
        Ok(FixtureParameter {
            name: self.name,
            unit: self.unit,
            minimum,
            maximum,
            choices: self.choices,
        })
    }
}

impl RawDmxCapture {
    fn validate(&self) -> Result<(), Error> {
        if self.frames.is_empty()
            || self
                .frames
                .iter()
                .any(|f| f.universe < 1 || !(1..=512).contains(&f.slots.len()))
        {
            return Err(invalid(
                "raw DMX requires frames in positive universes with 1 to 512 slots",
            ));
        }
        if self
            .frames
            .windows(2)
            .any(|pair| pair[0].tick > pair[1].tick)
        {
            return Err(invalid("raw DMX frames must be ordered"));
        }
        if self.synchronization == Synchronization::None && self.measured_skew_ticks.is_some() {
            return Err(invalid(
                "unsynchronized capture has no measured skew contract",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(try_from = "TickWire")]
struct Tick(i64);

#[derive(Deserialize)]
#[serde(untagged)]
enum TickWire {
    Integer(i64),
    Text(String),
}

impl TryFrom<TickWire> for Tick {
    type Error = Error;

    fn try_from(value: TickWire) -> Result<Self, Error> {
        let value = match value {
            TickWire::Integer(value) => value,
            TickWire::Text(text) => {
                let exact = quantity::exact(&text, "ticks")?;
                if exact.denominator() != 1 {
                    return Err(invalid("fixture position must be an exact integer tick"));
                }
                exact.numerator()
            }
        };
        if value < 0 {
            return Err(invalid("fixture tick must be nonnegative"));
        }
        Ok(Self(value))
    }
}

fn deserialize_tick<'de, D: Deserializer<'de>>(decoder: D) -> Result<i64, D::Error> {
    Tick::deserialize(decoder).map(|tick| tick.0)
}

fn deserialize_optional_tick<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<Option<i64>, D::Error> {
    Option::<Tick>::deserialize(decoder).map(|value| value.map(|tick| tick.0))
}

fn score_source() -> Identifier {
    Identifier::new("score".into()).expect("valid default fixture source")
}

fn default_universe_offset() -> i64 {
    -1
}

fn format() -> String {
    "recs".into()
}

fn version() -> i64 {
    4
}

fn kind() -> String {
    "fixture".into()
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
