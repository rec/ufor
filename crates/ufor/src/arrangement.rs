//! Versioned arrangement declarations and local graph checks.

pub mod ports;
mod resolved;
pub use resolved::{EventDelivery, ResolvedArrangement};

use crate::{
    automation::placement::ControlClip,
    codec::{self, Format},
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    interface::{
        InputSelection, OutputSelection, ParameterExport, ParameterValue,
        validate_parameter_exports,
    },
    musical::header,
    quantity,
    samples::routing::check_layout,
    score::Score,
    synth::score::AudioStream,
    time::Timebase,
};
use ports::{Input, Output, OutputBinding, Stream};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ArrangementScore(ScoreWire<PartScore>);

impl ArrangementScore {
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
        &self.0.timebases[0]
    }

    pub fn body(&self) -> &Arrangement<PartScore> {
        &self.0.body
    }

    pub fn inputs(&self) -> &[Input] {
        &self.0.inputs
    }

    pub fn outputs(&self) -> &[Output] {
        &self.0.outputs
    }

    pub fn parameters(&self) -> &[ParameterExport] {
        &self.0.parameters
    }

    pub fn destinations(&self) -> &[Destination] {
        &self.0.destinations
    }

    pub(crate) fn decode_json(text: &str, limits: PreparationLimits) -> Result<Self, Error> {
        let wire: ScoreWire<Box<RawValue>> = serde_json::from_str(text).map_err(serde_error)?;
        wire.prepare_with(limits, |part| decode_part(part.get(), limits))
    }

    pub(crate) fn to_toml(&self) -> Result<toml::Value, Error> {
        let mut document = serde_json::to_value(self).map_err(serde_error)?;
        let parts = document["body"]["parts"]
            .as_array_mut()
            .expect("serialized arrangement parts");
        for (wire, part) in parts.iter_mut().zip(&self.body().parts) {
            if let PartScore::Inline(score) = &part.score {
                let text = codec::score_text(score, Format::Toml)?;
                let score: toml::Value =
                    toml::from_str(&text).map_err(|error| invalid(error.to_string()))?;
                wire["score"] = serde_json::to_value(score).map_err(serde_error)?;
            }
        }
        codec::toml_value(document, false)
    }
}

