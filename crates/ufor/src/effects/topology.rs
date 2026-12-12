//! Effect connections, named layouts, and latency alignment.
use super::{Definition, OversampledDetectorLink, Processor};
use crate::assets::Asset;
use crate::control::Scope as ControlScope;
use crate::envelfo::{Generator, PreparationLimits};
use crate::error::Error;
use crate::identifier::Identifier;
use crate::modulation::Modulation;
use crate::quantity;
use crate::samples::bindings::validate_available_bindings;
use crate::samples::processing::{Binding, EnvelfoEventConnection, validate_local_with_limit};
use crate::time::Timebase;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Effect graph topology and its deterministic, dependency-layered order.
#[derive(Debug)]
pub struct Topology {
    pub(super) processors: BTreeMap<Identifier, Processor>,
    pub(super) inputs: BTreeSet<Identifier>,
    dependencies: BTreeMap<Identifier, BTreeSet<Identifier>>,
    order: Vec<Identifier>,
    layouts: BTreeMap<Identifier, Vec<Identifier>>,
    output_channels: Vec<Identifier>,
    modulation: Modulation,
    bindings: Vec<Binding>,
    pub(super) maximum_actions_per_batch: Option<i64>,
}

impl Topology {
    pub(crate) fn arrangement_sources(
        graph: &Value,
        limits: PreparationLimits,
        owner: &Identifier,
        master: bool,
        layouts: &BTreeMap<&Identifier, &crate::synth::score::AudioStream>,
    ) -> Result<Vec<Identifier>, Error> {
        let records = crate::envelfo::preparation_records(graph, limits)?;
        let body: Body =
            serde_json::from_value(graph.clone()).map_err(|e| invalid(e.to_string()))?;
        if (master && body.scope != Scope::Master)
            || (!master && (body.scope != Scope::Instrument || body.owner.as_ref() != Some(owner)))
        {
            return Err(invalid("effect scope or owner mismatch"));
        }
        let mut sources = Vec::new();
        let matches_layout = |channels: &[Identifier], source: &Identifier| {
            layouts.get(source).is_some_and(|s| {
                channels
                    .iter()
                    .map(Identifier::as_str)
                    .eq(s.channels.iter().map(String::as_str))
            })
        };
        for input in &body.inputs {
            let source = match &input.source {
                Stream::Main => owner,
                Stream::Host { .. } => {
                    return Err(invalid("arrangement sidechains require instrument streams"));
                }
                Stream::Instrument {
                    _instrument: name, ..
                } => {
                    sources.push(name.clone());
                    name
                }
            };
            if !matches_layout(&input.channels, source) {
                return Err(invalid(format!(
                    "unknown source or layout mismatch for {}",
                    source.as_str()
                )));
            }
        }
        let topology = Self::prepare_body(body, records, limits, None)?;
        if !matches_layout(topology.output_channels(), owner) {
            return Err(invalid("effect output layout mismatch"));
        }
        Ok(sources)
    }

    pub fn decode(value: Value, limits: PreparationLimits) -> Result<Self, Error> {
        Self::decode_graph(value, limits, None)
    }

    pub(crate) fn decode_sampler_bus(
        value: Value,
        limits: PreparationLimits,
        owner: &str,
    ) -> Result<Self, Error> {
        Self::decode_graph(value, limits, Some(owner))
    }

    fn decode_graph(
        value: Value,
        limits: PreparationLimits,
        sampler_bus_owner: Option<&str>,
    ) -> Result<Self, Error> {
        let records = crate::envelfo::preparation_records(&value, limits)?;
        let body: Body =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        Self::prepare_body(body, records, limits, sampler_bus_owner)
    }

