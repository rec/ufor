//! Versioned arrangement declarations and local graph checks.

pub mod ports;
pub(crate) mod resolved;
pub use resolved::{EventDelivery, PortContract, PortStream, ResolvedArrangement};

use crate::{
    automation::placement::ControlClip,
    envelfo::PreparationLimits,
    error::Error,
    graph::dependency_order,
    identifier::Identifier,
    interface::{
        InputSelection, OutputSelection, ParameterExport, decode_part, parts_to_toml,
        validate_parameter_exports,
    },
    musical::header,
    quantity,
    samples::routing::check_layout,
    synth::score::AudioStream,
    time::{Timebase, deserialize_frame, deserialize_tick},
};
use ports::{Input, Output, OutputBinding, Stream};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::interface::{Part, PartScore};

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
        parts_to_toml(self, &self.body().parts)
    }
}

impl<'de> Deserialize<'de> for ArrangementScore {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ScoreWire::<Value>::deserialize(d)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Arrangement<T = PartScore> {
    pub timebase: Identifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master: Option<Identifier>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<Cue>,
    #[serde(skip)]
    mix_order: Vec<Identifier>,
    #[serde(skip)]
    sidechains: BTreeMap<Identifier, Vec<Identifier>>,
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
    pub fn mix_order(&self) -> &[Identifier] {
        &self.mix_order
    }

    pub fn dependencies<'a>(
        &'a self,
        source: &'a Identifier,
    ) -> impl Iterator<Item = &'a Identifier> {
        self.routes
            .iter()
            .filter(move |r| r.destination == *source)
            .map(|r| &r.source)
            .chain(self.sidechains.get(source).into_iter().flatten())
    }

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
    #[serde(default)]
    pub pan: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub name: Identifier,
    #[serde(deserialize_with = "deserialize_frame")]
    pub start: i64,
    #[serde(deserialize_with = "deserialize_frame")]
    pub end: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bus {
    pub name: Identifier,
    pub stream: AudioStream,
    #[serde(default)]
    pub pan: f64,
    #[serde(default)]
    pub is_return: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<Value>,
    #[serde(default = "unity")]
    pub gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub name: Identifier,
    pub source: OutputSelection,
    pub track: Identifier,
    #[serde(deserialize_with = "deserialize_tick")]
    pub source_start: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub source_end: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub timeline_start: i64,
    #[serde(default = "unity")]
    pub gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BusRoute {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Identifier>,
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
            + body.cues.len()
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
        body.bus_order = body.validate(limits)?;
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
            .map(|part| part.prepare(&decode))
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
                cues: body.cues,
                master: body.master,
                mix_order: body.mix_order,
                sidechains: body.sidechains,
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
    fn validate(&mut self, limits: PreparationLimits) -> Result<Vec<Identifier>, Error> {
        names(self.cues.iter().map(|c| &c.name), "cue")?;
        names(self.routes.iter().filter_map(|r| r.name.as_ref()), "route")?;
        if self.cues.iter().any(|c| c.start < 0 || c.end <= c.start) {
            return Err(invalid("cue requires a nonnegative start and later end"));
        }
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
        if let Some(master) = &self.master {
            if !buses.contains(master)
                || self.buses.iter().any(|b| &b.name == master && b.is_return)
                || self.routes.iter().any(|r| &r.source == master)
            {
                return Err(invalid(
                    "master must be a terminal bus, distinct from returns",
                ));
            }
        }
        for (name, pan, graph) in self
            .tracks
            .iter()
            .map(|t| (&t.name, t.pan, &t.effects))
            .chain(self.buses.iter().map(|b| (&b.name, b.pan, &b.effects)))
        {
            if !(-1.0..=1.0).contains(&pan) {
                return Err(invalid("pan must be between -1 and 1"));
            }
            if let Some(graph) = graph {
                let sources = crate::effects::topology::Topology::arrangement_sources(
                    graph,
                    limits,
                    name,
                    self.master.as_ref() == Some(name),
                    &layouts,
                )?;
                self.sidechains.insert(name.clone(), sources);
            }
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
        self.mix_order = dependency_order(
            self.tracks
                .iter()
                .map(|t| &t.name)
                .chain(self.buses.iter().map(|b| &b.name)),
            self.routes
                .iter()
                .map(|r| (&r.source, &r.destination))
                .chain(
                    self.sidechains
                        .iter()
                        .flat_map(|(name, sources)| sources.iter().map(move |s| (s, name))),
                ),
            "routing cycle",
        )?;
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
        dependency_order(
            self.parts.iter().map(|part| &part.name),
            self.connections
                .iter()
                .map(|connection| (&connection.source.part, &connection.destination.part)),
            "connection cycle",
        )?;
        dependency_order(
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
                if let Some(route) = &mix.route {
                    if !body.routes.iter().any(|r| {
                        r.name.as_ref() == Some(route) && Some(&r.destination) == mix.bus.as_ref()
                    }) {
                        return Err(invalid("unknown output route for destination bus"));
                    }
                }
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
