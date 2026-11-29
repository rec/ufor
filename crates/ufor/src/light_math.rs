//! Stateless composition of logical light frames supplied by the host.

use crate::{
    error::Error,
    interface::OutputSelection,
    light_animation::operation::{Composition, Operation, cue_weights},
    lights::{Layout, LightStream, Wiring},
    number::Rational,
};
use std::collections::BTreeMap;

pub fn validate_frame(frame: &[Vec<f64>], count: usize, components: usize) -> Result<(), Error> {
    if count == 0 || components == 0 {
        return Err(invalid("light and component counts must be positive"));
    }
    if frame.len() != count || frame.iter().any(|row| row.len() != components) {
        return Err(invalid("frame shape must match light and component counts"));
    }
    if frame.iter().flatten().any(|value| !value.is_finite()) {
        return Err(invalid("light values must be finite"));
    }
    Ok(())
}

/// Copy a logical frame into physical output order.
pub fn wire_frame(
    frame: &[Vec<f64>],
    layout: &Layout,
    wiring: &Wiring,
) -> Result<Vec<Vec<f64>>, Error> {
    validate_frame(
        frame,
        layout.lights.len(),
        frame.first().map_or(0, Vec::len),
    )?;
    Ok(wiring
        .indexes(layout)?
        .into_iter()
        .map(|index| frame[index].clone())
        .collect())
}

/// Clamp drive values to the unit interval and quantize to bytes, with ties to even.
pub fn byte_frame(frame: &[Vec<f64>]) -> Result<Vec<Vec<u8>>, Error> {
    validate_frame(frame, frame.len(), frame.first().map_or(0, Vec::len))?;
    Ok(frame
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| (value.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8)
                .collect()
        })
        .collect())
}

/// Combine already evaluated children in logical order at the given local time.
pub fn compose_frame(
    operation: &Operation,
    output: &LightStream,
    frames: &BTreeMap<OutputSelection, Vec<Vec<f64>>>,
    at: Rational,
) -> Result<Vec<Vec<f64>>, Error> {
    if at < 0.into() {
        return Err(invalid("light time must not be negative"));
    }
    let Operation::Composition(composition) = operation else {
        return Err(invalid("effect generation requires a host implementation"));
    };
    let count = output.layout.lights.len();
    let components = output.components.len();
    let frame = |source, count, components| {
        let values = frames
            .get(source)
            .ok_or_else(|| invalid("missing selected light frame"))?;
        validate_frame(values, count, components)?;
        Ok::<_, Error>(values)
    };
    if !matches!(composition, Composition::Cues { .. }) {
        operation.validate()?;
    }
    let result = match composition {
        Composition::Fill { values } => vec![values.clone(); count],
        Composition::Reverse { source } => frame(source, count, components)?
            .iter()
            .rev()
            .cloned()
            .collect(),
        Composition::Gain { source, amount } => frame(source, count, components)?
            .iter()
            .map(|row| row.iter().map(|value| value * amount).collect())
            .collect(),
        Composition::ComponentMap { source, matrix } => frame(source, count, matrix[0].len())?
            .iter()
            .map(|row| {
                matrix
                    .iter()
                    .map(|weights| {
                        sum(row
                            .iter()
                            .zip(weights)
                            .map(|(value, weight)| value * weight))
                    })
                    .collect()
            })
            .collect(),
        Composition::Place { placements } => {
            let indexes: BTreeMap<_, _> = output
                .layout
                .lights
                .iter()
                .enumerate()
                .map(|(index, light)| (&light.name, index))
                .collect();
            let mut result = vec![vec![0.0; components]; count];
            for placement in placements {
                let values = frame(&placement.source, placement.lights.len(), components)?;
                for (name, row) in placement.lights.iter().zip(values) {
                    let index = indexes
                        .get(name)
                        .ok_or_else(|| invalid("placement names an unknown output light"))?;
                    result[*index].clone_from(row);
                }
            }
            result
        }
        Composition::Mix { .. } | Composition::Crossfade { .. } | Composition::Cues { .. } => {
            let (weights, clip): (Vec<_>, _) = match composition {
                Composition::Mix { sources } => (
                    sources
                        .iter()
                        .map(|entry| (&entry.source, entry.weight))
                        .collect(),
                    true,
                ),
                Composition::Crossfade {
                    outgoing,
                    incoming,
                    fade,
                } => {
                    let progress = fade.progress(at)?;
                    (
                        vec![(outgoing, 1.0 - progress), (incoming, progress)],
                        false,
                    )
                }
                Composition::Cues { cues, easing } => (
                    cue_weights(cues, *easing, at)?
                        .into_iter()
                        .map(|(source, _, weight)| (source, weight))
                        .collect(),
                    false,
                ),
                _ => unreachable!(),
            };
            let weighted = weights
                .into_iter()
                .map(|(source, weight)| Ok((frame(source, count, components)?, weight)))
                .collect::<Result<Vec<_>, Error>>()?;
            (0..count)
                .map(|light| {
                    (0..components)
                        .map(|component| {
                            let value = sum(weighted
                                .iter()
                                .map(|(values, weight)| values[light][component] * weight));
                            if clip {
                                value.max(0.0).clamp(0.0, 1.0)
                            } else {
                                value
                            }
                        })
                        .collect()
                })
                .collect()
        }
    };
    validate_frame(&result, count, components)?;
    Ok(result)
}

fn sum(values: impl Iterator<Item = f64>) -> f64 {
    // Python's float sum uses Neumaier compensation and keeps a nonfinite running sum.
    let mut sum: f64 = 0.0;
    let mut correction = 0.0;
    for value in values {
        let next = sum + value;
        correction += if sum.abs() >= value.abs() {
            (sum - next) + value
        } else {
            (value - next) + sum
        };
        sum = next;
    }
    if correction != 0.0 && correction.is_finite() {
        sum + correction
    } else {
        sum
    }
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
