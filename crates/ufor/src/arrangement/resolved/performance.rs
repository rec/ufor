use super::{Body, EvaluationWindows, EventPositions, Input, Ports, ResolvedArrangement, invalid};
use crate::{
    error::Error,
    events::{Action, PerformanceEvent, PerformancePayload, StoredPayload},
    identifier::Identifier,
    samples::slots::PreparedSlots,
    synth::SynthInstrument,
    time::{Rate, TickRange},
};
use std::cmp::Ordering;

/// A stored performance event delivered at a receiver's native tick.
#[derive(Clone, Debug, PartialEq)]
pub struct EventDelivery {
    pub part: String,
    pub input: Identifier,
    pub event: PerformanceEvent,
}

impl ResolvedArrangement<'_> {
    /// Trace the stored events needed by the requested instrument outputs.
    ///
    /// Events before the render window are included for state reconstruction.
    /// Events at the exclusive end are omitted. Stored sequences are resolved
    /// internally, while root inputs and externally recorded events require a host.
    pub fn performance_trace(
        &self,
        window: TickRange,
        outputs: Option<&[Identifier]>,
    ) -> Result<Vec<EventDelivery>, Error> {
        let windows = self.evaluation_windows(window, outputs)?;
        self.trace_windows(&windows)
    }

    /// Validate public export bounds while requesting extra history and
    /// lookahead for the root mix. Forwarded ports retain their own bounds.
    pub fn render_inputs(
        &self,
        window: TickRange,
        mix_window: TickRange,
        outputs: &[Identifier],
    ) -> Result<(EvaluationWindows, Vec<EventDelivery>), Error> {
        if mix_window.start() < 0
            || mix_window.start() > window.start()
            || mix_window.end() < window.end()
        {
            return Err(invalid("mix processing interval must contain the export"));
        }
        let mut windows = EvaluationWindows::new();
        for output in outputs {
            self.0
                .request_with_history("root", output, window, mix_window, &mut windows)?;
        }
        let events = self.trace_windows(&windows)?;
        Ok((windows, events))
    }

    fn trace_windows(&self, windows: &EvaluationWindows) -> Result<Vec<EventDelivery>, Error> {
        let mut deliveries = Vec::new();
        for ((path, output_name), window) in windows {
            let mut node = &self.0;
            let mut ancestry = Vec::new();
            for segment in path.split('/').skip(1) {
                let children = node
                    .body
                    .children()
                    .expect("window paths refer to existing instances");
                let (name, child) = children
                    .get_key_value(&Identifier::new(segment.into())?)
                    .expect("window paths refer to existing parts");
                ancestry.push((node, *name));
                node = child;
            }
            if !matches!(node.body, Body::Leaf) || node.inputs.is_empty() {
                continue;
            }
            let cutoff =
                PhysicalTime::new(window.end(), node.output(output_name, path)?.contract.rate);
            for (&name, input) in &node.inputs {
                input.consumer.check_offline_support(path)?;
                let (source, target) = input_source(&ancestry, name)?;
                let native_rate = input.contract.rate;
                for event in source.validated(target, path) {
                    let (tick, ordinal, payload) = event?;
                    let position = PhysicalTime::new(tick, native_rate);
                    if position.compare(cutoff) == Ordering::Less {
                        deliveries.push((
                            position,
                            EventDelivery {
                                part: path.clone(),
                                input: name.clone(),
                                event: PerformanceEvent {
                                    tick,
                                    ordinal,
                                    payload: payload.clone(),
                                },
                            },
                        ));
                    }
                }
            }
        }
        deliveries.sort_by(|(a_time, a), (b_time, b)| {
            a_time
                .compare(*b_time)
                .then_with(|| a.event.ordinal.cmp(&b.event.ordinal))
                .then_with(|| a.part.cmp(&b.part))
                .then_with(|| a.input.cmp(&b.input))
        });
        Ok(deliveries
            .into_iter()
            .map(|(_, delivery)| delivery)
            .collect())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Instrument<'a> {
    Sampler(&'a PreparedSlots),
    Synth(&'a SynthInstrument),
}

impl Instrument<'_> {
    fn check_offline_support(self, path: &str) -> Result<(), Error> {
        if matches!(self, Self::Sampler(slots) if slots.has_random_or_shuffled_selection) {
            return Err(invalid(format!(
                "{path}: random/shuffle selection requires standalone sample preparation"
            )));
        }
        Ok(())
    }

    fn validate(self, path: &str, payload: &PerformancePayload) -> Result<(), Error> {
        let controls = match self {
            Self::Sampler(slots) => slots.controls(),
            Self::Synth(instrument) => instrument.controls(),
        };
        match payload.action() {
            Action::Trigger {
                pitch_hz,
                key,
                velocity,
                ..
            } => {
                payload.validate_controls(controls)?;
                if pitch_hz.is_none() {
                    let requires_pitch = match self {
                        Self::Sampler(slots) => slots.eligibility().requires_pitch(*key, *velocity),
                        Self::Synth(instrument) => {
                            instrument.voices().voices().iter().any(|voice| {
                                let mapping = voice.template().mapping();
                                mapping.pitch_tracking() && mapping.accepts_note(*key, *velocity)
                            })
                        }
                    };
                    if requires_pitch {
                        return Err(invalid(format!(
                            "{path}: pitch-tracked trigger requires pitch_hz"
                        )));
                    }
                }
                Ok(())
            }
            Action::Release { .. } | Action::ControlChange { .. } => {
                payload.validate_controls(controls)
            }
            Action::KeyPressure { .. } => Ok(()),
            _ => Err(invalid("instrument accepts only performance events")),
        }
    }
}

impl EventPositions<'_> {
    pub(super) fn check_delivery(&self, target: &Input<'_>, path: &str) -> Result<(), Error> {
        for event in self.validated(target, path) {
            event?;
        }
        Ok(())
    }

    fn validated<'a>(
        &'a self,
        target: &'a Input<'_>,
        path: &'a str,
    ) -> impl Iterator<Item = Result<(i64, u64, &'a PerformancePayload), Error>> + 'a {
        let rates = std::iter::once(target.contract.rate).chain(target.downstream.iter().copied());
        self.events
            .iter()
            .zip(self.converted_ticks(rates))
            .map(move |(event, tick)| {
                let tick = tick?;
                if tick < 0 {
                    return Err(invalid("negative performance positions are unsupported"));
                }
                let StoredPayload::Performance(payload) = &event.payload else {
                    return Err(invalid("instrument accepts only performance events"));
                };
                target.consumer.validate(path, payload)?;
                Ok((tick, event.ordinal, payload))
            })
    }
}

