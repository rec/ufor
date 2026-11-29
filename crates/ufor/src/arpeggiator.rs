//! Portable arpeggiator profiles. Scheduling and MIDI output belong to hosts.

use crate::{
    envelfo::{PreparationLimits, wire::Ordered},
    error::Error,
    identifier::Identifier,
    musical::header,
    number::Rational,
    quantity,
    scale::Scale,
    tuning::{Source, Tuning},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
};

macro_rules! options {
    ($name:ident: $default:ident $(, $variant:ident)* $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            #[default]
            $default,
            $($variant,)*
        }
    };
}

pub mod rhythm;
pub mod selection;
use rhythm::Rhythm;
use selection::{Bank, Selection};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ArpeggiatorScore(ScoreWire);

impl ArpeggiatorScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn title(&self) -> &str {
        &self.0.title
    }
    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }
    pub fn body(&self) -> &Arpeggiator {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for ArpeggiatorScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Arpeggiator {
    #[serde(
        default = "default_channel",
        skip_serializing_if = "default_midi_channel"
    )]
    pub channel: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strum: Option<Strum>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lanes: Option<Ordered<Arpeggiator>>,
    #[serde(default)]
    pub bank: Bank,
    #[serde(default)]
    pub selection: Selection,
    pub rhythm: Rhythm,
    #[serde(default = "default_gate")]
    pub gate: Ratio,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patterns: Option<StepPatterns>,
    #[serde(default = "unity")]
    pub probability: Ratio,
    #[serde(default)]
    pub transposition: Transposition,
    #[serde(default)]
    pub selection_offset: SelectionOffset,
    #[serde(default)]
    pub octaves: Octaves,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub register_limits: Option<PitchRegister>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<ScaleTransform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuning: Option<Tuning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bend_range: Option<f64>,
    #[serde(default)]
    pub inversion: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voicing: Option<Vec<i64>>,
    #[serde(default)]
    pub retrigger: Retrigger,
    #[serde(default)]
    pub expression: Expression,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
}

