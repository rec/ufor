use super::{
    ArrangementScore, PartScore, invalid,
    ports::{LightStream, OutputBinding, Stream},
};
use crate::{
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    events::StoredEvent,
    identifier::Identifier,
    recording::{self, RecordingScore},
    score::Score,
    sequence::EventStream,
    synth::score::{AudioOutput, AudioStream, PerformanceInput},
    time::{Rate, Timebase, convert_exact_distance},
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
        mut resolve: impl FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
    ) -> Result<(), Error> {
        let mut context = Resolution {
            resolve: &mut resolve,
            ancestry: vec![identity],
            remaining: limits
                .max_records()
                .checked_sub(1)
                .ok_or(Error::Limit("resolved arrangement parts"))?,
        };
        context.arrangement(self, identity, self.name(), 0)?;
        Ok(())
    }
}

struct Resolution<'a, F> {
    resolve: F,
    ancestry: Vec<&'a str>,
    remaining: usize,
}

impl<'a, F> Resolution<'a, F>
where
    F: FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
{
    fn arrangement(
        &mut self,
        score: &'a ArrangementScore,
        identity: &'a str,
        path: &str,
        depth: usize,
    ) -> Result<Ports<'a>, Error> {
        if depth >= 64 {
            return Err(Error::Limit("arrangement nesting depth"));
        }
        self.remaining = self
            .remaining
            .checked_sub(score.body().parts.len())
            .ok_or(Error::Limit("resolved arrangement parts"))?;

        let mut children = BTreeMap::new();
        for part in &score.body().parts {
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

        let rate = score.timebase().rate();
        let mut inputs = BTreeMap::new();
        let mut supplied = BTreeSet::new();
        for input in score.inputs() {
            let child = children[&input.binding.part].input(&input.binding.input, path)?;
            let stream = Contract::new(&input.stream, rate);
            stream.check(child.contract, false)?;
            supplied.insert((&input.binding.part, &input.binding.input));
            inputs.insert(
                &input.name,
                Input {
                    contract: stream,
                    downstream: std::iter::once(child.contract.rate)
                        .chain(child.downstream.iter().copied())
                        .collect(),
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
                events.check_delivery(target)?;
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
            let destination = Contract {
                stream: StreamRef::Audio(&track.stream),
                rate,
            };
            source.contract.check(destination, false)?;
            let (start, end) = source.extent;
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
            let contract = Contract::new(&output.stream, rate);
            let (extent, events) = match &output.binding {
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
                    (child.extent, events)
                }
                OutputBinding::Mix(binding) => {
                    let source = binding
                        .track
                        .as_ref()
                        .or(binding.bus.as_ref())
                        .expect("validated mix source");
                    (
                        (
                            binding.start.unwrap_or(0),
                            binding.end.or(Some(mix_ends[source])),
                        ),
                        None,
                    )
                }
            };
            outputs.insert(
                &output.name,
                Output {
                    contract,
                    extent,
                    events,
                },
            );
        }
        Ok(Ports { inputs, outputs })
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
            Score::SynthInstrument(score) => {
                instrument(score.timebases(), score.input(), score.output())
            }
            Score::Instrument(score) => {
                instrument(score.timebases(), score.input(), score.output())
            }
            Score::Recording(score) => recording(score),
            Score::Sequence(score) => {
                let body = score.body();
                let mut ports = Ports::default();
                for output in score.outputs() {
                    let rate = rate(score.timebases(), &output.stream.timebase);
                    ports.outputs.insert(
                        &output.name,
                        Output {
                            contract: Contract {
                                stream: StreamRef::Event(&output.stream),
                                rate,
                            },
                            extent: (0, None),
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
                let mut ports = Ports::default();
                ports.outputs.insert(
                    &output.name,
                    Output {
                        contract: Contract {
                            stream: StreamRef::Control,
                            rate: score.timebase().rate(),
                        },
                        extent: (0, None),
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
}

impl<'a> Ports<'a> {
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
}

struct Input<'a> {
    contract: Contract<'a>,
    downstream: Vec<Rate>,
}

struct Output<'a> {
    contract: Contract<'a>,
    extent: (i64, Option<i64>),
    events: Option<EventPositions<'a>>,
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

    fn check_delivery(&self, target: &Input<'_>) -> Result<(), Error> {
        for tick in self.converted_ticks(
            std::iter::once(target.contract.rate).chain(target.downstream.iter().copied()),
        ) {
            if tick? < 0 {
                return Err(invalid("negative performance positions are unsupported"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Contract<'a> {
    stream: StreamRef<'a>,
    rate: Rate,
}

impl<'a> Contract<'a> {
    fn new(stream: &'a Stream, rate: Rate) -> Self {
        let stream = match stream {
            Stream::Audio(stream) => StreamRef::Audio(stream),
            Stream::Event(stream) => StreamRef::Event(stream),
            Stream::Light(stream) => StreamRef::Light(stream),
            Stream::Control(_) => StreamRef::Control,
        };
        Self { stream, rate }
    }

    fn check(self, target: Self, known_events: bool) -> Result<(), Error> {
        let numerator = target.rate.numerator() as u128 * self.rate.denominator() as u128;
        let denominator = self.rate.numerator() as u128 * target.rate.denominator() as u128;
        let same_rate = numerator == denominator;
        let compatible = match (self.stream, target.stream) {
            (StreamRef::Audio(a), StreamRef::Audio(b)) => same_rate && a.channels == b.channels,
            (StreamRef::Light(a), StreamRef::Light(b)) => {
                same_rate
                    && a.components == b.components
                    && a.interpretation == b.interpretation
                    && a.layout == b.layout
            }
            (StreamRef::Event(a), StreamRef::Event(b))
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

#[derive(Clone, Copy)]
enum StreamRef<'a> {
    Audio(&'a AudioStream),
    Event(&'a EventStream),
    Light(&'a LightStream),
    Control,
}

fn instrument<'a>(
    clocks: &[Timebase],
    input: &'a PerformanceInput,
    output: &'a AudioOutput,
) -> Ports<'a> {
    Ports {
        inputs: BTreeMap::from([(
            &input.name,
            Input {
                contract: Contract {
                    stream: StreamRef::Event(&input.stream),
                    rate: rate(clocks, &input.stream.timebase),
                },
                downstream: Vec::new(),
            },
        )]),
        outputs: BTreeMap::from([(
            &output.name,
            Output {
                contract: Contract {
                    stream: StreamRef::Audio(&output.stream),
                    rate: rate(clocks, &output.stream.timebase),
                },
                extent: (0, None),
                events: None,
            },
        )]),
    }
}

fn recording(score: &RecordingScore) -> Ports<'_> {
    let mut ports = Ports::default();
    for output in score.outputs() {
        let source = score
            .body()
            .streams
            .iter()
            .find(|stream| stream.name() == &output.binding.stream)
            .expect("validated recording stream");
        let (stream, clock, extent) = match (&output.stream, source) {
            (recording::OutputStream::Audio(stream), recording::Stream::Audio(track)) => (
                StreamRef::Audio(stream),
                &stream.timebase,
                (0, Some(track.end)),
            ),
            (recording::OutputStream::Events(stream), recording::Stream::Events(_)) => {
                (StreamRef::Event(stream), &stream.timebase, (0, None))
            }
            _ => unreachable!("validated recording stream family"),
        };
        ports.outputs.insert(
            &output.name,
            Output {
                contract: Contract {
                    stream,
                    rate: rate(score.timebases(), clock),
                },
                extent,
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
