mod animation;
mod parameters;
mod performance;
pub use animation::ResolvedAnimation;
pub use performance::EventDelivery;
use performance::Instrument;

use super::{
    ArrangementScore, Part, PartScore, invalid,
    ports::{LightStream, MixBinding, OutputBinding, Stream},
};
use crate::{
    automation::{
        AutomationScore, ControlStream,
        placement::{ControlClip, Placement},
    },
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    events::StoredEvent,
    identifier::Identifier,
    interface::OutputSelection,
    interface::ParameterContract,
    light_animation::{AnimationScore, operation::Cue},
    recording::{self, RecordingScore},
    score::Score,
    sequence::EventStream,
    synth::score::{AudioOutput, AudioStream, PerformanceInput},
    time::{Rate, TickRange, Timebase, convert_exact_distance},
};
use std::collections::{BTreeMap, BTreeSet};

impl ArrangementScore {
    /// Validate the resolved arrangement's public stream graph and audio clips.
    ///
    /// The resolver receives the identity of the containing document and the
    /// authored reference. It returns a canonical document identity and a
    /// decoded score, after checking any reference pin. Inline scores inherit
    /// the containing document's identity for relative resolution.
    pub fn validate_resolved_streams<'a>(
        &'a self,
        identity: &'a str,
        limits: PreparationLimits,
        resolve: impl FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
    ) -> Result<(), Error> {
        self.resolve_streams(identity, limits, resolve).map(|_| ())
    }

    /// Resolve child scores once for stream validation and subsequent window requests.
    ///
    /// The resolver follows the same identity and integrity contract as
    /// [Self::validate_resolved_streams].
    pub fn resolve_streams<'a>(
        &'a self,
        identity: &'a str,
        limits: PreparationLimits,
        resolve: impl FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
    ) -> Result<ResolvedArrangement<'a>, Error> {
        let mut context = Resolution::new(resolve, identity, limits, "resolved arrangement parts")?;
        context
            .arrangement(self, identity, "root", 0)
            .map(ResolvedArrangement)
    }
}

/// A resolved arrangement stream graph that can serve multiple requests.
pub struct ResolvedArrangement<'a>(Ports<'a>);

impl ResolvedArrangement<'_> {
    /// Return the public input contract for a resolved instance. An empty path selects the root.
    pub fn input(
        &self,
        parts: &[Identifier],
        name: &Identifier,
    ) -> Result<PortContract<'_>, Error> {
        let (node, path) = self.0.descendant(parts)?;
        Ok(node.input(name, &path)?.contract)
    }

    /// Return the public output contract for a resolved instance. An empty path selects the root.
    pub fn output(
        &self,
        parts: &[Identifier],
        name: &Identifier,
    ) -> Result<PortContract<'_>, Error> {
        let (node, path) = self.0.descendant(parts)?;
        Ok(node.output(name, &path)?.contract)
    }

    /// Look up a clock declared on a resolved instance, including clocks unused by its ports.
    pub fn timebase(&self, parts: &[Identifier], name: &Identifier) -> Result<&Timebase, Error> {
        let (node, path) = self.0.descendant(parts)?;
        node.timebases
            .iter()
            .find(|clock| clock.name() == name)
            .ok_or_else(|| invalid(format!("{path}: unknown timebase {}", name.as_str())))
    }

    /// Return the start and optional exclusive end of an output in its native ticks.
    /// An empty part path selects the root arrangement.
    pub fn extent(
        &self,
        parts: &[Identifier],
        output: &Identifier,
    ) -> Result<(i64, Option<i64>), Error> {
        let (node, path) = self.0.descendant(parts)?;
        node.output(output, &path)?.extent(node, &path)
    }

    /// Return embedded events retimed to the selected output's clock.
    /// Outputs without embedded event payloads return `None`.
    pub fn events(
        &self,
        parts: &[Identifier],
        output: &Identifier,
    ) -> Result<Option<Vec<StoredEvent>>, Error> {
        let (node, path) = self.0.descendant(parts)?;
        let Some(positions) = &node.output(output, &path)?.events else {
            return Ok(None);
        };
        positions
            .events
            .iter()
            .zip(positions.converted_ticks([]))
            .map(|(event, tick)| {
                Ok(StoredEvent {
                    tick: tick?,
                    ..event.clone()
                })
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// Request native tick windows for selected public outputs or all outputs.
    ///
    /// Keys identify an instance path and a public output. Repeated requests
    /// for an output are reported as one enclosing window. Clip intersections
    /// are propagated individually so gaps do not request unrelated sources.
    pub fn evaluation_windows(
        &self,
        window: TickRange,
        outputs: Option<&[Identifier]>,
    ) -> Result<BTreeMap<(String, Identifier), TickRange>, Error> {
        self.0.evaluation_windows(window, outputs)
    }
}

impl Ports<'_> {
    fn evaluation_windows(
        &self,
        window: TickRange,
        outputs: Option<&[Identifier]>,
    ) -> Result<BTreeMap<(String, Identifier), TickRange>, Error> {
        if window.start() < 0 {
            return Err(invalid("evaluation requires a nonnegative interval"));
        }
        let mut requests = BTreeMap::new();
        let mut request = |name: &Identifier| self.request("root", name, window, &mut requests);
        match outputs {
            Some(outputs) => outputs.iter().try_for_each(&mut request)?,
            None => self.outputs.keys().copied().try_for_each(&mut request)?,
        };
        Ok(requests)
    }
}

struct Resolution<'a, F> {
    resolve: F,
    ancestry: Vec<&'a str>,
    remaining: usize,
    limit_name: &'static str,
}

