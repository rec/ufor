use super::{
    Body, Evaluation, Output, PortContract, PortStream, Ports, Resolution, clock_ratio, invalid,
    parameters,
};
use crate::{
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    interface::{OutputSelection, ParameterContract, ParameterValue},
    light_animation::{
        AnimationScore,
        operation::{Composition, Cue, Operation, logical_tick},
    },
    score::Score,
    time::TickRange,
};
use std::collections::BTreeMap;

impl AnimationScore {
    /// Resolve child scores and validate light contracts, extents, and parameter exports.
    /// The caller supplies canonical identities and checks reference integrity.
    pub fn resolve_streams<'a>(
        &'a self,
        identity: &'a str,
        limits: PreparationLimits,
        resolve: impl FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
    ) -> Result<ResolvedAnimation<'a>, Error> {
        let mut context = Resolution::new(resolve, identity, limits, "resolved animation parts")?;
        context
            .animation(self, identity, "root", 0)
            .map(ResolvedAnimation)
    }
}

/// A prepared light composition that reuses resolved sources across requests.
pub struct ResolvedAnimation<'a>(Ports<'a>);

impl ResolvedAnimation<'_> {
    /// Return the start and optional exclusive end of an output in its native ticks.
    pub fn extent(
        &self,
        parts: &[Identifier],
        output: &Identifier,
    ) -> Result<(i64, Option<i64>), Error> {
        let (node, path) = self.0.descendant(parts)?;
        node.output(output, &path)?.extent(node, &path)
    }

    /// Compute the windows needed for a root request, including child pre-roll.
    pub fn evaluation_windows(
        &self,
        window: TickRange,
    ) -> Result<BTreeMap<(String, Identifier), TickRange>, Error> {
        self.0.evaluation_windows(window, None)
    }

    pub fn parameter_contract(
        &self,
        parts: &[Identifier],
        name: &Identifier,
    ) -> Result<&ParameterContract, Error> {
        self.0.parameter_contract(parts, name)
    }

    /// Apply root overrides and authored defaults, yielding public values by instance path.
    pub fn configure_parameters(
        &self,
        overrides: &BTreeMap<Identifier, ParameterValue>,
    ) -> Result<BTreeMap<String, BTreeMap<Identifier, f64>>, Error> {
        self.0.configure_parameters(overrides)
    }
}

impl<'a, F> Resolution<'a, F>
where
    F: FnMut(&str, &ScoreReference) -> Result<(&'a str, &'a Score), Error>,
{
    pub(super) fn animation(
        &mut self,
        score: &'a AnimationScore,
        identity: &'a str,
        path: &str,
        depth: usize,
    ) -> Result<Ports<'a>, Error> {
        let body = score.body();
        let children = self.children(&body.parts, identity, path, depth)?;
        let output = score.output();
        let rate = score.timebase().rate();
        let is_place = matches!(
            &body.operation,
            Operation::Composition(Composition::Place { .. })
        );
        let mut sources = BTreeMap::new();
        for source in body.operation.sources() {
            if sources.contains_key(source) {
                continue;
            }
            let child = &children[&source.part];
            let child_path = format!("{path}/{}", source.part.as_str());
            let port = child.output(&source.output, &child_path)?;
            let PortStream::Light(stream) = port.contract.stream else {
                return Err(invalid(format!(
                    "{child_path}: light operation requires a light source"
                )));
            };
            let (numerator, denominator) = clock_ratio(port.contract.rate, rate);
            if numerator != denominator {
                return Err(invalid(format!(
                    "{child_path}: light sources must share the logical update rate"
                )));
            }
            if stream.interpretation != output.stream.interpretation {
                return Err(invalid(format!(
                    "{child_path}: light interpretations require an explicit conversion"
                )));
            }
            if let Operation::Composition(Composition::ComponentMap { matrix, .. }) =
                &body.operation
            {
                if matrix[0].len() != stream.components.len() {
                    return Err(invalid(format!(
                        "{child_path}: matrix columns must match source components"
                    )));
                }
            } else if stream.components != output.stream.components {
                return Err(invalid(format!(
                    "{child_path}: light components require an explicit component map"
                )));
            }
            if !is_place && stream.layout != output.stream.layout {
                return Err(invalid(format!(
                    "{child_path}: light layouts must match; use placement to remap lights"
                )));
            }
            sources.insert(source, (stream, port.extent(child, &child_path)?));
        }
        if let Operation::Composition(Composition::Place { placements }) = &body.operation {
            for placement in placements {
                if placement.lights.len() != sources[&placement.source].0.layout.lights.len() {
                    return Err(invalid(format!(
                        "{path}/{}: placement must name one output light per source light",
                        placement.source.part.as_str()
                    )));
                }
            }
        }
        let mut prepared_cues = Vec::new();
        let extent = if let Operation::Composition(Composition::Cues { cues, .. }) = &body.operation
        {
            for cue in cues {
                let start = logical_tick(cue.start, rate)?;
                let duration = logical_tick(cue.duration, rate)?;
                let (low, high) = sources[&cue.source].1;
                if low > 0 || high.is_some_and(|high| duration > high) {
                    return Err(invalid(format!(
                        "{path}/{}: cue duration exceeds its source extent",
                        cue.source.part.as_str()
                    )));
                }
                let end = start.checked_add(duration).ok_or(Error::ArithmeticRange)?;
                prepared_cues.push((cue, TickRange::new(start, end)?));
            }
            (0, prepared_cues.last().map(|(_, window)| window.end()))
        } else {
            (
                sources
                    .values()
                    .map(|(_, (start, _))| *start)
                    .max()
                    .unwrap_or(0),
                sources.values().filter_map(|(_, (_, end))| *end).min(),
            )
        };
        let parameters = parameters::animation_contracts(score, &children)?;
        Ok(Ports {
            outputs: BTreeMap::from([(
                &output.name,
                Output {
                    contract: PortContract {
                        stream: PortStream::Light(&output.stream),
                        rate,
                    },
                    evaluation: Evaluation::Leaf(extent),
                    events: None,
                },
            )]),
            parameters,
            timebases: std::slice::from_ref(score.timebase()),
            body: Body::Animation {
                score,
                children,
                cues: prepared_cues,
            },
            ..Ports::default()
        })
    }
}

pub(super) fn request(
    score: &AnimationScore,
    children: &BTreeMap<&Identifier, Ports<'_>>,
    cues: &[(&Cue, TickRange)],
    path: &str,
    window: TickRange,
    requests: &mut BTreeMap<(String, Identifier), TickRange>,
) -> Result<(), Error> {
    let mut request_source = |source: &OutputSelection, end| {
        let child_path = format!("{path}/{}", source.part.as_str());
        children[&source.part].request(
            &child_path,
            &source.output,
            TickRange::new(0, end)?,
            requests,
        )
    };
    if cues.is_empty() {
        for source in score.body().operation.sources() {
            request_source(source, window.end())?;
        }
    } else {
        for (cue, interval) in cues {
            let end = window.end().min(interval.end());
            if window.start().max(interval.start()) < end {
                request_source(&cue.source, end - interval.start())?;
            }
        }
    }
    Ok(())
}
