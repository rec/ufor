//! Portable scalar controls and discrete output batches for arpeggiator hosts.

use crate::{
    error::Error,
    number::Rational,
    quantity::{self, ExactInput, serialize_exact},
};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::fmt;
use std::marker::PhantomData;

pub const MAX_BATCH_ENTRIES: usize = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputPort {
    Gate,
    Density,
    Transposition,
    SelectionOffset,
    Breath,
    Bend,
    Pressure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ControlDefinition")]
pub struct Control {
    port: InputPort,
    #[serde(serialize_with = "serialize_exact")]
    value: Rational,
}

impl Control {
    pub fn new(port: InputPort, value: Rational) -> Result<Self, Error> {
        let in_unit_interval = (0.into()..=1.into()).contains(&value);
        match port {
            InputPort::Gate if value < 0.into() => return Err(invalid("gate must be nonnegative")),
            InputPort::Density if !in_unit_interval => {
                return Err(invalid("density must be in [0, 1]"));
            }
            InputPort::Breath | InputPort::Pressure if !in_unit_interval => {
                return Err(invalid("breath and pressure must be in [0, 1]"));
            }
            InputPort::Bend if !(Rational::from(-1)..=1.into()).contains(&value) => {
                return Err(invalid("bend must be in [-1, 1]"));
            }
            InputPort::Transposition | InputPort::SelectionOffset if value.denominator() != 1 => {
                return Err(invalid(
                    "transposition and selection offset require whole numbers",
                ));
            }
            _ => {}
        }
        Ok(Self { port, value })
    }

    pub fn port(self) -> InputPort {
        self.port
    }

    pub fn value(self) -> Rational {
        self.value
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlDefinition {
    port: InputPort,
    #[serde(deserialize_with = "ratio")]
    value: Rational,
}

impl TryFrom<ControlDefinition> for Control {
    type Error = Error;

    fn try_from(definition: ControlDefinition) -> Result<Self, Error> {
        Self::new(definition.port, definition.value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputPort {
    CaptureReady,
    Cycle,
    Step,
    Hit,
    Rest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    #[serde(default = "default_channel", deserialize_with = "channel")]
    pub channel: u8,
    #[serde(deserialize_with = "beat", serialize_with = "serialize_exact")]
    pub at: Rational,
    pub port: OutputPort,
    pub index: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotePort {
    NoteStart,
    NoteEnd,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteEvent {
    #[serde(default = "default_channel", deserialize_with = "channel")]
    pub channel: u8,
    #[serde(deserialize_with = "beat", serialize_with = "serialize_exact")]
    pub at: Rational,
    pub port: NotePort,
    pub occurrence: u64,
    #[serde(deserialize_with = "source")]
    pub source: String,
    #[serde(deserialize_with = "midi_value")]
    pub key: u8,
    #[serde(deserialize_with = "midi_value")]
    pub velocity: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PortBatch {
    #[serde(deserialize_with = "records")]
    pub events: Vec<Output>,
    #[serde(deserialize_with = "records")]
    pub notes: Vec<NoteEvent>,
    pub exhausted: bool,
}

fn ratio<'de, D: Deserializer<'de>>(decoder: D) -> Result<Rational, D::Error> {
    let input = ExactInput::deserialize(decoder)?;
    if let ExactInput::Text(text) = &input {
        let text = text.trim();
        if text.len() > quantity::MAX_TEXT {
            return Err(de::Error::custom("rational text limit exceeded"));
        }
        if let Ok(integer) = text.parse::<i64>() {
            return Ok(integer.into());
        }
        if let Some((numerator, denominator)) = text.split_once('/') {
            let numerator = numerator.trim().parse::<i64>().map_err(de::Error::custom)?;
            let denominator = denominator.trim();
            if !denominator.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(de::Error::custom(
                    "expected an unsigned integer denominator",
                ));
            }
            let denominator = denominator.parse::<i64>().map_err(de::Error::custom)?;
            return Rational::new(numerator, denominator).map_err(de::Error::custom);
        }
    }
    input.resolve("ratio").map_err(de::Error::custom)
}

fn beat<'de, D: Deserializer<'de>>(decoder: D) -> Result<Rational, D::Error> {
    let value = ratio(decoder)?;
    if value < 0.into() {
        return Err(de::Error::custom("output beat must be nonnegative"));
    }
    Ok(value)
}

fn default_channel() -> u8 {
    1
}

fn channel<'de, D: Deserializer<'de>>(decoder: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(decoder)?;
    if !(1..=16).contains(&value) {
        return Err(de::Error::custom("MIDI channel must be in [1, 16]"));
    }
    Ok(value)
}

fn midi_value<'de, D: Deserializer<'de>>(decoder: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(decoder)?;
    if value > 127 {
        return Err(de::Error::custom(
            "MIDI key or velocity must be in [0, 127]",
        ));
    }
    Ok(value)
}

fn source<'de, D: Deserializer<'de>>(decoder: D) -> Result<String, D::Error> {
    let value = String::deserialize(decoder)?;
    if value.is_empty() {
        return Err(de::Error::custom("note source must be nonempty"));
    }
    Ok(value)
}

fn records<'de, D, T>(decoder: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Records<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Records<T> {
        type Value = Vec<T>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "a list of at most {MAX_BATCH_ENTRIES} arpeggiator events"
            )
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut input: A) -> Result<Vec<T>, A::Error> {
            let mut records = Vec::new();
            while records.len() < MAX_BATCH_ENTRIES {
                match input.next_element()? {
                    Some(record) => records.push(record),
                    None => return Ok(records),
                }
            }
            if input.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(
                    "arpeggiator batch entries limit exceeded",
                ));
            }
            Ok(records)
        }
    }
    decoder.deserialize_seq(Records(PhantomData))
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