impl Arpeggiator {
    pub fn lanes(&self) -> &[(Identifier, Arpeggiator)] {
        self.lanes.as_ref().map_or(&[], |ordered| &ordered.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ratio(pub Rational);

impl<'de> Deserialize<'de> for Ratio {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        read_exact(decoder, "ratio").map(Self)
    }
}

impl Serialize for Ratio {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.collect_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Strum {
    pub spacing: rhythm::BeatDuration,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StepPatterns {
    #[serde(default = "one_pattern_value")]
    pub accents: Vec<Ratio>,
    #[serde(default = "one_pattern_value")]
    pub gates: Vec<Ratio>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transposition {
    #[serde(default, deserialize_with = "read_semitones")]
    pub semitones: i64,
    #[serde(default)]
    pub boundary: PitchBoundary,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionOffset {
    #[serde(default)]
    pub ranks: i64,
    #[serde(default)]
    pub boundary: selection::RankBoundary,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScaleTransform {
    pub definition: Scale,
    #[serde(default)]
    pub degrees: i64,
    #[serde(default)]
    pub mapping: ScaleMapping,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PitchRegister {
    #[serde(default)]
    pub low: u8,
    #[serde(default = "maximum_midi_key")]
    pub high: u8,
    #[serde(default)]
    pub boundary: PitchBoundary,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Octaves {
    #[serde(default = "zero_offsets")]
    pub offsets: Vec<i64>,
    #[serde(default)]
    pub traversal: OctaveTraversal,
}

impl Default for Octaves {
    fn default() -> Self {
        Self {
            offsets: zero_offsets(),
            traversal: OctaveTraversal::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Expression {
    #[serde(default)]
    pub source: ExpressionSource,
    #[serde(default)]
    pub timing: ExpressionTiming,
    #[serde(default)]
    pub gaps: GapPolicy,
    #[serde(default)]
    pub lanes: BTreeMap<ExpressionLane, LaneSource>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpressionLane {
    Breath,
    Bend,
    Pressure,
}

options!(Retrigger: OnEmpty, BankEdit);
options!(ScaleMapping: Nearest, Up, Down, Drop);
options!(PitchBoundary: Drop, Fold, Error);
options!(OctaveTraversal: NotesFirst, OctavesFirst);
options!(ExpressionSource: Current, Recorded);
options!(ExpressionTiming: Original, Fit);
options!(GapPolicy: Omit, Carry);
options!(LaneSource: Current, Recorded, Envelfo);

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire {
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
    body: Arpeggiator,
}

impl ScoreWire {
    pub(crate) fn prepare(mut self, limits: PreparationLimits) -> Result<ArpeggiatorScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "arpeggiator" {
            return Err(invalid("expected a recs version 4 arpeggiator score"));
        }
        self.tags = header(&self.name, &self.title, std::mem::take(&mut self.tags))?;
        let mut remaining = limits
            .max_records()
            .checked_sub(1)
            .ok_or(Error::Limit("arpeggiator records"))?;
        self.body.validate(&mut remaining)?;
        Ok(ArpeggiatorScore(self))
    }
}

impl Arpeggiator {
    fn validate(&self, remaining: &mut usize) -> Result<(), Error> {
        let records = 4
            + self.selection.records()
            + self.rhythm.records()
            + self.octaves.offsets.len()
            + self.voicing.as_ref().map_or(0, Vec::len)
            + self
                .patterns
                .as_ref()
                .map_or(0, |pattern| 1 + pattern.accents.len() + pattern.gates.len());
        *remaining = remaining
            .checked_sub(records)
            .ok_or(Error::Limit("arpeggiator records"))?;
        if !(1..=16).contains(&self.channel) {
            return Err(invalid("arpeggiator channel must be 1 through 16"));
        }
        self.selection.validate()?;
        self.rhythm.validate()?;
        if self.gate.0 < 0.into()
            || !(Rational::from(0)..=Rational::from(1)).contains(&self.probability.0)
        {
            return Err(invalid(
                "gate must be nonnegative and probability in [0, 1]",
            ));
        }
        if let Some(patterns) = &self.patterns {
            if [&patterns.accents, &patterns.gates]
                .into_iter()
                .any(|values| values.is_empty() || values.iter().any(|value| value.0 < 0.into()))
            {
                return Err(invalid(
                    "accent and gate patterns require nonnegative values",
                ));
            }
        }
        if self.octaves.offsets.is_empty() || self.voicing.as_ref().is_some_and(Vec::is_empty) {
            return Err(invalid("octave and voicing lists must be nonempty"));
        }
        if self
            .register_limits
            .is_some_and(|range| range.low > range.high || range.high > 127)
        {
            return Err(invalid("register requires ordered MIDI key bounds"));
        }
        if self.scale.as_ref().is_some_and(|scale| {
            scale.definition.octave_length() <= 0 || scale.definition.note_numbers().is_empty()
        }) {
            return Err(invalid(
                "scale mapping requires a nonempty, positive-period scale",
            ));
        }
        if self.strum.is_some() && (!self.bank.is_held_or_latched() || !self.selection.is_classic())
        {
            return Err(invalid(
                "strums require a held or latched bank and classic selection",
            ));
        }
        if (self.inversion != 0 || self.voicing.is_some()) && !self.bank.is_held_or_latched() {
            return Err(invalid(
                "inversion and voicing require a held or latched bank",
            ));
        }
        self.validate_tuning()?;
        if (self.probability.0 > 0.into() && self.probability.0 < 1.into()
            || self.selection.needs_seed())
            && self.seed.is_none()
        {
            return Err(invalid("random probability or selection requires a seed"));
        }
        if let Some(lanes) = &self.lanes {
            if !self.bank.is_held_or_latched() || !(1..=15).contains(&lanes.0.len()) {
                return Err(invalid(
                    "multiple lanes require held or latched banks and one to fifteen additional lanes",
                ));
            }
            let mut channels = BTreeSet::from([self.channel]);
            for (_, lane) in &lanes.0 {
                if lane.lanes.is_some() || !lane.bank.is_held_or_latched() {
                    return Err(invalid(
                        "additional lanes need held/latched banks without nested lanes",
                    ));
                }
                if !channels.insert(lane.channel) {
                    return Err(invalid("each lane requires a distinct MIDI channel"));
                }
                lane.validate(remaining)?;
            }
        }
        Ok(())
    }

    fn validate_tuning(&self) -> Result<(), Error> {
        if let Some(tuning) = &self.tuning {
            if !self
                .bend_range
                .is_some_and(|range| range.is_finite() && range > 0.0)
            {
                return Err(invalid(
                    "tuning requires an explicit positive MIDI bend_range in semitones",
                ));
            }
            let repeating = match tuning.source() {
                Source::Computed(_) => true,
                Source::Ratios(table) => table.repeat_ratio().is_some(),
                Source::Intervals(pattern) => pattern.repeats(),
                Source::Frequencies(_) => false,
            };
            let transforms = self.inversion != 0
                || self
                    .octaves
                    .offsets
                    .iter()
                    .chain(self.voicing.iter().flatten())
                    .any(|&step| step != 0);
            let boundary = self
                .register_limits
                .map_or(self.transposition.boundary, |range| range.boundary);
            if !repeating && (transforms || boundary == PitchBoundary::Fold) {
                return Err(invalid(
                    "finite tunings cannot use period-based transforms or folding",
                ));
            }
        } else if self.bend_range.is_some() {
            return Err(invalid("bend_range requires tuning"));
        }
        Ok(())
    }
}

fn read_exact<'de, D: Deserializer<'de>>(decoder: D, unit: &str) -> Result<Rational, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Exact {
        Integer(i64),
        Text(String),
    }
    match Exact::deserialize(decoder)? {
        Exact::Integer(value) => Ok(value.into()),
        Exact::Text(text) => quantity::exact(&text, unit).map_err(serde::de::Error::custom),
    }
}

fn read_semitones<'de, D: Deserializer<'de>>(decoder: D) -> Result<i64, D::Error> {
    let value = read_exact(decoder, "semitones")?;
    if value.denominator() != 1 {
        return Err(serde::de::Error::custom(
            "transpose requires an integer number of semitones",
        ));
    }
    Ok(value.numerator())
}

fn unity() -> Ratio {
    Ratio(1.into())
}
fn one_pattern_value() -> Vec<Ratio> {
    vec![unity()]
}
fn positive_one() -> NonZeroU64 {
    NonZeroU64::MIN
}
fn default_gate() -> Ratio {
    Ratio(Rational::new(4, 5).expect("valid default gate"))
}
fn zero_offsets() -> Vec<i64> {
    vec![0]
}
fn default_channel() -> u8 {
    1
}
fn default_midi_channel(channel: &u8) -> bool {
    *channel == default_channel()
}
fn maximum_midi_key() -> u8 {
    127
}
fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "arpeggiator".into()
}
fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
