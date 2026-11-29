use super::invalid;
use crate::{
    error::Error,
    identifier::Identifier,
    interface::OutputSelection,
    light_effects::Effect,
    lights::{Interpretation, LightStream},
    number::Rational,
    quantity,
    time::Rate,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Number, Value};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Operation {
    Composition(Composition),
    Rgb(Effect),
}

impl<'de> Deserialize<'de> for Operation {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let document = Value::deserialize(decoder)?;
        let value = match document.get("effect").and_then(Value::as_str) {
            Some(
                "fill" | "mix" | "place" | "reverse" | "crossfade" | "gain" | "cues"
                | "component_map",
            ) => Self::Composition(
                Composition::deserialize(document).map_err(serde::de::Error::custom)?,
            ),
            _ => Self::Rgb(Effect::deserialize(document).map_err(serde::de::Error::custom)?),
        };
        value.validate().map_err(serde::de::Error::custom)?;
        Ok(value)
    }
}

impl Operation {
    pub fn sources(&self) -> Vec<&OutputSelection> {
        match self {
            Self::Composition(Composition::Mix { sources }) => {
                sources.iter().map(|entry| &entry.source).collect()
            }
            Self::Composition(Composition::Place { placements }) => {
                placements.iter().map(|entry| &entry.source).collect()
            }
            Self::Composition(Composition::Crossfade {
                outgoing, incoming, ..
            }) => vec![outgoing, incoming],
            Self::Composition(Composition::Cues { cues, .. }) => {
                cues.iter().map(|cue| &cue.source).collect()
            }
            Self::Composition(
                Composition::Reverse { source }
                | Composition::Gain { source, .. }
                | Composition::ComponentMap { source, .. },
            ) => vec![source],
            Self::Composition(Composition::Fill { .. }) | Self::Rgb(_) => Vec::new(),
        }
    }

    /// Apply numeric operation fields and revalidate the resulting declaration.
    pub fn configured<'a>(
        &self,
        values: impl IntoIterator<Item = (&'a str, f64)>,
    ) -> Result<Self, Error> {
        let invalid_serde = |error: serde_json::Error| invalid(error.to_string());
        let mut document = serde_json::to_value(self).map_err(invalid_serde)?;
        for (name, value) in values {
            let original = document
                .get_mut(name)
                .filter(|field| field.is_number())
                .ok_or_else(|| invalid("parameter must select a numeric operation field"))?;
            let value = quantity::finite(value)?;
            let number = if original.is_i64() || original.is_u64() {
                if value.fract() != 0.0 || !(i64::MIN as f64..-(i64::MIN as f64)).contains(&value) {
                    return Err(invalid(
                        "integer operation fields require exact integer values",
                    ));
                }
                Number::from(value as i64)
            } else {
                Number::from_f64(value).expect("value is finite")
            };
            *original = Value::Number(number);
        }
        Self::deserialize(document).map_err(invalid_serde)
    }

    pub(super) fn record_count(&self) -> usize {
        match self {
            Self::Composition(Composition::Fill { values }) => values.len(),
            Self::Composition(Composition::Mix { sources }) => sources.len(),
            Self::Composition(Composition::Place { placements }) => placements
                .iter()
                .map(|placement| 1 + placement.lights.len())
                .sum(),
            Self::Composition(Composition::Cues { cues, .. }) => cues.len(),
            Self::Composition(Composition::ComponentMap { matrix, .. }) => {
                matrix.iter().map(Vec::len).sum()
            }
            _ => 0,
        }
    }

