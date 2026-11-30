//! Recorded assets, native capture coordinates, and public stream exports.

pub mod audio;
mod events;
pub use events::{EventFragment, EventSchema, EventTiming, EventTrack};

use crate::{
    assets::Asset, envelfo::PreparationLimits, error::Error, identifier::Identifier,
    musical::header, quantity, sequence::EventStream, synth::score::AudioStream, time::Timebase,
};
use audio::AudioTrack;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Declare full audio and native event exports in capture-stream order.
/// External event streams and native streams without a routed event kind
/// remain available as recording data without an output declaration.
pub fn stream_outputs(streams: &[Stream]) -> Vec<Output> {
    streams
        .iter()
        .filter_map(|source| {
            let stream = match source {
                Stream::Audio(track) => OutputStream::Audio(track.stream.clone()),
                Stream::Events(track) => {
                    let (timebase, kind) = track.exported_event()?;
                    OutputStream::Events(EventStream::single(timebase.clone(), kind))
                }
            };
            Some(Output {
                name: source.name().clone(),
                stream,
                binding: StreamBinding {
                    stream: source.name().clone(),
                    channels: None,
                },
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct RecordingScore(ScoreWire);

impl RecordingScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }

    pub fn assets(&self) -> &[Asset] {
        &self.0.assets
    }

    pub fn timebases(&self) -> &[Timebase] {
        &self.0.timebases
    }

    pub fn outputs(&self) -> &[Output] {
        &self.0.outputs
    }

    pub fn body(&self) -> &Recording {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for RecordingScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "quantity::deserialize_optional_seconds"
    )]
    pub observed_duration_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal: Option<Identifier>,
    pub streams: Vec<Stream>,
    #[serde(default)]
    pub clock_observations: Vec<ClockObservation>,
    #[serde(default)]
    pub musician_assignments: Vec<MusicianAssignment>,
    #[serde(default)]
    pub unfinished_files: Vec<UnfinishedFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continued_from: Option<String>,
    #[serde(default)]
    pub continued_at: Vec<String>,
}

impl Recording {
    fn validate(&self) -> Result<(), Error> {
        let sealed = self.state == State::Sealed;
        if self.journal.is_none() && !sealed {
            return Err(invalid(
                "a recording without a capture journal must be sealed",
            ));
        }
        if self.journal.is_some() {
            if self.started_at.is_none() {
                return Err(invalid("a captured recording requires a start timestamp"));
            }
            if sealed != self.ended_at.is_some() {
                return Err(invalid("only a sealed recording has an end timestamp"));
            }
        }
        if sealed && !self.unfinished_files.is_empty() {
            return Err(invalid(
                "a recording with unfinished files must remain open",
            ));
        }
        if self
            .observed_duration_seconds
            .is_some_and(|time| !time.is_finite() || time < 0.0)
        {
            return Err(invalid("recording duration must be finite and nonnegative"));
        }
        for assignment in &self.musician_assignments {
            if assignment.source_name.is_empty() {
                return Err(invalid("musician assignment source name must be nonempty"));
            }
            if assignment.musician.is_some() == assignment.channels.is_empty() {
                return Err(invalid(
                    "a musician assignment requires musician and channels",
                ));
            }
            if assignment.channels.contains(&0)
                || assignment
                    .channels
                    .windows(2)
                    .any(|pair| pair[0] >= pair[1])
            {
                return Err(invalid(
                    "musician channels must be positive, unique and ascending",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Sealed,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stream {
    Audio(AudioTrack),
    Events(EventTrack),
}

impl Stream {
    pub fn name(&self) -> &Identifier {
        match self {
            Self::Audio(stream) => &stream.name,
            Self::Events(stream) => &stream.name,
        }
    }

    fn check_references(
        &self,
        assets: &BTreeSet<&Identifier>,
        clocks: &BTreeSet<&Identifier>,
    ) -> Result<(), Error> {
        let unknown_asset = || {
            invalid(format!(
                "stream {} references an unknown asset",
                self.name().as_str()
            ))
        };
        let timebase = match self {
            Self::Audio(stream) => {
                stream.validate()?;
                if stream
                    .fragments
                    .iter()
                    .map(|fragment| &fragment.asset)
                    .chain(
                        stream
                            .unmapped_fragments
                            .iter()
                            .map(|fragment| &fragment.asset),
                    )
                    .any(|asset| !assets.contains(asset))
                {
                    return Err(unknown_asset());
                }
                Some(&stream.stream.timebase)
            }
            Self::Events(stream) => {
                stream.validate()?;
                if stream
                    .fragments
                    .iter()
                    .any(|fragment| !assets.contains(&fragment.asset))
                {
                    return Err(unknown_asset());
                }
                stream.timebase.as_ref()
            }
        };
        if timebase.is_some_and(|timebase| !clocks.contains(timebase)) {
            return Err(invalid(format!(
                "stream {} references an unknown timebase",
                self.name().as_str()
            )));
        }
        Ok(())
    }

    fn records(&self) -> usize {
        1 + match self {
            Self::Audio(stream) => {
                stream.fragments.len()
                    + stream.unmapped_fragments.len()
                    + stream.gaps.len()
                    + stream.discontinuities.len()
            }
            Self::Events(stream) => stream.fragments.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub timebase: Identifier,
    #[serde(deserialize_with = "crate::time::deserialize_signed_tick")]
    pub tick: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClockObservation {
    pub source: Position,
    pub session: Position,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "clock_uncertainty"
    )]
    pub uncertainty_ticks: Option<u64>,
    pub timing_source: String,
    #[serde(default)]
    pub segment: u64,
}

fn clock_uncertainty<'de, D: Deserializer<'de>>(decoder: D) -> Result<Option<u64>, D::Error> {
    quantity::deserialize_optional_unsigned_count(decoder, "ticks")
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MusicianAssignment {
    pub observed_at: String,
    pub source_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub musician: Option<Identifier>,
    #[serde(default)]
    pub channels: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnfinishedFile {
    pub source_id: String,
    pub journal_path: String,
    pub observed_opened_at: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub name: Identifier,
    pub stream: OutputStream,
    pub binding: StreamBinding,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum OutputStream {
    Audio(AudioStream),
    Events(EventStream),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StreamBinding {
    pub stream: Identifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<Vec<usize>>,
}

impl Output {
    fn validate(&self, source: &Stream) -> Result<(), Error> {
        match (source, &self.stream) {
            (Stream::Audio(source), OutputStream::Audio(export)) => {
                let channels = match self.binding.channels.as_deref() {
                    None => &source.stream.channels[..],
                    Some([first, rest @ ..]) => {
                        if rest
                            .iter()
                            .enumerate()
                            .any(|(index, value)| first.checked_add(index + 1) != Some(*value))
                        {
                            return Err(invalid("selected channels must be consecutive"));
                        }
                        let last = rest.last().unwrap_or(first);
                        source
                            .stream
                            .channels
                            .get(*first..=*last)
                            .ok_or_else(|| invalid("exported channel exceeds stream width"))?
                    }
                    Some([]) => return Err(invalid("selected channels must be nonempty")),
                };
                // The sampled audio family, quantity, and unit are fixed by AudioStream.
                if export.timebase != source.stream.timebase || export.channels != channels {
                    return Err(invalid(
                        "recording audio export contract disagrees with stream",
                    ));
                }
            }
            (Stream::Events(source), OutputStream::Events(export))
                if self.binding.channels.is_none()
                    && matches!(source.exported_event(), Some((clock, kind)) if clock == &export.timebase && export.kinds == [kind]) =>
                {}
            (Stream::Events(_), _) => {
                return Err(invalid(
                    "event exports require a matching native stream contract",
                ));
            }
            (Stream::Audio(_), _) => {
                return Err(invalid(
                    "recording audio export contract disagrees with stream",
                ));
            }
        }
        Ok(())
    }
}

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
    assets: Vec<Asset>,
    #[serde(default)]
    timebases: Vec<Timebase>,
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
    #[serde(default)]
    outputs: Vec<Output>,
    #[serde(default)]
    parameters: Vec<serde_json::Value>,
    body: Recording,
}

impl ScoreWire {
    pub(crate) fn prepare(mut self, limits: PreparationLimits) -> Result<RecordingScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "recording" {
            return Err(invalid("expected a recs version 4 recording score"));
        }
        if !self.inputs.is_empty() || !self.parameters.is_empty() {
            return Err(invalid(
                "recordings have no inputs or configurable parameters",
            ));
        }
        let records = 1
            + self.assets.len()
            + self.timebases.len()
            + self.outputs.len()
            + self.body.streams.iter().map(Stream::records).sum::<usize>()
            + self.body.clock_observations.len()
            + self.body.musician_assignments.len()
            + self.body.unfinished_files.len()
            + self.body.continued_at.len();
        if records > limits.max_records() {
            return Err(Error::Limit("recording records"));
        }
        self.tags = header(&self.name, &self.title, std::mem::take(&mut self.tags))?;
        self.body.validate()?;
        let assets: BTreeSet<_> = self.assets.iter().map(Asset::name).collect();
        if assets.len() != self.assets.len() {
            return Err(invalid("duplicate recording asset ID"));
        }
        if self.body.state == State::Sealed
            && self.assets.iter().any(|asset| asset.content().is_none())
        {
            return Err(invalid("sealed recordings require finite assets"));
        }
        let clocks: BTreeSet<_> = self.timebases.iter().map(Timebase::name).collect();
        if clocks.len() != self.timebases.len() {
            return Err(invalid("duplicate timebase name"));
        }
        if self
            .body
            .journal
            .as_ref()
            .is_some_and(|asset| !assets.contains(asset))
        {
            return Err(invalid("recording journal references an unknown asset"));
        }
        let mut streams = BTreeMap::new();
        for stream in &self.body.streams {
            if streams.insert(stream.name(), stream).is_some() {
                return Err(invalid("duplicate recording stream ID"));
            }
            stream.check_references(&assets, &clocks)?;
        }
        let mut outputs = BTreeSet::new();
        for output in &self.outputs {
            if !outputs.insert(&output.name) {
                return Err(invalid("duplicate recording output name"));
            }
            let source = streams
                .get(&output.binding.stream)
                .ok_or_else(|| invalid("unknown exported recording stream"))?;
            output.validate(source)?;
        }
        for observation in &self.body.clock_observations {
            if observation.timing_source.is_empty() {
                return Err(invalid("clock observation timing source must be nonempty"));
            }
            if !clocks.contains(&observation.source.timebase)
                || !clocks.contains(&observation.session.timebase)
            {
                return Err(invalid("clock observation references an unknown timebase"));
            }
        }
        Ok(RecordingScore(self))
    }
}

fn nonnegative(value: i64) -> Result<(), Error> {
    if value < 0 {
        return Err(invalid("audio extent must be nonnegative"));
    }
    Ok(())
}

fn format() -> String {
    "recs".into()
}
fn kind() -> String {
    "recording".into()
}
fn version() -> i64 {
    4
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