fn input_source<'graph, 'score>(
    ancestry: &[(&'graph Ports<'score>, &'score Identifier)],
    mut name: &'score Identifier,
) -> Result<(&'graph EventPositions<'score>, &'graph Input<'score>), Error> {
    for &(parent, child) in ancestry.iter().rev() {
        let Body::Arrangement {
            score, children, ..
        } = &parent.body
        else {
            unreachable!("only arrangements have child instances");
        };
        if let Some(edge) = score
            .body()
            .connections
            .iter()
            .find(|edge| &edge.destination.part == child && &edge.destination.input == name)
        {
            let source = children[&edge.source.part].output(&edge.source.output, score.name())?;
            let events = source.events.as_ref().ok_or_else(|| {
                invalid(format!(
                    "{}: event payload requires a host provider",
                    edge.source.part.as_str()
                ))
            })?;
            return Ok((events, children[child].input(name, score.name())?));
        }
        name = &score
            .inputs()
            .iter()
            .find(|port| &port.binding.part == child && &port.binding.input == name)
            .expect("validated required input")
            .name;
    }
    Err(invalid(
        "offline evaluation requires supplied root input events",
    ))
}

#[derive(Clone, Copy)]
struct PhysicalTime {
    whole: u128,
    remainder: u128,
    denominator: u128,
}

impl PhysicalTime {
    fn new(tick: i64, rate: Rate) -> Self {
        let numerator = u128::try_from(tick).expect("validated nonnegative position")
            * rate.denominator() as u128;
        let denominator = rate.numerator() as u128;
        Self {
            whole: numerator / denominator,
            remainder: numerator % denominator,
            denominator,
        }
    }

    fn compare(self, other: Self) -> Ordering {
        // Each remainder is less than an i64 denominator. Comparing the
        // fractions after their whole parts keeps the products within u128.
        self.whole.cmp(&other.whole).then_with(|| {
            (self.remainder * other.denominator).cmp(&(other.remainder * self.denominator))
        })
    }
}