    pub(super) fn check_output(&self, stream: &LightStream, rate: Rate) -> Result<(), Error> {
        match self {
            Self::Rgb(_)
                if stream.interpretation != Interpretation::Drive
                    || !stream
                        .components
                        .iter()
                        .map(Identifier::as_str)
                        .eq(["red", "green", "blue"]) =>
            {
                Err(invalid("RGB effects require red, green, blue drive values"))
            }
            Self::Composition(Composition::Fill { values })
                if values.len() != stream.components.len() =>
            {
                Err(invalid("fill values must match output components"))
            }
            Self::Composition(Composition::Place { placements }) => {
                let lights: BTreeSet<_> = stream
                    .layout
                    .lights
                    .iter()
                    .map(|light| &light.name)
                    .collect();
                if placements
                    .iter()
                    .flat_map(|entry| &entry.lights)
                    .any(|name| !lights.contains(name))
                {
                    return Err(invalid("placement names an unknown output light"));
                }
                Ok(())
            }
            Self::Composition(Composition::ComponentMap { matrix, .. })
                if matrix.len() != stream.components.len() =>
            {
                Err(invalid("matrix rows must match output components"))
            }
            Self::Composition(Composition::Crossfade { fade, .. }) => {
                logical_tick(fade.duration, rate)?;
                Ok(())
            }
            Self::Composition(Composition::Cues { cues, .. }) => {
                for cue in cues {
                    logical_tick(cue.start, rate)?
                        .checked_add(logical_tick(cue.duration, rate)?)
                        .ok_or(Error::ArithmeticRange)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Composition(Composition::Fill { values }) => {
                if values.is_empty() {
                    return Err(invalid("fill needs component values"));
                }
                for &value in values {
                    quantity::finite(value)?;
                }
            }
            Self::Composition(Composition::Mix { sources }) => {
                if sources.is_empty()
                    || sources
                        .iter()
                        .any(|source| !source.weight.is_finite() || source.weight < 0.0)
                {
                    return Err(invalid("mix needs sources with finite nonnegative weights"));
                }
            }
            Self::Composition(Composition::Place { placements }) => {
                let mut seen = BTreeSet::new();
                if placements.is_empty()
                    || placements.iter().any(|entry| {
                        entry.lights.is_empty()
                            || entry.lights.iter().any(|name| !seen.insert(name))
                    })
                {
                    return Err(invalid("placements require distinct output lights"));
                }
            }
            Self::Composition(Composition::Crossfade { fade, .. })
                if fade.duration.0 <= 0.into() =>
            {
                return Err(invalid("fade duration must be positive"));
            }
            Self::Composition(Composition::Gain { amount, .. }) => {
                quantity::finite(*amount)?;
            }
            Self::Composition(Composition::Cues { cues, .. }) => validate_cues(cues)?,
            Self::Composition(Composition::ComponentMap { matrix, .. }) => {
                let Some(width) = matrix.first().map(Vec::len).filter(|&width| width > 0) else {
                    return Err(invalid("component matrix must be nonempty and rectangular"));
                };
                if matrix
                    .iter()
                    .any(|row| row.len() != width || row.iter().any(|value| !value.is_finite()))
                {
                    return Err(invalid("component matrix must be finite and rectangular"));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum Composition {
    Fill {
        values: Vec<f64>,
    },
    Mix {
        sources: Vec<WeightedSource>,
    },
    Place {
        placements: Vec<Placement>,
    },
    Reverse {
        source: OutputSelection,
    },
    Crossfade {
        outgoing: OutputSelection,
        incoming: OutputSelection,
        fade: Fade,
    },
    Gain {
        source: OutputSelection,
        #[serde(default = "one")]
        amount: f64,
    },
    Cues {
        cues: Vec<Cue>,
        #[serde(default)]
        easing: Easing,
    },
    ComponentMap {
        source: OutputSelection,
        matrix: Vec<Vec<f64>>,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WeightedSource {
    pub source: OutputSelection,
    #[serde(default = "one")]
    pub weight: f64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub source: OutputSelection,
    pub lights: Vec<Identifier>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fade {
    pub duration: Seconds,
    #[serde(default)]
    pub easing: Easing,
}

impl Fade {
    pub fn progress(&self, at: Rational) -> Result<f64, Error> {
        if self.duration.0 <= 0.into() {
            return Err(invalid("fade duration must be positive"));
        }
        let fraction = at
            .clamp(0.into(), self.duration.0)
            .checked_div(self.duration.0)?;
        let progress = fraction.to_f64();
        Ok(match self.easing {
            Easing::Linear => progress,
            Easing::Smooth => progress * progress * (3.0 - 2.0 * progress),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub source: OutputSelection,
    pub start: Seconds,
    pub duration: Seconds,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    #[default]
    Linear,
    Smooth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Seconds(pub Rational);

impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Number {
            Integer(i64),
            Text(String),
        }
        match Number::deserialize(decoder)? {
            Number::Integer(value) => Ok(Self(value.into())),
            Number::Text(text) => quantity::exact(&text, "seconds")
                .map(Self)
                .map_err(serde::de::Error::custom),
        }
    }
}

impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.collect_str(&self.0)
    }
}

/// Return the active outputs, their cue-local seconds, and their blend weights.
pub fn cue_weights(
    cues: &[Cue],
    easing: Easing,
    at: Rational,
) -> Result<Vec<(&OutputSelection, Rational, f64)>, Error> {
    validate_cues(cues)?;
    let mut active = Vec::new();
    let mut first_end = Rational::from(0);
    for cue in cues.iter().take_while(|cue| cue.start.0 <= at) {
        let end = cue.start.0.checked_add(cue.duration.0)?;
        if at >= end {
            continue;
        }
        let local = at.checked_sub(cue.start.0)?;
        if let Some((_, _, first_weight)) = active.first_mut() {
            let fade = Fade {
                duration: Seconds(first_end.checked_sub(cue.start.0)?),
                easing,
            };
            let progress = fade.progress(local)?;
            *first_weight = 1.0 - progress;
            active.push((&cue.source, local, progress));
        } else {
            first_end = end;
            active.push((&cue.source, local, 1.0));
        }
    }
    Ok(active)
}

fn validate_cues(cues: &[Cue]) -> Result<(), Error> {
    if cues.is_empty() {
        return Err(invalid("cue operation needs a cue"));
    }
    let mut names = BTreeSet::new();
    let mut previous = None;
    let mut prior_end = None;
    for cue in cues {
        if cue.start.0 < 0.into() || cue.duration.0 <= 0.into() {
            return Err(invalid(
                "cue starts must be nonnegative and durations positive",
            ));
        }
        if !names.insert(&cue.source.part) {
            return Err(invalid("cue parts must be distinct"));
        }
        let end = cue.start.0.checked_add(cue.duration.0)?;
        if let Some((start, previous_end)) = previous {
            if start >= cue.start.0 || previous_end >= end {
                return Err(invalid("cues require increasing starts and ends"));
            }
            if prior_end.is_some_and(|end| end > cue.start.0) {
                return Err(invalid("at most two cues may overlap"));
            }
            prior_end = Some(previous_end);
        }
        previous = Some((cue.start.0, end));
    }
    Ok(())
}

pub(super) fn logical_tick(seconds: Seconds, rate: Rate) -> Result<i64, Error> {
    let ticks = seconds
        .0
        .checked_mul(Rational::new(rate.numerator(), rate.denominator())?)?;
    if ticks.denominator() != 1 {
        return Err(invalid(
            "cue and fade boundaries must be exact logical ticks",
        ));
    }
    Ok(ticks.numerator())
}

fn one() -> f64 {
    1.0
}
