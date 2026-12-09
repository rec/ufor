//! Source-frame boundaries captured before an audio voice starts.

use super::controls::ControlDeclaration;
use super::playback::{Direction, LoopMode, Slice};
use crate::{control::Polarity, error::Error, identifier::Identifier, time::deserialize_frame};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Absolute half-open playback interval and optional held loop exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "SourceWindowDefinition")]
pub struct SourceWindow {
    pub start_frame: i64,
    pub end_frame: i64,
    /// Physical sample frame to hold after looping ends, within the authored slice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_frame: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceWindowDefinition {
    #[serde(deserialize_with = "deserialize_frame")]
    start_frame: i64,
    #[serde(deserialize_with = "deserialize_frame")]
    end_frame: i64,
    #[serde(default, deserialize_with = "crate::time::deserialize_optional_frame")]
    terminal_frame: Option<i64>,
}

impl TryFrom<SourceWindowDefinition> for SourceWindow {
    type Error = Error;

    fn try_from(value: SourceWindowDefinition) -> Result<Self, Error> {
        if value.start_frame >= value.end_frame {
            return Err(Error::Invalid(
                "Source window end must exceed its start".into(),
            ));
        }
        Ok(Self {
            start_frame: value.start_frame,
            end_frame: value.end_frame,
            terminal_frame: value.terminal_frame,
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceWindowControls {
    #[serde(default, deserialize_with = "deserialize_frame")]
    offset_frames: i64,
    #[serde(default)]
    offset_depths: BTreeMap<Identifier, i64>,
    #[serde(default)]
    end_depths: BTreeMap<Identifier, i64>,
    #[serde(default)]
    empty_policy: EmptyPolicy,
    #[serde(default)]
    loop_policy: LoopPolicy,
    #[serde(
        default,
        deserialize_with = "crate::quantity::deserialize_optional_seconds"
    )]
    loop_exit_release_time_constant_seconds: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum LoopPolicy {
    #[default]
    Unlooped,
    PreserveContinuous,
    CaptureContainingLoop,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EmptyPolicy {
    #[default]
    Reject,
    ChokeOnly,
}

#[derive(Debug)]
pub(super) struct PreparedSourceWindow {
    declaration: SourceWindowControls,
    slice: SourceWindow,
    direction: Direction,
}

impl SourceWindowControls {
    pub(super) fn preserves_playback_end(&self) -> bool {
        self.loop_policy == LoopPolicy::PreserveContinuous
            || self.loop_exit_release_time_constant_seconds.is_some()
    }

    pub(super) fn prepare(
        &self,
        slice: &Slice,
        direction: Direction,
        controls: &BTreeMap<Identifier, ControlDeclaration>,
    ) -> Result<Option<PreparedSourceWindow>, Error> {
        if self.offset_frames < 0 {
            return Err(Error::Invalid(
                "Source window offset must be nonnegative".into(),
            ));
        }
        for (name, depth) in self.offset_depths.iter().chain(&self.end_depths) {
            if !controls.contains_key(name) {
                return Err(Error::Invalid(format!(
                    "Unknown source window control: {}",
                    name.as_str()
                )));
            }
            if depth.unsigned_abs() > 1 << 53 {
                return Err(Error::Invalid(
                    "Source window depth exceeds 2^53 frames".into(),
                ));
            }
        }
        let preserve_end = self.loop_policy == LoopPolicy::PreserveContinuous;
        let hold_on_exit = self.loop_exit_release_time_constant_seconds.is_some();
        if let Some(time_constant) = self.loop_exit_release_time_constant_seconds {
            if !time_constant.is_finite() || time_constant <= 0.0 {
                return Err(Error::Invalid(
                    "Held loop exit requires a finite positive release time constant".into(),
                ));
            }
            if self.loop_policy != LoopPolicy::CaptureContainingLoop
                || slice.loop_settings().is_none_or(|loop_| {
                    loop_.mode() == LoopMode::ThroughRelease && loop_.repeat_count().is_none()
                })
            {
                return Err(Error::Invalid(
                    "A held loop exit requires a sustain or finite loop window".into(),
                ));
            }
        }
        if preserve_end {
            let capture_offset = self.offset_frames != 0 || !self.offset_depths.is_empty();
            if direction == Direction::Mirror
                || slice.loop_settings().is_none_or(|loop_| {
                    loop_.direction() != direction
                        || loop_.mode() != LoopMode::ThroughRelease
                        || loop_.repeat_count().is_some()
                })
                || (!capture_offset && self.end_depths.is_empty())
                || self.empty_policy != EmptyPolicy::Reject
            {
                return Err(Error::Invalid(
                    "Continuous source windows require bounds and \
                    an indefinite directional loop matching playback through release"
                        .into(),
                ));
            }
            if !capture_offset {
                return Ok(None);
            }
        }
        if self.loop_policy == LoopPolicy::Unlooped
            && (direction == Direction::Mirror || slice.loop_settings().is_some())
        {
            return Err(Error::Invalid(
                "Source window controls require directional unlooped playback \
                when capturing an onset interval"
                    .into(),
            ));
        }
        let latest_start = i128::from(self.offset_frames)
            + self
                .offset_depths
                .values()
                .map(|d| i128::from((*d).max(0)))
                .sum::<i128>();
        let earliest_end = i128::from(slice.end_frame() - slice.start_frame())
            + self
                .end_depths
                .values()
                .map(|d| i128::from((*d).min(0)))
                .sum::<i128>();
        if self.loop_policy != LoopPolicy::Unlooped {
            let loop_ = slice
                .loop_settings()
                .filter(|loop_| direction != Direction::Mirror && loop_.direction() == direction)
                .ok_or_else(|| {
                    Error::Invalid(
                        "Captured loop windows require a directional loop matching playback".into(),
                    )
                })?;
            if self.empty_policy != EmptyPolicy::Reject {
                return Err(Error::Invalid(
                    "Captured loop windows require the reject empty policy".into(),
                ));
            }
            let (loop_start, loop_end) = if direction == Direction::Backward {
                (
                    slice.end_frame() - loop_.end_frame(),
                    slice.end_frame() - loop_.start_frame(),
                )
            } else {
                (
                    loop_.start_frame() - slice.start_frame(),
                    loop_.end_frame() - slice.start_frame(),
                )
            };
            if hold_on_exit && earliest_end < 1 {
                return Err(Error::Invalid(
                    "A held loop exit requires a terminal frame in the slice".into(),
                ));
            }
            if latest_start > i128::from(loop_start)
                || (!(preserve_end || hold_on_exit) && earliest_end < i128::from(loop_end))
            {
                return Err(Error::Invalid(
                    "Source window controls can exclude part of the loop".into(),
                ));
            }
        } else if self.empty_policy == EmptyPolicy::Reject && latest_start >= earliest_end {
            return Err(Error::Invalid(
                "Source window controls can produce an empty interval".into(),
            ));
        }
        Ok(Some(PreparedSourceWindow {
            declaration: self.clone(),
            slice: SourceWindow {
                start_frame: slice.start_frame(),
                end_frame: slice.end_frame(),
                terminal_frame: None,
            },
            direction,
        }))
    }
}

impl PreparedSourceWindow {
    pub(super) fn capture(
        &self,
        declarations: &BTreeMap<Identifier, ControlDeclaration>,
        values: &BTreeMap<Identifier, f64>,
    ) -> Option<SourceWindow> {
        let contribution = |depths: &BTreeMap<Identifier, i64>| -> i128 {
            depths
                .iter()
                .map(|(name, depth)| {
                    let value = values[name];
                    let normalized = if declarations[name].polarity() == Polarity::Bipolar {
                        (value + 1.0) / 2.0
                    } else {
                        value
                    };
                    i128::from((*depth as f64 * normalized) as i64)
                })
                .sum()
        };
        let extent = i128::from(self.slice.end_frame - self.slice.start_frame);
        let start = (i128::from(self.declaration.offset_frames)
            + contribution(&self.declaration.offset_depths))
        .max(0);
        let end = if self.declaration.loop_policy == LoopPolicy::PreserveContinuous {
            extent
        } else {
            (extent + contribution(&self.declaration.end_depths)).min(extent)
        };
        let terminal_frame = self
            .declaration
            .loop_exit_release_time_constant_seconds
            .map(|_| {
                if self.direction == Direction::Backward {
                    self.slice.end_frame - end as i64
                } else {
                    self.slice.start_frame + end as i64 - 1
                }
            });
        let end = if terminal_frame.is_some() {
            extent
        } else {
            end
        };
        if start >= end {
            return None;
        }
        let (start, end) = (start as i64, end as i64);
        if self.direction == Direction::Backward {
            Some(SourceWindow {
                start_frame: self.slice.end_frame - end,
                end_frame: self.slice.end_frame - start,
                terminal_frame,
            })
        } else {
            Some(SourceWindow {
                start_frame: self.slice.start_frame + start,
                end_frame: self.slice.start_frame + end,
                terminal_frame,
            })
        }
    }
}