impl<'de> Deserialize<'de> for ArrangementScore {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ScoreWire::<Value>::deserialize(d)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum PartScore {
    Reference(ScoreReference),
    Inline(Box<Score>),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Part<T = PartScore> {
    pub name: Identifier,
    pub score: T,
    #[serde(default)]
    pub parameters: BTreeMap<Identifier, ParameterValue>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Arrangement<T = PartScore> {
    pub timebase: Identifier,
    #[serde(default = "audio_only")]
    pub media_types: Vec<String>,
    #[serde(default)]
    pub parts: Vec<Part<T>>,
    #[serde(default)]
    pub connections: Vec<Connection>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub buses: Vec<Bus>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub routes: Vec<BusRoute>,
    #[serde(default)]
    pub control_clips: Vec<ControlClip>,
    #[serde(skip)]
    bus_order: Vec<Identifier>,
}

impl<T> Arrangement<T> {
    pub fn bus_order(&self) -> &[Identifier] {
        &self.bus_order
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub source: OutputSelection,
    pub destination: InputSelection,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub name: Identifier,
    pub stream: AudioStream,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bus {
    pub name: Identifier,
    pub stream: AudioStream,
    #[serde(default = "unity")]
    pub gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub name: Identifier,
    pub source: OutputSelection,
    pub track: Identifier,
    pub source_start: i64,
    pub source_end: i64,
    pub timeline_start: i64,
    #[serde(default = "unity")]
    pub gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BusRoute {
    pub source: Identifier,
    pub destination: Identifier,
    #[serde(default = "unity")]
    pub gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub output: Identifier,
    pub path: String,
    pub format: AudioFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtype: Option<AudioSubtype>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    Flac,
    Mp3,
    Ogg,
    Raw,
    Rf64,
    Wav,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSubtype {
    #[serde(rename = "alac_16")]
    Alac16,
    #[serde(rename = "alac_20")]
    Alac20,
    #[serde(rename = "alac_24")]
    Alac24,
    #[serde(rename = "alac_32")]
    Alac32,
    Double,
    Float,
    MpegLayerI,
    #[serde(rename = "mpeg_layer_ii")]
    MpegLayerIi,
    #[serde(rename = "mpeg_layer_iii")]
    MpegLayerIii,
    Opus,
    #[serde(rename = "pcm_16")]
    Pcm16,
    #[serde(rename = "pcm_24")]
    Pcm24,
    #[serde(rename = "pcm_32")]
    Pcm32,
    PcmS8,
    PcmU8,
    Vorbis,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub(crate) struct ScoreWire<T> {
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
    timebases: [Timebase; 1],
    #[serde(default)]
    inputs: Vec<Input>,
    #[serde(default)]
    outputs: Vec<Output>,
    #[serde(default)]
    parameters: Vec<ParameterExport>,
    body: Arrangement<T>,
    #[serde(default)]
    destinations: Vec<Destination>,
}

impl ScoreWire<Value> {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<ArrangementScore, Error> {
        self.prepare_with(limits, |part| decode_part(&part.to_string(), limits))
    }
}

impl<T> ScoreWire<T> {
    fn prepare_with(
        self,
        limits: PreparationLimits,
        decode: impl Fn(T) -> Result<PartScore, Error>,
    ) -> Result<ArrangementScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "arrangement" {
            return Err(invalid("expected a recs version 4 arrangement score"));
        }
        let mut body = self.body;
        let records = 3
            + self.inputs.len()
            + self.outputs.len()
            + self.parameters.len()
            + self.destinations.len()
            + body.parts.len()
            + body.connections.len()
            + body.tracks.len()
            + body.buses.len()
            + body.clips.len()
            + body.routes.len()
            + body.control_clips.len()
            + body
                .parts
                .iter()
                .map(|part| part.parameters.len())
                .sum::<usize>();
        if records > limits.max_records() {
            return Err(Error::Limit("arrangement records"));
        }
        let tags = header(&self.name, &self.title, self.tags)?;
        let [clock] = &self.timebases;
        if &body.timebase != clock.name() {
            return Err(invalid("arrangement references an unknown timebase"));
        }
        if clock.rate().denominator() != 1 {
            return Err(invalid(
                "audio arrangement rate must be integer samples per second",
            ));
        }
        body.bus_order = body.validate()?;
        check_ports(
            &body,
            &self.inputs,
            &self.outputs,
            &self.parameters,
            &self.destinations,
        )?;
        let parts = body
            .parts
            .into_iter()
            .map(|part| {
                for value in part.parameters.values() {
                    if let ParameterValue::Number(value) = value {
                        quantity::finite(*value)?;
                    }
                }
                Ok(Part {
                    name: part.name,
                    score: decode(part.score)?,
                    parameters: part.parameters,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(ArrangementScore(ScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            name: self.name,
            title: self.title,
            tags,
            timebases: self.timebases,
            inputs: self.inputs,
            outputs: self.outputs,
            parameters: self.parameters,
            body: Arrangement {
                timebase: body.timebase,
                media_types: body.media_types,
                parts,
                connections: body.connections,
                tracks: body.tracks,
                buses: body.buses,
                clips: body.clips,
                routes: body.routes,
                control_clips: body.control_clips,
                bus_order: body.bus_order,
            },
            destinations: self.destinations,
        }))
    }
}

impl<T> Arrangement<T> {
    fn validate(&self) -> Result<Vec<Identifier>, Error> {
        let parts = names(self.parts.iter().map(|part| &part.name), "part")?;
        let tracks = names(self.tracks.iter().map(|track| &track.name), "track")?;
        let buses = names(self.buses.iter().map(|bus| &bus.name), "bus")?;
        names(self.clips.iter().map(|clip| &clip.name), "clip")?;
        names(
            self.control_clips.iter().map(ControlClip::name),
            "control clip",
        )?;
        if !tracks.is_disjoint(&buses) {
            return Err(invalid("track and bus IDs collide"));
        }
        let layouts: BTreeMap<_, _> = self
            .tracks
            .iter()
            .map(|track| (&track.name, &track.stream))
            .chain(self.buses.iter().map(|bus| (&bus.name, &bus.stream)))
            .collect();
        for stream in layouts.values() {
            if stream.timebase != self.timebase {
                return Err(invalid("audio port references an unknown timebase"));
            }
            check_layout(&stream.channels)?;
        }
        for bus in &self.buses {
            quantity::finite(bus.gain)?;
        }
        for clip in &self.clips {
            if !parts.contains(&clip.source.part) || !tracks.contains(&clip.track) {
                return Err(invalid("clip references an unknown source part or track"));
            }
            if clip.source_start < 0
                || clip.source_end <= clip.source_start
                || clip.timeline_start < 0
            {
                return Err(invalid("audio clip extent must be nonnegative and ordered"));
            }
            clip.timeline_start
                .checked_add(clip.source_end - clip.source_start)
                .ok_or(Error::ArithmeticRange)?;
            quantity::finite(clip.gain)?;
        }
        if self
            .control_clips
            .iter()
            .any(|clip| !parts.contains(&clip.source().part))
        {
            return Err(invalid("control clip references an unknown source part"));
        }
        let mut routes = BTreeSet::new();
        for route in &self.routes {
            quantity::finite(route.gain)?;
            if !routes.insert((&route.source, &route.destination)) {
                return Err(invalid("duplicate route"));
            }
            let source = layouts
                .get(&route.source)
                .ok_or_else(|| invalid("route has unknown source"))?;
            if !buses.contains(&route.destination) {
                return Err(invalid("route has unknown destination bus"));
            }
            if *source != layouts[&route.destination] {
                return Err(invalid("route channel layouts and timebases must match"));
            }
        }
        let mut destinations = BTreeSet::new();
        for connection in &self.connections {
            if !parts.contains(&connection.source.part)
                || !parts.contains(&connection.destination.part)
            {
                return Err(invalid("connection references an unknown part"));
            }
            if !destinations.insert(&connection.destination) {
                return Err(invalid("duplicate input connection"));
            }
        }
        order(
            self.parts.iter().map(|part| &part.name),
            self.connections
                .iter()
                .map(|connection| (&connection.source.part, &connection.destination.part)),
            "connection cycle",
        )?;
        order(
            self.buses.iter().map(|bus| &bus.name),
            self.routes
                .iter()
                .filter(|route| buses.contains(&route.source))
                .map(|route| (&route.source, &route.destination)),
            "routing cycle",
        )
    }
}

fn check_ports<T>(
    body: &Arrangement<T>,
    inputs: &[Input],
    outputs: &[Output],
    parameters: &[ParameterExport],
    destinations: &[Destination],
) -> Result<(), Error> {
    names(inputs.iter().map(|port| &port.name), "input")?;
    let output_names = names(outputs.iter().map(|port| &port.name), "output")?;
    if destinations
        .iter()
        .any(|destination| !output_names.contains(&destination.output))
    {
        return Err(invalid("destination references an unknown output"));
    }
    let parts: BTreeSet<_> = body.parts.iter().map(|part| &part.name).collect();
    let mut forwarded: BTreeSet<_> = body
        .connections
        .iter()
        .map(|connection| &connection.destination)
        .collect();
    for input in inputs {
        input.stream.validate(&body.timebase)?;
        if matches!(input.stream, Stream::Control(_)) {
            return Err(invalid("arrangement input requires audio, event or light"));
        }
        if !parts.contains(&input.binding.part) {
            return Err(invalid("binding references an unknown part"));
        }
        if !forwarded.insert(&input.binding) {
            return Err(invalid("duplicate input binding"));
        }
    }
    let tracks: BTreeMap<_, _> = body
        .tracks
        .iter()
        .map(|track| (&track.name, &track.stream))
        .collect();
    let buses: BTreeMap<_, _> = body
        .buses
        .iter()
        .map(|bus| (&bus.name, &bus.stream))
        .collect();
    for output in outputs {
        output.stream.validate(&body.timebase)?;
        match &output.binding {
            OutputBinding::Part(selection) if !parts.contains(&selection.part) => {
                return Err(invalid("binding references an unknown part"));
            }
            OutputBinding::Mix(mix) => {
                mix.validate()?;
                let stream = match (&mix.track, &mix.bus) {
                    (Some(track), _) => tracks.get(track),
                    (_, Some(bus)) => buses.get(bus),
                    _ => None,
                };
                if !matches!((&output.stream, stream), (Stream::Audio(actual), Some(expected)) if actual == *expected)
                {
                    return Err(invalid(
                        "mix export requires a matching output contract and existing track/bus",
                    ));
                }
            }
            OutputBinding::Part(_) => (),
        }
    }
    validate_parameter_exports(parameters)?;
    if parameters
        .iter()
        .any(|parameter| !parts.contains(parameter.binding().name()))
    {
        return Err(invalid("parameter binding references an unknown part"));
    }
    Ok(())
}

fn order<'a>(
    nodes: impl Iterator<Item = &'a Identifier>,
    edges: impl Iterator<Item = (&'a Identifier, &'a Identifier)>,
    cycle_error: &'static str,
) -> Result<Vec<Identifier>, Error> {
    let nodes: Vec<_> = nodes.collect();
    let mut prerequisites = BTreeMap::<_, Vec<_>>::new();
    for (parent, child) in edges {
        prerequisites.entry(child).or_default().push(parent);
    }
    // Follow graphlib's insertion order, including prerequisites seen before their declaration.
    let mut insertion_order = Vec::with_capacity(nodes.len());
    let mut seen = BTreeSet::new();
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for &node in &nodes {
        if seen.insert(node) {
            insertion_order.push(node);
        }
        for &parent in prerequisites.get(node).into_iter().flatten() {
            if seen.insert(parent) {
                insertion_order.push(parent);
            }
            children.entry(parent).or_default().push(node);
        }
    }
    let mut incoming: BTreeMap<_, _> = prerequisites
        .into_iter()
        .map(|(node, values)| (node, values.len()))
        .collect();
    let mut ready: VecDeque<_> = insertion_order
        .into_iter()
        .filter(|node| !incoming.contains_key(node))
        .collect();
    let mut ordered = Vec::with_capacity(nodes.len());
    while let Some(node) = ready.pop_front() {
        ordered.push(node.clone());
        for &child in children.get(node).into_iter().flatten() {
            let count = incoming.get_mut(child).expect("declared prerequisite");
            *count -= 1;
            if *count == 0 {
                ready.push_back(child);
            }
        }
    }
    if ordered.len() != nodes.len() {
        return Err(invalid(cycle_error));
    }
    Ok(ordered)
}

fn names<'a>(
    items: impl Iterator<Item = &'a Identifier>,
    label: &str,
) -> Result<BTreeSet<&'a Identifier>, Error> {
    let mut distinct = BTreeSet::new();
    for name in items {
        if !distinct.insert(name) {
            return Err(invalid(format!("duplicate {label} ID")));
        }
    }
    Ok(distinct)
}

fn decode_part(text: &str, limits: PreparationLimits) -> Result<PartScore, Error> {
    #[derive(Deserialize)]
    struct Kind {
        kind: Option<String>,
    }
    let shape: Kind = serde_json::from_str(text).map_err(serde_error)?;
    if shape.kind.is_some() {
        codec::parse_score(text, Format::Json, limits)
            .map(Box::new)
            .map(PartScore::Inline)
    } else {
        serde_json::from_str(text)
            .map(PartScore::Reference)
            .map_err(serde_error)
    }
}

fn serde_error(error: serde_json::Error) -> Error {
    invalid(error.to_string())
}
fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "arrangement".into()
}
fn unity() -> f64 {
    1.0
}
fn audio_only() -> Vec<String> {
    vec!["audio".into()]
}