impl<'a, F> Resolution<'a, F>
where
    F: FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
{
    fn new(
        resolve: F,
        identity: &'a str,
        limits: PreparationLimits,
        limit_name: &'static str,
    ) -> Result<Self, Error> {
        Ok(Self {
            resolve,
            ancestry: vec![identity],
            remaining: limits
                .max_records()
                .checked_sub(1)
                .ok_or(Error::Limit(limit_name))?,
            limit_name,
        })
    }

    fn children(
        &mut self,
        parts: &'a [Part],
        identity: &'a str,
        path: &str,
        depth: usize,
    ) -> Result<BTreeMap<&'a Identifier, Ports<'a>>, Error> {
        if depth >= 64 {
            return Err(Error::Limit("composition nesting depth"));
        }
        self.remaining = self
            .remaining
            .checked_sub(parts.len())
            .ok_or(Error::Limit(self.limit_name))?;

        let mut children = BTreeMap::new();
        for part in parts {
            let part_path = format!("{path}/{}", part.name.as_str());
            let ports = match &part.score {
                PartScore::Inline(child) => self.part(child, identity, &part_path, depth + 1)?,
                PartScore::Reference(reference) => {
                    let (id, child) = (self.resolve)(identity, reference)?;
                    if self.ancestry.contains(&id) {
                        return Err(invalid(format!(
                            "{part_path}: score reference cycle at {id}"
                        )));
                    }
                    self.ancestry.push(id);
                    let ports = self.part(child, id, &part_path, depth + 1)?;
                    self.ancestry.pop();
                    ports
                }
            };
            children.insert(&part.name, ports);
        }
        Ok(children)
    }

    fn arrangement(
        &mut self,
        score: &'a ArrangementScore,
        identity: &'a str,
        path: &str,
        depth: usize,
    ) -> Result<Ports<'a>, Error> {
        let children = self.children(&score.body().parts, identity, path, depth)?;
        let rate = score.timebase().rate();
        let mut inputs = BTreeMap::new();
        let mut supplied = BTreeSet::new();
        for input in score.inputs() {
            let child = children[&input.binding.part].input(&input.binding.input, path)?;
            let stream = PortContract::new(&input.stream, rate);
            stream.check(child.contract, false)?;
            supplied.insert((&input.binding.part, &input.binding.input));
            inputs.insert(
                &input.name,
                Input {
                    contract: stream,
                    downstream: std::iter::once(child.contract.rate)
                        .chain(child.downstream.iter().copied())
                        .collect(),
                    consumer: child.consumer,
                },
            );
        }
        for edge in &score.body().connections {
            let source = children[&edge.source.part].output(&edge.source.output, path)?;
            let target = children[&edge.destination.part].input(&edge.destination.input, path)?;
            source
                .contract
                .check(target.contract, source.events.is_some())?;
            if let Some(events) = &source.events {
                events.check_delivery(
                    target,
                    &format!("{path}/{}", edge.destination.part.as_str()),
                )?;
            }
            supplied.insert((&edge.destination.part, &edge.destination.input));
        }
        for (name, child) in &children {
            for input in child.inputs.keys() {
                if !supplied.contains(&(*name, *input)) {
                    return Err(invalid(format!(
                        "{path}/{}.{}: required input is not supplied",
                        name.as_str(),
                        input.as_str()
                    )));
                }
            }
        }

        let mut mix_ends = BTreeMap::new();
        for track in &score.body().tracks {
            mix_ends.insert(&track.name, 0);
        }
        for clip in &score.body().clips {
            let source = children[&clip.source.part].output(&clip.source.output, path)?;
            let track = score
                .body()
                .tracks
                .iter()
                .find(|track| track.name == clip.track)
                .expect("validated clip track");
            let destination = PortContract {
                stream: PortStream::Audio(&track.stream),
                rate,
            };
            source.contract.check(destination, false)?;
            let (start, end) = source.extent(&children[&clip.source.part], path)?;
            if clip.source_start < start || end.is_some_and(|end| clip.source_end > end) {
                return Err(invalid(format!(
                    "{path}/{}: clip exceeds source extent",
                    clip.name.as_str()
                )));
            }
            let end = clip.timeline_start + (clip.source_end - clip.source_start);
            let track_end = mix_ends.get_mut(&clip.track).expect("validated clip track");
            *track_end = (*track_end).max(end);
        }
        for bus in score.body().bus_order() {
            let end = score
                .body()
                .routes
                .iter()
                .filter(|route| &route.destination == bus)
                .map(|route| mix_ends[&route.source])
                .max()
                .unwrap_or(0);
            mix_ends.insert(bus, end);
        }

        let mut outputs = BTreeMap::new();
        for output in score.outputs() {
            let contract = PortContract::new(&output.stream, rate);
            let (evaluation, events) = match &output.binding {
                OutputBinding::Part(binding) => {
                    let child = children[&binding.part].output(&binding.output, path)?;
                    child.contract.check(contract, child.events.is_some())?;
                    let mut events = child.events.clone();
                    if let Some(events) = &mut events {
                        for tick in events.converted_ticks([rate]) {
                            tick?;
                        }
                        events.rates.push(rate);
                    }
                    (Evaluation::Forward(binding), events)
                }
                OutputBinding::Mix(binding) => {
                    let source = binding
                        .track
                        .as_ref()
                        .or(binding.bus.as_ref())
                        .expect("validated mix source");
                    (
                        Evaluation::Mix(
                            binding,
                            (
                                binding.start.unwrap_or(0),
                                binding.end.or(Some(mix_ends[source])),
                            ),
                        ),
                        None,
                    )
                }
            };
            outputs.insert(
                &output.name,
                Output {
                    contract,
                    evaluation,
                    events,
                },
            );
        }
        let parameters = parameters::arrangement_contracts(score, &children)?;
        let controls = parameters::prepare_controls(score, &children, path)?;
        Ok(Ports {
            inputs,
            outputs,
            parameters,
            timebases: std::slice::from_ref(score.timebase()),
            body: Body::Arrangement {
                score,
                children,
                controls,
            },
        })
    }

    fn part(
        &mut self,
        score: &'a Score,
        identity: &'a str,
        path: &str,
        depth: usize,
    ) -> Result<Ports<'a>, Error> {
        let ports = match score {
            Score::Arrangement(score) => return self.arrangement(score, identity, path, depth),
            Score::Animation(score) => return self.animation(score, identity, path, depth),
            Score::SynthInstrument(score) => instrument(
                score.timebases(),
                score.input(),
                score.output(),
                Instrument::Synth(score.body()),
            ),
            Score::Instrument(score) => {
                let mut ports = instrument(
                    score.timebases(),
                    score.input(),
                    score.output(),
                    Instrument::Sampler(score.slots()),
                );
                for export in score.parameters() {
                    ports
                        .parameters
                        .insert(export.name(), score.parameter_contract(export)?);
                }
                ports
            }
            Score::Recording(score) => recording(score),
            Score::Sequence(score) => {
                let body = score.body();
                let mut ports = Ports {
                    timebases: score.timebases(),
                    ..Ports::default()
                };
                for output in score.outputs() {
                    let rate = rate(score.timebases(), &output.stream.timebase);
                    ports.outputs.insert(
                        &output.name,
                        Output {
                            contract: PortContract {
                                stream: PortStream::Event(&output.stream),
                                rate,
                            },
                            evaluation: Evaluation::Leaf((body.start(), Some(body.end()))),
                            events: Some(EventPositions {
                                events: body.events(),
                                rates: vec![rate],
                            }),
                        },
                    );
                }
                ports
            }
            Score::Automation(score) => {
                let output = score.output();
                let mut ports = Ports {
                    body: Body::Automation(score),
                    timebases: std::slice::from_ref(score.timebase()),
                    ..Ports::default()
                };
                ports.outputs.insert(
                    &output.name,
                    Output {
                        contract: PortContract {
                            stream: PortStream::Control(&output.stream),
                            rate: score.timebase().rate(),
                        },
                        evaluation: Evaluation::Leaf((0, None)),
                        events: None,
                    },
                );
                ports
            }
            _ => {
                return Err(invalid(format!(
                    "{path}: score cannot be instantiated in an arrangement"
                )));
            }
        };
        Ok(ports)
    }
}

