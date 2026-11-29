//! Prepare an ordered sample run list from a captured phrase.

use crate::arpeggiator_capture::{CapturedPhrase, SourceNote};
use crate::envelfo::PreparationLimits;
use crate::error::Error;
use crate::identifier::Identifier;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tail {
    Whole,
    Gate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionRun<'a> {
    pub name: &'a Identifier,
    pub asset: &'a Identifier,
    pub start_frame: i64,
    pub end_frame: i64,
}

/// Keep the caller's selection order, including repeated notes. Contiguous
/// selections from one asset share a run so their common edge has no seam.
pub fn prepare<'a>(
    phrase: &'a CapturedPhrase,
    selected: &[SourceNote],
    decoded_shapes: &BTreeMap<String, Vec<usize>>,
    channels: &[i64],
    seam_fade_frames: i64,
    tail: Tail,
    limits: PreparationLimits,
) -> Result<Vec<RegionRun<'a>>, Error> {
    if phrase.timebase().rate().integer_hz().is_none()
        || channels.is_empty()
        || channels.iter().copied().collect::<BTreeSet<_>>().len() != channels.len()
    {
        return Err(invalid(
            "region playback requires an integer rate and selected channels",
        ));
    }
    if seam_fade_frames < 0 {
        return Err(invalid("seam fade frames must be nonnegative"));
    }
    if selected.len() > limits.max_records() {
        return Err(Error::Limit("selected region count"));
    }
    let known: BTreeMap<_, _> = phrase
        .notes()
        .iter()
        .map(|note| (&note.note_id, note))
        .collect();
    let mut runs: Vec<RegionRun<'_>> = Vec::new();
    for note in selected {
        let region = known
            .get(&note.note_id)
            .filter(|source| **source == note)
            .and_then(|source| source.region.as_ref())
            .ok_or_else(|| invalid("region note must belong to the source phrase"))?;
        if region.loop_settings().is_some() {
            return Err(invalid("looped regions require a playback policy"));
        }
        let start = region.start_frame();
        let end = match tail {
            Tail::Whole => region.end_frame(),
            Tail::Gate => note.gate_end_tick,
        };
        if !(start < end && end <= region.end_frame()) {
            return Err(invalid("sample gate must end within its region"));
        }
        let asset = region.asset();
        let width = decoded_shapes
            .get(asset.as_str())
            .and_then(|shape| shape.get(1));
        if !width.is_some_and(|&width| {
            channels
                .iter()
                .all(|&channel| usize::try_from(channel).is_ok_and(|channel| channel < width))
        }) {
            return Err(invalid("region asset or channel is unavailable"));
        }
        if let Some(last) = runs
            .last_mut()
            .filter(|run| run.asset == asset && run.end_frame == start)
        {
            last.end_frame = end;
        } else {
            runs.push(RegionRun {
                name: region.name(),
                asset,
                start_frame: start,
                end_frame: end,
            });
        }
    }
    if runs.windows(2).any(|pair| {
        seam_fade_frames
            > (pair[0].end_frame - pair[0].start_frame).min(pair[1].end_frame - pair[1].start_frame)
    }) {
        return Err(invalid("seam fade exceeds an adjacent region run"));
    }
    Ok(runs)
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
