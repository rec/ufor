//! Exact beat durations and authored arpeggiator rhythm choices.

use super::{Ratio, invalid, positive_one};
use crate::{error::Error, number::Rational, quantity};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::BTreeSet, num::NonZeroU64};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BeatDuration(Rational);

impl BeatDuration {
    pub fn beats(self) -> Rational {
        self.0
    }
}

impl<'de> Deserialize<'de> for BeatDuration {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let text = String::deserialize(decoder)?;
        match quantity::duration(&text) {
            Ok((duration, "beats")) if duration > 0.into() => Ok(Self(duration)),
            _ => Err(serde::de::Error::custom(
                "step must be a positive rational beat duration",
            )),
        }
    }
}

impl Serialize for BeatDuration {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.collect_str(&format_args!("{} beat", self.0))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rhythm {
    Grid {
        step: BeatDuration,
        #[serde(default = "straight_swing")]
        swing: Ratio,
        #[serde(skip_serializing_if = "Option::is_none")]
        groove: Option<Vec<Ratio>>,
    },
    Euclidean {
        #[serde(skip_serializing_if = "Option::is_none")]
        cycles: Option<NonZeroU64>,
        #[serde(default = "straight_swing")]
        swing: Ratio,
        #[serde(skip_serializing_if = "Option::is_none")]
        groove: Option<Vec<Ratio>>,
        steps: NonZeroU64,
        pulses: u64,
        #[serde(default)]
        rotation: i64,
        step: BeatDuration,
    },
    Source,
    Pattern {
        #[serde(skip_serializing_if = "Option::is_none")]
        cycles: Option<NonZeroU64>,
        steps: Vec<RhythmStep>,
    },
}

impl Rhythm {
    pub(super) fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Grid { swing, groove, .. } => check_timing(*swing, groove.as_deref()),
            Self::Euclidean {
                swing,
                groove,
                steps,
                pulses,
                ..
            } => {
                if *pulses > steps.get() {
                    return Err(invalid("pulses must not exceed steps"));
                }
                check_timing(*swing, groove.as_deref())
            }
            Self::Pattern { steps, .. } => {
                if steps.is_empty() {
                    return Err(invalid("rhythm pattern requires at least one step"));
                }
                for step in steps {
                    if let RhythmStep::Hit {
                        condition: Some(condition),
                        ..
                    } = step
                    {
                        if condition.passes.is_empty()
                            || condition.passes.iter().any(|pass| *pass > condition.out_of)
                            || condition.passes.iter().collect::<BTreeSet<_>>().len()
                                != condition.passes.len()
                        {
                            return Err(invalid("passes must be distinct and not exceed out_of"));
                        }
                    }
                }
                Ok(())
            }
            Self::Source => Ok(()),
        }
    }

    pub(super) fn records(&self) -> usize {
        match self {
            Self::Grid { groove, .. } | Self::Euclidean { groove, .. } => {
                groove.as_ref().map_or(0, Vec::len)
            }
            Self::Pattern { steps, .. } => steps
                .iter()
                .map(|step| match step {
                    RhythmStep::Hit {
                        condition: Some(condition),
                        ..
                    } => 2 + condition.passes.len(),
                    _ => 1,
                })
                .sum(),
            Self::Source => 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RhythmStep {
    Hit {
        duration: BeatDuration,
        #[serde(default = "positive_one")]
        repeats: NonZeroU64,
        #[serde(skip_serializing_if = "Option::is_none")]
        condition: Option<PassCondition>,
    },
    Rest {
        duration: BeatDuration,
    },
    Tie {
        duration: BeatDuration,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PassCondition {
    pub passes: Vec<NonZeroU64>,
    pub out_of: NonZeroU64,
}

fn check_timing(swing: Ratio, groove: Option<&[Ratio]>) -> Result<(), Error> {
    let straight = straight_swing();
    if swing.0 < straight.0 || swing.0 >= 1.into() {
        return Err(invalid("swing must be at least one half and less than one"));
    }
    if let Some(groove) = groove {
        if swing != straight {
            return Err(invalid("groove cannot be combined with non-straight swing"));
        }
        if groove.is_empty() || groove.iter().any(|value| value.0 <= 0.into()) {
            return Err(invalid("groove requires positive weights"));
        }
    }
    Ok(())
}

fn straight_swing() -> Ratio {
    Ratio(Rational::new(1, 2).expect("valid default swing"))
}