#[derive(Default)]
struct Ports<'a> {
    inputs: BTreeMap<&'a Identifier, Input<'a>>,
    outputs: BTreeMap<&'a Identifier, Output<'a>>,
    parameters: BTreeMap<&'a Identifier, ParameterContract>,
    timebases: &'a [Timebase],
    body: Body<'a>,
}

#[derive(Default)]
enum Body<'a> {
    #[default]
    Leaf,
    Automation(&'a AutomationScore),
    Arrangement {
        score: &'a ArrangementScore,
        children: BTreeMap<&'a Identifier, Ports<'a>>,
        controls: Vec<(&'a ControlClip, Placement)>,
    },
    Animation {
        score: &'a AnimationScore,
        children: BTreeMap<&'a Identifier, Ports<'a>>,
        cues: Vec<(&'a Cue, TickRange)>,
    },
}

impl<'a> Body<'a> {
    fn children(&self) -> Option<&BTreeMap<&'a Identifier, Ports<'a>>> {
        match self {
            Self::Animation { children, .. } | Self::Arrangement { children, .. } => Some(children),
            Self::Leaf | Self::Automation(_) => None,
        }
    }
}

impl<'a> Ports<'a> {
    fn descendant(&self, parts: &[Identifier]) -> Result<(&Ports<'a>, String), Error> {
        let mut node = self;
        let mut path = String::from("root");
        for part in parts {
            let children = node.body.children().ok_or_else(|| {
                invalid(format!(
                    "{path}: instance path descends through a leaf score"
                ))
            })?;
            path.push('/');
            path.push_str(part.as_str());
            node = children
                .get(part)
                .ok_or_else(|| invalid(format!("{path}: unknown part")))?;
        }
        Ok((node, path))
    }

    fn input(&self, name: &Identifier, path: &str) -> Result<&Input<'a>, Error> {
        self.inputs
            .get(name)
            .ok_or_else(|| invalid(format!("{path}: unknown public input {}", name.as_str())))
    }

    fn output(&self, name: &Identifier, path: &str) -> Result<&Output<'a>, Error> {
        self.outputs
            .get(name)
            .ok_or_else(|| invalid(format!("{path}: unknown public output {}", name.as_str())))
    }

    fn request(
        &self,
        path: &str,
        name: &Identifier,
        window: TickRange,
        requests: &mut BTreeMap<(String, Identifier), TickRange>,
    ) -> Result<(), Error> {
        let port = self.output(name, path)?;
        if !matches!(self.body, Body::Automation(_)) {
            let (start, end) = port.extent(self, path)?;
            if window.start() < start || end.is_some_and(|end| window.end() > end) {
                return Err(invalid(format!(
                    "{path}.{}: request exceeds output extent",
                    name.as_str()
                )));
            }
        }
        let request = requests
            .entry((path.into(), name.clone()))
            .or_insert(window);
        *request = TickRange::new(
            request.start().min(window.start()),
            request.end().max(window.end()),
        )?;

        if let Body::Animation {
            score,
            children,
            cues,
        } = &self.body
        {
            return animation::request(score, children, cues, path, window, requests);
        }
        let Body::Arrangement {
            score,
            children,
            controls,
        } = &self.body
        else {
            return Ok(());
        };
        match &port.evaluation {
            Evaluation::Leaf(_) => unreachable!("arrangements export forwarded or mix outputs"),
            Evaluation::Forward(selection) => {
                let child = &children[&selection.part];
                let child_path = format!("{path}/{}", selection.part.as_str());
                let source = child.output(&selection.output, &child_path)?;
                let convert = |tick| exact_tick(tick, port.contract.rate, source.contract.rate);
                let native_window =
                    TickRange::new(convert(window.start())?, convert(window.end())?)?;
                child.request(&child_path, &selection.output, native_window, requests)?;
            }
            Evaluation::Mix(mix, _) => {
                let source = mix
                    .track
                    .as_ref()
                    .or(mix.bus.as_ref())
                    .expect("validated mix source");
                let mut relevant = BTreeSet::from([source]);
                for bus in score.body().bus_order().iter().rev() {
                    if relevant.contains(bus) {
                        relevant.extend(
                            score
                                .body()
                                .routes
                                .iter()
                                .filter(|route| route.destination == *bus)
                                .map(|route| &route.source),
                        );
                    }
                }
                for clip in &score.body().clips {
                    if !relevant.contains(&clip.track) {
                        continue;
                    }
                    let start = window.start().max(clip.timeline_start);
                    let timeline_end = clip.timeline_start + (clip.source_end - clip.source_start);
                    let end = window.end().min(timeline_end);
                    if start < end {
                        let native_window = TickRange::new(
                            clip.source_start + (start - clip.timeline_start),
                            clip.source_start + (end - clip.timeline_start),
                        )?;
                        let child_path = format!("{path}/{}", clip.source.part.as_str());
                        children[&clip.source.part].request(
                            &child_path,
                            &clip.source.output,
                            native_window,
                            requests,
                        )?;
                    }
                }
                for (clip, placement) in controls {
                    if let Some(native_window) = placement.source_request(window)? {
                        let source = clip.source();
                        let child_path = format!("{path}/{}", source.part.as_str());
                        children[&source.part].request(
                            &child_path,
                            &source.output,
                            native_window,
                            requests,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

struct Input<'a> {
    contract: PortContract<'a>,
    downstream: Vec<Rate>,
    consumer: Instrument<'a>,
}

struct Output<'a> {
    contract: PortContract<'a>,
    evaluation: Evaluation<'a>,
    events: Option<EventPositions<'a>>,
}

impl Output<'_> {
    fn extent(&self, node: &Ports<'_>, path: &str) -> Result<Extent, Error> {
        match self.evaluation {
            Evaluation::Leaf(extent) | Evaluation::Mix(_, extent) => Ok(extent),
            Evaluation::Forward(selection) => {
                let Body::Arrangement { children, .. } = &node.body else {
                    unreachable!("only arrangements forward scores")
                };
                let child = &children[&selection.part];
                let source = child.output(&selection.output, path)?;
                let (start, end) = source.extent(child, path)?;
                let convert = |tick| exact_tick(tick, source.contract.rate, self.contract.rate);
                Ok((convert(start)?, end.map(convert).transpose()?))
            }
        }
    }
}

type Extent = (i64, Option<i64>);

enum Evaluation<'a> {
    Leaf(Extent),
    Forward(&'a OutputSelection),
    Mix(&'a MixBinding, Extent),
}

#[derive(Clone)]
struct EventPositions<'a> {
    events: &'a [StoredEvent],
    rates: Vec<Rate>,
}

impl EventPositions<'_> {
    fn converted_ticks(
        &self,
        rates: impl IntoIterator<Item = Rate> + Clone,
    ) -> impl Iterator<Item = Result<i64, Error>> {
        self.events.iter().map(move |event| {
            self.rates
                .iter()
                .copied()
                .chain(rates.clone())
                .try_fold(
                    (event.tick, self.rates[0]),
                    |(tick, source), destination| {
                        Ok((exact_tick(tick, source, destination)?, destination))
                    },
                )
                .map(|(tick, _)| tick)
        })
    }
}

/// A public stream and the exact rate of its declared timebase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortContract<'a> {
    pub stream: PortStream<'a>,
    pub rate: Rate,
}

impl<'a> PortContract<'a> {
    fn new(stream: &'a Stream, rate: Rate) -> Self {
        let stream = match stream {
            Stream::Audio(stream) => PortStream::Audio(stream),
            Stream::Event(stream) => PortStream::Event(stream),
            Stream::Light(stream) => PortStream::Light(stream),
            Stream::Control(stream) => PortStream::Control(stream),
        };
        Self { stream, rate }
    }

    fn check(self, target: Self, known_events: bool) -> Result<(), Error> {
        let (numerator, denominator) = clock_ratio(self.rate, target.rate);
        let same_rate = numerator == denominator;
        let compatible = match (self.stream, target.stream) {
            (PortStream::Audio(a), PortStream::Audio(b)) => same_rate && a.channels == b.channels,
            (PortStream::Light(a), PortStream::Light(b)) => {
                same_rate
                    && a.components == b.components
                    && a.interpretation == b.interpretation
                    && a.layout == b.layout
            }
            (PortStream::Event(a), PortStream::Event(b))
                if a.kinds.iter().all(|kind| b.kinds.contains(kind)) =>
            {
                if !known_events && numerator % denominator != 0 {
                    return Err(invalid(
                        "exact event-clock conversion requires payload positions",
                    ));
                }
                true
            }
            _ => false,
        };
        if !compatible {
            return Err(invalid("incompatible stream contracts"));
        }
        Ok(())
    }
}

fn clock_ratio(source: Rate, target: Rate) -> (u128, u128) {
    (
        target.numerator() as u128 * source.denominator() as u128,
        source.numerator() as u128 * target.denominator() as u128,
    )
}

/// The typed stream declaration on a resolved public port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PortStream<'a> {
    Audio(&'a AudioStream),
    Event(&'a EventStream),
    Light(&'a LightStream),
    Control(&'a ControlStream),
}

fn instrument<'a>(
    clocks: &'a [Timebase],
    input: &'a PerformanceInput,
    output: &'a AudioOutput,
    consumer: Instrument<'a>,
) -> Ports<'a> {
    Ports {
        inputs: BTreeMap::from([(
            &input.name,
            Input {
                contract: PortContract {
                    stream: PortStream::Event(&input.stream),
                    rate: rate(clocks, &input.stream.timebase),
                },
                downstream: Vec::new(),
                consumer,
            },
        )]),
        outputs: BTreeMap::from([(
            &output.name,
            Output {
                contract: PortContract {
                    stream: PortStream::Audio(&output.stream),
                    rate: rate(clocks, &output.stream.timebase),
                },
                evaluation: Evaluation::Leaf((0, None)),
                events: None,
            },
        )]),
        body: Body::Leaf,
        parameters: BTreeMap::new(),
        timebases: clocks,
    }
}

fn recording(score: &RecordingScore) -> Ports<'_> {
    let mut ports = Ports {
        timebases: score.timebases(),
        ..Ports::default()
    };
    for output in score.outputs() {
        let source = score
            .body()
            .streams
            .iter()
            .find(|stream| stream.name() == &output.binding.stream)
            .expect("validated recording stream");
        let (stream, clock, extent) = match (&output.stream, source) {
            (recording::OutputStream::Audio(stream), recording::Stream::Audio(track)) => (
                PortStream::Audio(stream),
                &stream.timebase,
                (0, Some(track.end)),
            ),
            (recording::OutputStream::Events(stream), recording::Stream::Events(track)) => (
                PortStream::Event(stream),
                &stream.timebase,
                (
                    track
                        .fragments
                        .iter()
                        .filter_map(|fragment| fragment.start)
                        .min()
                        .unwrap_or(0),
                    Some(
                        track
                            .fragments
                            .iter()
                            .filter_map(|fragment| fragment.end)
                            .max()
                            .unwrap_or(0),
                    ),
                ),
            ),
            _ => unreachable!("validated recording stream family"),
        };
        ports.outputs.insert(
            &output.name,
            Output {
                contract: PortContract {
                    stream,
                    rate: rate(score.timebases(), clock),
                },
                evaluation: Evaluation::Leaf(extent),
                events: None,
            },
        );
    }
    ports
}

fn rate(clocks: &[Timebase], name: &Identifier) -> Rate {
    clocks
        .iter()
        .find(|clock| clock.name() == name)
        .expect("validated port timebase")
        .rate()
}

fn exact_tick(tick: i64, source: Rate, target: Rate) -> Result<i64, Error> {
    let magnitude = i128::from(convert_exact_distance(tick.unsigned_abs(), source, target)?);
    i64::try_from(if tick < 0 { -magnitude } else { magnitude }).map_err(|_| Error::ArithmeticRange)
}
