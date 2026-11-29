//! Arpeggiator note banks, rank selection, and bounded grammar expansion.

use super::{invalid, positive_one};
use crate::{error::Error, selector::ScoreSelector};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::BTreeMap,
    num::{NonZeroU32, NonZeroU64},
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Bank {
    #[default]
    Held,
    Latched {
        #[serde(default)]
        update: LatchUpdate,
    },
    History {
        #[serde(default = "history_length")]
        notes: NonZeroU64,
        #[serde(default)]
        publish: Publish,
    },
    Phrase {
        #[serde(default)]
        publish: Publish,
    },
    Regions {
        #[serde(deserialize_with = "reference")]
        reference: String,
    },
}

impl Bank {
    pub(super) fn is_held_or_latched(&self) -> bool {
        matches!(self, Self::Held | Self::Latched { .. })
    }
}

options!(LatchUpdate: Replace, Add, Toggle);
options!(Publish: Step);
options!(SelectionKey: Pitch, SelectionKey);
options!(Direction: Forward, Reverse);
options!(RankBoundary: Wrap, Rest);
options!(ShuffleMode: Cycle, Once);
options!(ShuffleEdit: Restart, Preserve);
options!(WeightExtension: Ones, Repeat);
options!(TransitionStart: Lowest, Random);
options!(TransitionBlocked: Rest, Uniform);
options!(WalkBoundary: Wrap);
options!(WalkStart: Lowest, Move);
options!(WalkRemoval: Lowest, Rank);

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Selection {
    Ascending {
        #[serde(default)]
        key: SelectionKey,
        #[serde(default = "positive_one")]
        repeats: NonZeroU64,
    },
    Descending {
        #[serde(default)]
        key: SelectionKey,
    },
    Played {
        #[serde(default)]
        direction: Direction,
    },
    Alternating {
        #[serde(default)]
        repeat_endpoints: bool,
    },
    InsideOut,
    OutsideIn,
    IndexPattern(IndexPattern),
    Grammar(Grammar),
    Shuffle {
        #[serde(default)]
        mode: ShuffleMode,
        #[serde(default)]
        no_repeat: bool,
        #[serde(default)]
        on_edit: ShuffleEdit,
    },
    Choice {
        #[serde(default = "default_weights")]
        weights: Vec<NonZeroU32>,
        #[serde(default)]
        extend: WeightExtension,
        #[serde(default)]
        no_repeat: bool,
    },
    Transition {
        weights: Vec<Vec<u32>>,
        #[serde(default = "default_missing_weight")]
        missing_weight: u32,
        #[serde(default)]
        start: TransitionStart,
        #[serde(default)]
        blocked: TransitionBlocked,
    },
    IntervalEnvelope {
        ranges: Vec<RankRange>,
        #[serde(default)]
        boundary: RankBoundary,
    },
    Walk {
        moves: Vec<i64>,
        weights: Vec<NonZeroU64>,
        #[serde(default)]
        boundary: WalkBoundary,
        #[serde(default)]
        start: WalkStart,
        #[serde(default)]
        on_remove: WalkRemoval,
    },
}

impl Default for Selection {
    fn default() -> Self {
        Self::Ascending {
            key: SelectionKey::default(),
            repeats: positive_one(),
        }
    }
}

impl Selection {
    pub(super) fn is_classic(&self) -> bool {
        matches!(
            self,
            Self::Ascending { .. } | Self::Descending { .. } | Self::Played { .. }
        )
    }

