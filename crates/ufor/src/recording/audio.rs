use super::{invalid, nonnegative};
use crate::{
    error::Error, identifier::Identifier, samples::routing::check_layout,
    synth::score::AudioStream, time::TickRange,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioTrack {
    pub name: Identifier,
    pub source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_name: Option<String>,
    pub stream: AudioStream,
    #[serde(deserialize_with = "crate::time::deserialize_tick")]
    pub end: i64,
    #[serde(default)]
    pub fragments: Vec<AudioFragment>,
    #[serde(default)]
    pub unmapped_fragments: Vec<UnmappedAudioFragment>,
    #[serde(default)]
    pub gaps: Vec<Gap>,
    #[serde(default)]
    pub discontinuities: Vec<AudioDiscontinuity>,
}

impl AudioTrack {
    pub(super) fn validate(&self) -> Result<(), Error> {
        check_layout(&self.stream.channels)?;
        if self.source_id.is_empty() {
            return Err(invalid("audio source ID must be nonempty"));
        }
        nonnegative(self.end)?;
        self.validate_discontinuities()?;

        let mut fragments: Vec<_> = self.fragments.iter().collect();
        fragments.sort_by_key(|fragment| (fragment.start, fragment.count));
        let mut identities = BTreeSet::new();
        let mut intervals =
            Vec::with_capacity(fragments.len() + self.unmapped_fragments.len() + self.gaps.len());
        let mut previous: Option<(&AudioFragment, i64)> = None;
        for fragment in fragments {
            nonnegative(fragment.asset_start)?;
            nonnegative(fragment.start)?;
            nonnegative(fragment.count)?;
            let end = fragment
                .start
                .checked_add(fragment.count)
                .ok_or(Error::ArithmeticRange)?;
            if end > self.end {
                return Err(invalid("audio fragment exceeds stream extent"));
            }
            if !identities.insert((&fragment.asset, fragment.asset_start, fragment.start)) {
                return Err(invalid("duplicate audio fragment identity"));
            }
            if let Some((left, left_end)) = previous {
                if left_end > fragment.start
                    && !(left.variant_group.is_some()
                        && left.variant_group == fragment.variant_group
                        && left.start == fragment.start
                        && left.count == fragment.count
                        && left.asset != fragment.asset)
                {
                    return Err(invalid(
                        "overlapping audio fragments require exact variants",
                    ));
                }
            }
            intervals.push((fragment.start, end, false));
            previous = Some((fragment, end));
        }
        for fragment in &self.unmapped_fragments {
            nonnegative(fragment.count)?;
            let start = fragment.journal_range.start();
            let end = fragment.journal_range.end();
            if start < 0 || end > self.end {
                return Err(invalid("unmapped journal interval exceeds stream extent"));
            }
            intervals.push((start, end, false));
        }
        let mut previous_gap = 0;
        for gap in &self.gaps {
            let (start, end) = (gap.range.start(), gap.range.end());
            if start < previous_gap || end > self.end {
                return Err(invalid("gaps must be ordered and within the stream extent"));
            }
            previous_gap = end;
            intervals.push((start, end, true));
        }
        intervals.sort_unstable();
        let (mut audio_end, mut gap_end, mut covered) = (0, 0, 0);
        for (start, end, is_gap) in intervals {
            if is_gap {
                if start < audio_end {
                    return Err(invalid("gap overlaps captured audio"));
                }
                gap_end = gap_end.max(end);
            } else {
                if start < gap_end {
                    return Err(invalid("gap overlaps captured audio"));
                }
                audio_end = audio_end.max(end);
            }
            if start > covered {
                return Err(invalid(
                    "uncaptured audio intervals must have explicit gaps",
                ));
            }
            covered = covered.max(end);
        }
        if covered != self.end {
            return Err(invalid(
                "uncaptured audio intervals must have explicit gaps",
            ));
        }
        Ok(())
    }

    fn validate_discontinuities(&self) -> Result<(), Error> {
        let (mut previous, mut unknown) = (None, false);
        for event in &self.discontinuities {
            if let Some(frame) = event.frame {
                if frame < 0 || frame > self.end || previous.is_some_and(|last| frame <= last) {
                    return Err(invalid(
                        "audio discontinuities must be ordered, unique, and within the stream",
                    ));
                }
                previous = Some(frame);
            } else if std::mem::replace(&mut unknown, true) {
                return Err(invalid(
                    "audio discontinuities must be ordered, unique, and within the stream",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioFragment {
    pub asset: Identifier,
    #[serde(default, deserialize_with = "crate::time::deserialize_frame")]
    pub asset_start: i64,
    #[serde(deserialize_with = "crate::time::deserialize_tick")]
    pub start: i64,
    #[serde(deserialize_with = "crate::time::deserialize_frame")]
    pub count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_group: Option<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnmappedAudioFragment {
    pub asset: Identifier,
    #[serde(deserialize_with = "crate::time::deserialize_frame")]
    pub count: i64,
    pub journal_range: TickRange,
    #[serde(default)]
    pub reason: UnmappedReason,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmappedReason {
    #[default]
    FrameCountMismatch,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioDiscontinuity {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::time::deserialize_optional_frame"
    )]
    pub frame: Option<i64>,
    #[serde(default)]
    pub reason: DiscontinuityReason,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscontinuityReason {
    #[default]
    InputOverflow,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    #[serde(flatten)]
    pub range: TickRange,
    pub reason: GapReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    Unknown,
    SilenceSuppressed,
    InputOverflow,
    Disconnected,
    ShortCapture,
}