    fn prepare_body(
        body: Body,
        records: usize,
        limits: PreparationLimits,
        sampler_bus_owner: Option<&str>,
    ) -> Result<Self, Error> {
        body.validate_declarations(records, limits)?;
        if let Some(owner) = sampler_bus_owner {
            if body.scope != Scope::Instrument
                || body.inputs.len() != 1
                || body.inputs[0].channels.len() != 2
            {
                return Err(invalid(
                    "Effect bus requires a stereo instrument graph with one input",
                ));
            }
            if body.owner.as_ref().map(Identifier::as_str) != Some(owner) {
                return Err(invalid("Effect bus graph must be owned by the sampler"));
            }
        }
        let modulation = match body.modulation {
            Some(value) => Modulation::decode(value, limits.max_records())
                .map_err(|error| invalid(error.to_string()))?,
            None => Modulation::default(),
        };
        if body.bindings.iter().any(
            |binding| matches!(binding, Binding::Control(control) if control.callback().is_some()),
        ) {
            return Err(invalid("callback controls require sampler route depth"));
        }
        if let Some(envelfos) = body.envelfos {
            let envelfos = envelfos
                .into_iter()
                .map(|(name, value)| {
                    Generator::decode(value, limits)
                        .map(|generator| (name, generator))
                        .map_err(|error| invalid(error.to_string()))
                })
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            if envelfos
                .values()
                .any(|generator| generator.settings().scope() != ControlScope::Voice)
            {
                return Err(invalid(
                    "effect generators use voice scope for one graph instance",
                ));
            }
            validate_available_bindings(
                &modulation,
                &body.bindings,
                None,
                &envelfos,
                &body.event_connections,
                limits,
            )?;
        } else {
            if !body.event_connections.is_empty() {
                return Err(invalid(
                    "effect event connections require generator definitions",
                ));
            }
            validate_local_with_limit(&modulation, &body.bindings, None, limits.max_records())?;
        }
        if matches!(body.scope, Scope::Voice | Scope::Master) != body.owner.is_none() {
            return Err(invalid(
                "voice/master graphs omit owner; instrument/host require it",
            ));
        }
        let mut inputs = BTreeMap::new();
        let mut main = 0;
        for input in body.inputs {
            super::check_names(&input.channels)?;
            if matches!(input.source, Stream::Main) {
                main += 1;
            } else if body.scope == Scope::Voice {
                return Err(invalid(
                    "per-voice graphs can only consume their own main stream",
                ));
            }
            if inputs.insert(input.name, input.channels).is_some() {
                return Err(invalid("duplicate effect graph input"));
            }
        }
        if main != 1 {
            return Err(invalid("effect graph requires exactly one main input"));
        }
        let mut processors = BTreeMap::new();
        for processor in body.processors {
            if processors
                .insert(processor.name().clone(), processor)
                .is_some()
            {
                return Err(invalid("duplicate effect processor"));
            }
        }
        if processors.is_empty() {
            return Err(invalid("effect graph requires at least one processor"));
        }
        let mut targets = BTreeMap::<_, Vec<_>>::new();
        for parameter in modulation.parameters() {
            if parameter.scope() != ControlScope::Voice {
                return Err(invalid("effect parameters belong to one graph instance"));
            }
            targets
                .entry(parameter.target().name())
                .or_default()
                .push(parameter);
        }
        for (name, parameters) in targets {
            let processor = processors.get(name).ok_or_else(|| {
                invalid(format!(
                    "unknown effect modulation target processor {}",
                    name.as_str()
                ))
            })?;
            processor.validate_parameters(parameters)?;
        }
        let mut dependencies: BTreeMap<_, BTreeSet<_>> = processors
            .keys()
            .map(|name| (name.clone(), BTreeSet::new()))
            .collect();
        let mut connections: BTreeMap<_, BTreeMap<_, _>> = processors
            .keys()
            .map(|name| (name.clone(), BTreeMap::new()))
            .collect();
        for connection in body.connections {
            let name = &connection.processor;
            let ports = connections
                .get_mut(name)
                .ok_or_else(|| invalid("unknown destination processor"))?;
            match &connection.source {
                Source::Processor { processor } => {
                    check_audio_processor(&processors, processor)?;
                    dependencies
                        .get_mut(name)
                        .expect("known processor")
                        .insert(processor.clone());
                }
                Source::Input { input } if !inputs.contains_key(input) => {
                    return Err(invalid("unknown graph input"));
                }
                Source::Input { .. } => (),
            }
            if ports.insert(connection.port, connection.source).is_some() {
                return Err(invalid("duplicate processor input connection"));
            }
        }
        for (name, processor) in &processors {
            let connected = &connections[name];
            let required = processor_ports(processor);
            if required.len() != connected.len()
                || !connected
                    .keys()
                    .all(|port| required.contains(&port.as_str()))
            {
                return Err(invalid(format!(
                    "effect processor {} requires its declared ports",
                    name.as_str()
                )));
            }
        }
        let mut followers = BTreeMap::new();
        for binding in &body.bindings {
            match binding {
                Binding::Follower(binding) => {
                    if !processors.get(binding.processor()).is_some_and(|p| {
                        matches!(
                            p.0,
                            Definition::Follower { .. } | Definition::PitchTracker { .. }
                        )
                    }) {
                        return Err(invalid("follower binding requires a follower processor"));
                    }
                    followers.insert(binding.name(), binding.processor());
                }
                Binding::Generator(_) => (),
                _ => {
                    return Err(invalid(
                        "effect modulation requires Envelfo or follower bindings",
                    ));
                }
            }
        }
        for route in modulation.routes() {
            let prerequisites = dependencies
                .get_mut(route.target().name())
                .ok_or_else(|| invalid("unknown effect modulation target processor"))?;
            if let Some(&follower) = followers.get(route.source()) {
                prerequisites.insert(follower.clone());
            }
        }
        let order = layered_order(&dependencies)?;
        let Source::Processor { processor: output } = body.output else {
            return Err(invalid(
                "every processor must contribute to the graph output",
            ));
        };
        check_audio_processor(&processors, &output)?;
        let mut pending = vec![&output];
        let mut used = BTreeSet::new();
        while let Some(node) = pending.pop() {
            if used.insert(node) {
                pending.extend(&dependencies[node]);
            }
        }
        if used.len() != processors.len() {
            return Err(invalid(
                "every processor must contribute to the graph output",
            ));
        }
        let mut layouts = BTreeMap::<_, Vec<Identifier>>::new();
        for name in &order {
            let ports = connections[name]
                .iter()
                .map(|(port, source)| {
                    let channels = match source {
                        Source::Input { input } => inputs[input].as_slice(),
                        Source::Processor { processor } => layouts[processor].as_slice(),
                    };
                    (port.as_str(), channels)
                })
                .collect();
            layouts.insert(name.clone(), processor_layout(&processors[name], &ports)?);
        }
        let output_channels = layouts[&output].clone();
        if sampler_bus_owner.is_some() && output_channels.len() != 2 {
            return Err(invalid("Effect bus requires a stereo graph output"));
        }
        Ok(Self {
            processors,
            inputs: inputs.into_keys().collect(),
            dependencies,
            order,
            layouts,
            output_channels,
            modulation,
            bindings: body.bindings,
            maximum_actions_per_batch: body.maximum_actions_per_batch,
        })
    }