    pub(super) fn needs_seed(&self) -> bool {
        matches!(
            self,
            Self::Shuffle { .. }
                | Self::Choice { .. }
                | Self::Transition { .. }
                | Self::IntervalEnvelope { .. }
        ) || matches!(self, Self::Walk { moves, .. } if moves.len() > 1)
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        match self {
            Self::IndexPattern(pattern) => {
                if pattern.indices.is_empty() {
                    return Err(invalid("index pattern requires at least one rank"));
                }
                if pattern
                    .intervals
                    .as_ref()
                    .is_some_and(|intervals| intervals.len() != pattern.indices.len())
                {
                    return Err(invalid("intervals must have one value per index"));
                }
            }
            Self::Grammar(grammar) => {
                grammar.expand()?;
            }
            Self::Choice { weights, .. } if weights.is_empty() => {
                return Err(invalid("choice weights must be nonempty"));
            }
            Self::Transition { weights, .. } if weights.is_empty() => {
                return Err(invalid("transition weights must have at least one row"));
            }
            Self::IntervalEnvelope { ranges, .. } => {
                if ranges.is_empty()
                    || ranges.iter().any(|range| {
                        range.min > range.max || range.min.abs_diff(range.max) == u64::MAX
                    })
                {
                    return Err(invalid(
                        "interval envelope requires ordered ranges of representable size",
                    ));
                }
            }
            Self::Walk { moves, weights, .. }
                if moves.is_empty() || weights.len() != moves.len() =>
            {
                return Err(invalid("walk weights must be positive and match moves"));
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn records(&self) -> usize {
        match self {
            Self::IndexPattern(pattern) => {
                pattern.indices.len() + pattern.intervals.as_ref().map_or(0, Vec::len)
            }
            Self::Grammar(grammar) => {
                grammar.axiom.len()
                    + grammar.terminals.len()
                    + grammar
                        .rules
                        .values()
                        .map(|rule| 1 + rule.len())
                        .sum::<usize>()
            }
            Self::Choice { weights, .. } => weights.len(),
            Self::Transition { weights, .. } => weights.iter().map(|row| 1 + row.len()).sum(),
            Self::IntervalEnvelope { ranges, .. } => ranges.len(),
            Self::Walk { moves, weights, .. } => moves.len() + weights.len(),
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndexPattern {
    pub indices: Vec<u64>,
    #[serde(default)]
    pub boundary: RankBoundary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intervals: Option<Vec<i64>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RankRange {
    pub min: i64,
    pub max: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Grammar {
    pub axiom: Vec<String>,
    #[serde(default)]
    pub rules: BTreeMap<String, Vec<String>>,
    pub terminals: BTreeMap<String, i64>,
    #[serde(default)]
    pub rounds: u8,
    #[serde(default)]
    pub boundary: RankBoundary,
}

impl Grammar {
    /// Apply all replacements simultaneously, then translate final symbols to ranks.
    pub fn expand(&self) -> Result<IndexPattern, Error> {
        if self.rounds > 32 || !(1..=4096).contains(&self.axiom.len()) {
            return Err(invalid(
                "grammar requires an axiom of 1 to 4096 symbols and at most 32 rounds",
            ));
        }
        if self.axiom.iter().any(String::is_empty)
            || self
                .rules
                .iter()
                .any(|(name, symbols)| name.is_empty() || symbols.iter().any(String::is_empty))
            || self
                .terminals
                .iter()
                .any(|(name, rank)| name.is_empty() || *rank < 0)
        {
            return Err(invalid(
                "grammar symbols must be nonempty and terminal ranks nonnegative",
            ));
        }
        let mut symbols: Vec<&str> = self.axiom.iter().map(String::as_str).collect();
        for _ in 0..self.rounds {
            let mut expanded = Vec::new();
            for symbol in symbols {
                let len = self.rules.get(symbol).map_or(1, Vec::len);
                if len > 4096 - expanded.len() {
                    return Err(Error::Limit("grammar expansion symbols (4096)"));
                }
                if let Some(rule) = self.rules.get(symbol) {
                    expanded.extend(rule.iter().map(String::as_str));
                } else {
                    expanded.push(symbol);
                }
            }
            symbols = expanded;
        }
        if symbols.is_empty() {
            return Err(invalid("grammar expansion must not be empty"));
        }
        let indices = symbols
            .into_iter()
            .map(|symbol| {
                self.terminals
                    .get(symbol)
                    .map(|rank| *rank as u64)
                    .ok_or_else(|| invalid("every final grammar symbol requires a terminal rank"))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(IndexPattern {
            indices,
            boundary: self.boundary,
            intervals: None,
        })
    }
}

fn reference<'de, D: Deserializer<'de>>(decoder: D) -> Result<String, D::Error> {
    String::deserialize(decoder)?
        .parse::<ScoreSelector>()
        .map(|selector| selector.to_string())
        .map_err(serde::de::Error::custom)
}

fn history_length() -> NonZeroU64 {
    NonZeroU64::new(8).expect("valid default history length")
}
fn default_weights() -> Vec<NonZeroU32> {
    vec![NonZeroU32::MIN]
}
fn default_missing_weight() -> u32 {
    1
}
