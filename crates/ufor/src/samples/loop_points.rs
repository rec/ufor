//! Resolve directional file loop points from a render callback's controls.

use super::controls::ControlDeclaration;
use super::playback::{Direction, Loop, LoopCrossfadeMode, Slice};
use crate::{control::Polarity, error::Error, identifier::Identifier, time::deserialize_frame};
use serde::Deserialize;
use std::collections::BTreeMap;

/// A physical half-open loop and pre-entry fade for one callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedLoopPoints {
    pub start_frame: i64,
    pub end_frame: i64,
    pub pre_entry_fade_frames: i64,
}

/// Scale loop points by the final values retained in a render callback.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackLoopControls {
    #[serde(default)]
    start_depths: BTreeMap<Identifier, i64>,
    #[serde(default)]
    end_depths: BTreeMap<Identifier, i64>,
    #[serde(default, deserialize_with = "deserialize_frame")]
    pre_entry_fade_frames: i64,
}

impl CallbackLoopControls {
    pub(super) fn validate_slice(
        &self,
        source: &Slice,
        direction: Direction,
        declarations: &BTreeMap<Identifier, ControlDeclaration>,
    ) -> Result<(), Error> {
        directional_loop(source, direction)?;
        if self.start_depths.is_empty() && self.end_depths.is_empty() {
            return Err(Error::Invalid(
                "Callback loop points require at least one control".into(),
            ));
        }
        for (name, depth) in self.start_depths.iter().chain(&self.end_depths) {
            if declarations
                .get(name)
                .is_none_or(|d| d.polarity() != Polarity::Unipolar)
            {
                return Err(Error::Invalid(format!(
                    "Callback loop points require a declared unipolar control: {}",
                    name.as_str()
                )));
            }
            if depth.unsigned_abs() > 1 << 53 {
                return Err(Error::Invalid(
                    "Loop point depth exceeds 2^53 frames".into(),
                ));
            }
        }
        Ok(())
    }

    /// Resolve bounds without changing the voice's position.
    ///
    /// The caller supplies the final normalized control values of this callback.
    /// Resolving a prepared configuration with valid controls does not allocate.
    pub fn resolve(
        &self,
        source: &Slice,
        direction: Direction,
        asset_frames: i64,
        mut lookup: impl FnMut(&Identifier) -> Option<f64>,
    ) -> Result<ResolvedLoopPoints, Error> {
        let loop_ = directional_loop(source, direction)?;
        if asset_frames < source.end_frame() {
            return Err(Error::Invalid("Loop source exceeds decoded audio".into()));
        }
        let mut contribution = |depths: &BTreeMap<Identifier, i64>| {
            depths.iter().try_fold(0i128, |total, (name, depth)| {
                let value = lookup(name)
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(|| {
                        Error::Invalid(format!(
                            "Missing or out-of-range loop point control: {}",
                            name.as_str()
                        ))
                    })?;
                Ok::<_, Error>(total + (*depth as f32 * value as f32) as i128)
            })
        };
        let backward = direction == Direction::Backward;
        let (start, last, cap) = if backward {
            (
                asset_frames - loop_.end_frame(),
                asset_frames - loop_.start_frame() - 1,
                asset_frames - source.start_frame() - 1,
            )
        } else {
            (
                loop_.start_frame(),
                loop_.end_frame() - 1,
                source.end_frame() - 1,
            )
        };
        let start = (i128::from(start) + contribution(&self.start_depths)?)
            .clamp(0, i128::from(cap)) as i64;
        let last = (i128::from(last) + contribution(&self.end_depths)?)
            .clamp(i128::from(start), i128::from(cap)) as i64;
        let (start_frame, end_frame) = if backward {
            (asset_frames - last - 1, asset_frames - start)
        } else {
            (start, last + 1)
        };
        Ok(ResolvedLoopPoints {
            start_frame,
            end_frame,
            pre_entry_fade_frames: self.pre_entry_fade_frames.min(start),
        })
    }
}

fn directional_loop(source: &Slice, direction: Direction) -> Result<&Loop, Error> {
    source
        .loop_settings()
        .filter(|loop_| {
            direction != Direction::Mirror
                && loop_.direction() == direction
                && (loop_.crossfade_frames() == 0
                    || loop_.crossfade_mode() == LoopCrossfadeMode::PreEntry)
        })
        .ok_or_else(|| {
            Error::Invalid(
                "Callback loop points require matching directional traversal and a pre-entry fade"
                    .into(),
            )
        })
}