    pub fn order(&self) -> &[Identifier] {
        &self.order
    }

    pub fn layouts(&self) -> &BTreeMap<Identifier, Vec<Identifier>> {
        &self.layouts
    }

    pub fn output_channels(&self) -> &[Identifier] {
        &self.output_channels
    }

    /// Modulation declarations checked against this graph's processors.
    pub fn modulation(&self) -> &Modulation {
        &self.modulation
    }

    /// Generator and follower bindings checked against the same graph.
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// Arrival plus intrinsic latency for each processor at a host sample rate.
    pub fn latencies(&self, sample_rate: i64) -> Result<BTreeMap<Identifier, i64>, Error> {
        if sample_rate <= 0 {
            return Err(invalid("effect sample rate must be positive"));
        }
        let mut result = BTreeMap::<_, i64>::new();
        for name in &self.order {
            let arrival = self.dependencies[name]
                .iter()
                .map(|node| result[node])
                .max()
                .unwrap_or(0);
            let latency = match &self.processors[name].0 {
                Definition::Limiter {
                    lookahead_seconds, ..
                } => {
                    let frames = (lookahead_seconds * sample_rate as f64).ceil();
                    if frames >= -(i64::MIN as f64) {
                        return Err(Error::ArithmeticRange);
                    }
                    frames as i64
                }
                Definition::Waveshaper { .. } => 48,
                Definition::FrequencyShifter { .. } => super::frequency_shifter::LATENCY as i64,
                Definition::SpectralFreeze { .. }
                | Definition::SpectralBlur { .. }
                | Definition::SpectralMorph { .. }
                | Definition::SpectralDenoiser { .. }
                | Definition::SpectralDelay { .. } => super::SPECTRAL_FREEZE_WINDOW_FRAMES as i64,
                Definition::ClickReducer { .. } => 1,
                Definition::Convolution {
                    partition_frames, ..
                } => *partition_frames,
                _ => 0,
            };
            result.insert(
                name.clone(),
                arrival.checked_add(latency).ok_or(Error::ArithmeticRange)?,
            );
        }
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    scope: Scope,
    #[serde(default)]
    owner: Option<Identifier>,
    inputs: Vec<Input>,
    processors: Vec<Processor>,
    connections: Vec<Connection>,
    output: Source,
    #[serde(default)]
    modulation: Option<Value>,
    #[serde(default)]
    bindings: Vec<Binding>,
    #[serde(default)]
    envelfos: Option<BTreeMap<Identifier, Value>>,
    #[serde(default)]
    event_connections: Vec<EnvelfoEventConnection>,
    #[serde(default, deserialize_with = "optional_declaration")]
    timebases: Option<Vec<Timebase>>,
    #[serde(default, deserialize_with = "optional_declaration")]
    assets: Option<Vec<AudioAsset>>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_block_frames: Option<Frames>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_voices: Option<i64>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_tails: Option<i64>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_action_batches: Option<i64>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_actions_per_batch: Option<i64>,
    #[serde(default, deserialize_with = "optional_declaration")]
    maximum_actions_per_frame: Option<i64>,
    #[serde(default, deserialize_with = "optional_declaration")]
    scheduling_lead_frames: Option<Frames>,
    #[serde(default, deserialize_with = "optional_declaration")]
    tail_retirement_fade_frames: Option<Frames>,
}

impl Body {
    fn validate_declarations(
        &self,
        records: usize,
        limits: PreparationLimits,
    ) -> Result<(), Error> {
        for (field, count) in [
            (
                "maximum_block_frames",
                self.maximum_block_frames.map(|frames| frames.0),
            ),
            ("maximum_voices", self.maximum_voices),
            ("maximum_tails", self.maximum_tails),
            ("maximum_action_batches", self.maximum_action_batches),
            ("maximum_actions_per_batch", self.maximum_actions_per_batch),
            ("maximum_actions_per_frame", self.maximum_actions_per_frame),
            (
                "scheduling_lead_frames",
                self.scheduling_lead_frames.map(|frames| frames.0),
            ),
            (
                "tail_retirement_fade_frames",
                self.tail_retirement_fade_frames.map(|frames| frames.0),
            ),
        ] {
            if count.is_some_and(|count| count <= 0) {
                return Err(invalid(format!("{field} must be positive")));
            }
        }
        if self.assets.is_none() && self.timebases.is_none() {
            return Ok(());
        }
        let clocks = self.timebases.as_deref().unwrap_or_default();
        let assets = self.assets.as_deref().unwrap_or_default();
        let records = records
            .checked_add(clocks.len())
            .and_then(|count| count.checked_add(assets.len()))
            .ok_or(Error::ArithmeticRange)?;
        limits.check_records(records)?;
        let clock_names: BTreeSet<_> = clocks.iter().map(Timebase::name).collect();
        if clock_names.len() != clocks.len() {
            return Err(invalid("duplicate effect timebase"));
        }
        let mut by_name = BTreeMap::new();
        for asset in assets {
            if by_name.insert(asset.asset.name(), asset).is_some() {
                return Err(invalid("duplicate effect asset"));
            }
            if !clock_names.contains(&asset.audio.timebase) {
                return Err(invalid("effect asset requires a declared local timebase"));
            }
            let channels: BTreeSet<_> = asset.audio.channels.iter().collect();
            if channels.is_empty()
                || channels.len() != asset.audio.channels.len()
                || channels.iter().any(|name| name.is_empty())
            {
                return Err(invalid("effect asset requires distinct named channels"));
            }
            if asset.audio.frames.is_some_and(|frames| frames.0 < 0)
                || (asset.asset.location().is_finite_audio_source() && asset.audio.frames.is_none())
            {
                return Err(invalid(
                    "effect asset requires a nonnegative audio extent for finite sources",
                ));
            }
        }
        for processor in &self.processors {
            if let Definition::Convolution { kernels, .. } = &processor.0 {
                for kernel in kernels {
                    let asset = by_name.get(&kernel.asset).ok_or_else(|| {
                        invalid(format!(
                            "unknown convolution asset {}",
                            kernel.asset.as_str()
                        ))
                    })?;
                    if !asset.asset.location().is_finite_audio_source()
                        || asset.audio.frames.is_none_or(|frames| frames.0 == 0)
                    {
                        return Err(invalid(
                            "convolution requires finite nonempty impulse assets",
                        ));
                    }
                    if !asset
                        .audio
                        .channels
                        .iter()
                        .any(|channel| channel == kernel.channel.as_str())
                    {
                        return Err(invalid(format!(
                            "unknown impulse channel {}",
                            kernel.channel.as_str()
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct AudioAsset {
    #[serde(flatten)]
    asset: Asset,
    audio: AudioDescription,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioDescription {
    timebase: Identifier,
    channels: Vec<String>,
    frames: Option<Frames>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "FrameWire")]
struct Frames(i64);

#[derive(Deserialize)]
#[serde(untagged)]
enum FrameWire {
    Integer(i64),
    Text(String),
}

impl TryFrom<FrameWire> for Frames {
    type Error = Error;

    fn try_from(value: FrameWire) -> Result<Self, Error> {
        let value = match value {
            FrameWire::Integer(value) => return Ok(Self(value)),
            FrameWire::Text(text) => quantity::exact(&text, "frames")?,
        };
        if value.denominator() != 1 {
            return Err(invalid("frame count must be an exact integer"));
        }
        Ok(Self(value.numerator()))
    }
}

fn optional_declaration<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    decoder: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(decoder).map(Some)
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Voice,
    Instrument,
    Master,
    Host,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    name: Identifier,
    channels: Vec<Identifier>,
    source: Stream,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Stream {
    Main,
    Host {
        #[serde(rename = "stream")]
        _stream: Identifier,
    },
    Instrument {
        #[serde(rename = "instrument")]
        _instrument: Identifier,
        #[serde(rename = "tap")]
        _tap: InstrumentTap,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum InstrumentTap {
    PreEffect,
    PostEffect,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    processor: Identifier,
    port: Identifier,
    source: Source,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Input { input: Identifier },
    Processor { processor: Identifier },
}

fn processor_ports(processor: &Processor) -> Vec<&str> {
    match &processor.0 {
        Definition::Mixer { inputs, .. } => inputs.iter().map(|port| port.name.as_str()).collect(),
        Definition::Crossfader { .. } => vec!["first", "second"],
        Definition::Compressor { .. } | Definition::Gate { .. } | Definition::Expander { .. } => {
            vec!["input", "detector"]
        }
        Definition::Multiply { .. } | Definition::SpectralMorph { .. } => {
            vec!["carrier", "modulator"]
        }
        _ => vec!["input"],
    }
}

fn processor_layout(
    processor: &Processor,
    ports: &BTreeMap<&str, &[Identifier]>,
) -> Result<Vec<Identifier>, Error> {
    let output = match &processor.0 {
        Definition::Follower { .. } => return names(["level"]),
        Definition::PitchTracker { .. } => {
            if ports["input"].len() != 1 {
                return Err(invalid("pitch tracker requires a mono input"));
            }
            return names(["level"]);
        }
        Definition::Mixer { inputs, .. } => {
            let layout = ports[inputs[0].name.as_str()];
            if ports.values().any(|&channels| channels != layout) {
                return Err(invalid(
                    "mixer and crossfader inputs require matching named layouts",
                ));
            }
            layout
        }
        Definition::Crossfader { .. }
        | Definition::Multiply { .. }
        | Definition::SpectralMorph { .. } => {
            let mut layouts = ports.values();
            let first = *layouts.next().expect("checked ports");
            if layouts.any(|&layout| layout != first) {
                return Err(invalid("processor inputs require matching named layouts"));
            }
            first
        }
        Definition::Matrix {
            input_channels,
            output_channels,
            ..
        }
        | Definition::Convolution {
            input_channels,
            output_channels,
            ..
        } => {
            if ports["input"] != input_channels {
                return Err(invalid("declared input layout must match its source"));
            }
            output_channels
        }
        Definition::Reverb { .. } => {
            let input = ports["input"];
            if input.len() != 1 && !input.iter().map(Identifier::as_str).eq(["left", "right"]) {
                return Err(invalid(
                    "reverb requires mono or named left/right stereo input",
                ));
            }
            return names(["left", "right"]);
        }
        Definition::SympatheticStrings { .. } => {
            let input = ports["input"];
            if !input.iter().map(Identifier::as_str).eq(["left", "right"]) {
                return Err(invalid(
                    "sympathetic strings require named left/right stereo input",
                ));
            }
            input
        }
        Definition::PlateReverb { .. } => {
            let input = ports["input"];
            if !input.iter().map(Identifier::as_str).eq(["left", "right"]) {
                return Err(invalid(
                    "plate reverb requires named left/right stereo input",
                ));
            }
            input
        }
        Definition::OversampledGate {
            detector_link: OversampledDetectorLink::CallbackHeldRight,
            ..
        }
        | Definition::OversampledCompressor {
            detector_link: OversampledDetectorLink::CallbackHeldRight,
            ..
        } => {
            let input = ports["input"];
            if !input.iter().map(Identifier::as_str).eq(["left", "right"]) {
                return Err(invalid(
                    "linked oversampled dynamics require named left/right stereo input",
                ));
            }
            input
        }
        Definition::MatrixDelay {
            feedback_matrix, ..
        } => {
            if feedback_matrix.len() != ports["input"].len() {
                return Err(invalid(
                    "delay feedback matrix must match its input channel count",
                ));
            }
            ports["input"]
        }
        _ => ports["input"],
    };
    Ok(output.to_vec())
}

fn check_audio_processor(
    processors: &BTreeMap<Identifier, Processor>,
    name: &Identifier,
) -> Result<(), Error> {
    let processor = processors
        .get(name)
        .ok_or_else(|| invalid("unknown audio source processor"))?;
    if matches!(
        processor.0,
        Definition::Follower { .. } | Definition::PitchTracker { .. }
    ) {
        return Err(invalid("follower analysis cannot be an audio source"));
    }
    Ok(())
}

fn layered_order(
    dependencies: &BTreeMap<Identifier, BTreeSet<Identifier>>,
) -> Result<Vec<Identifier>, Error> {
    let mut remaining = BTreeMap::new();
    let mut dependents = BTreeMap::<_, Vec<_>>::new();
    for (node, prerequisites) in dependencies {
        remaining.insert(node, prerequisites.len());
        for prerequisite in prerequisites {
            dependents.entry(prerequisite).or_default().push(node);
        }
    }
    let mut ready: Vec<_> = remaining
        .iter()
        .filter_map(|(&node, &count)| (count == 0).then_some(node))
        .collect();
    let mut order = Vec::new();
    while !ready.is_empty() {
        ready.sort_unstable();
        let mut next = Vec::new();
        for node in ready {
            order.push(node.clone());
            if let Some(children) = dependents.get(node) {
                for &child in children {
                    let count = remaining.get_mut(child).expect("known dependent");
                    *count -= 1;
                    if *count == 0 {
                        next.push(child);
                    }
                }
            }
        }
        ready = next;
    }
    if order.len() != dependencies.len() {
        return Err(invalid("processor graph contains a cycle"));
    }
    Ok(order)
}

fn names<const N: usize>(values: [&str; N]) -> Result<Vec<Identifier>, Error> {
    values
        .into_iter()
        .map(|name| Identifier::new(name.to_owned()))
        .collect()
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
