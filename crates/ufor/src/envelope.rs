//! Autonomous scalar envelope curves and shared segment interpolation.

use crate::control::tempo::TempoMap;
use crate::envelfo::{EnvelopeSegment, Segment};
use crate::error::Error;
use crate::number::Rational;
use crate::quantity::finite;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSpan {
    pub first: i64,
    pub end: i64,
    pub entry: f64,
    pub delta: f64,
    pub origin: f64,
    /// Negative for a span sampled backwards.
    pub duration_frames: f64,
    pub origin_frame: i64,
    pub curve: f64,
}

/// The exact position at the last playback event of a resolved envelope phase.
#[derive(Clone, Copy, Debug)]
pub struct FrameAnchor {
    pub at: Rational,
    pub coordinate: Rational,
    /// Signed coordinate change per second.
    pub rate: Rational,
}

impl FrameAnchor {
    /// Return elapsed seconds and the segment duration scale for block sampling.
    /// A stationary or zero-duration phase has no moving spans.
    pub fn timing(
        &self,
        segments: &[EnvelopeSegment],
        indefinite: bool,
        at: Rational,
    ) -> Result<Option<(Rational, Rational)>, Error> {
        if self.rate == 0.into() {
            return Ok(None);
        }
        let scale = phase_scale(segments, indefinite)?.unwrap_or(1.into());
        if scale == 0.into() {
            return Ok(None);
        }
        let speed = self.rate.checked_mul(scale)?;
        let (delta, rate) = if self.rate < 0.into() {
            (
                self.at.checked_sub(at)?,
                Rational::from(0).checked_sub(self.rate)?,
            )
        } else {
            (at.checked_sub(self.at)?, self.rate)
        };
        let elapsed = self.coordinate.checked_div(rate)?.checked_add(delta)?;
        Ok(Some((elapsed, speed)))
    }
}

/// The resolved segments and exact coordinate system of a one-shot phase.
pub struct ResolvedPhase<'a> {
    initial: f64,
    segments: &'a [EnvelopeSegment],
    scale: Option<Rational>,
}

impl<'a> ResolvedPhase<'a> {
    /// Indefinite envelopes use clock units directly, even during a finite release.
    pub fn new(
        initial: f64,
        segments: &'a [EnvelopeSegment],
        indefinite: bool,
    ) -> Result<Self, Error> {
        finite(initial)?;
        let scale = phase_scale(segments, indefinite)?;
        Ok(Self {
            initial,
            segments,
            scale,
        })
    }

    /// Observe a resolved one-shot phase at a fixed coordinate.
    /// The second result indicates that every segment has completed.
    pub fn value_at(&self, coordinate: Rational) -> Result<(f64, bool), Error> {
        let coordinate = coordinate.max(0.into());
        let mut elapsed = match self.scale {
            Some(scale) => coordinate.min(1.into()).checked_mul(scale)?,
            None => coordinate,
        };
        let mut entry = self.initial;
        for segment in self.segments {
            let EnvelopeSegment::Definite(segment) = segment else {
                return Ok((entry, false));
            };
            let duration = segment.duration();
            let target = segment.to().value();
            if elapsed < duration {
                let progress =
                    curve_progress(elapsed.checked_div(duration)?.to_f64(), segment.curve());
                return Ok((finite(entry + (target - entry) * progress)?, false));
            }
            elapsed = elapsed.checked_sub(duration)?;
            entry = target;
        }
        Ok((entry, true))
    }

    /// Sample the beat clock at integer audio frames through stops and tempo changes.
    pub fn beat_samples(
        &self,
        anchor: FrameAnchor,
        tempo: &TempoMap,
        start: i64,
        frames: usize,
        sample_rate: i64,
    ) -> Result<Vec<f64>, Error> {
        let count = i64::try_from(frames).map_err(|_| Error::ArithmeticRange)?;
        let end = start.checked_add(count).ok_or(Error::ArithmeticRange)?;
        if start < 0 {
            return Err(Error::Invalid("clock time must be nonnegative".into()));
        }
        let points = tempo.frame_points(sample_rate)?;
        let mut index = points.partition_point(|point| point.frame <= start.into()) - 1;
        let mut samples = Vec::with_capacity(frames);
        for frame in start..end {
            let frame = Rational::from(frame);
            while points
                .get(index + 1)
                .is_some_and(|point| point.frame <= frame)
            {
                index += 1;
            }
            let point = points[index];
            let beat = point.elapsed_beat.checked_add(
                frame
                    .checked_sub(point.frame)?
                    .checked_mul(point.beats_per_frame)?,
            )?;
            if beat < anchor.at {
                return Err(Error::Invalid(
                    "query precedes current state; replay events to seek".into(),
                ));
            }
            let coordinate = anchor
                .coordinate
                .checked_add(beat.checked_sub(anchor.at)?.checked_mul(anchor.rate)?)?;
            samples.push(self.value_at(coordinate)?.0);
        }
        Ok(samples)
    }
}

fn phase_scale(segments: &[EnvelopeSegment], indefinite: bool) -> Result<Option<Rational>, Error> {
    let mut scale = Rational::from(0);
    for segment in segments {
        match segment {
            EnvelopeSegment::Definite(segment) if !indefinite => {
                scale = scale.checked_add(segment.duration())?;
            }
            EnvelopeSegment::Definite(_) => {}
            EnvelopeSegment::Indefinite if indefinite => {}
            _ => {
                return Err(Error::Invalid(
                    "envelope phase requires resolved segments".into(),
                ));
            }
        }
    }
    Ok((!indefinite).then_some(scale))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FrameSpanMode {
    Amplitude,
    SilentTail,
    Modulation,
}

/// Resolve half-open frame spans for an already materialized envelope phase.
/// The sign of speed selects direction. Later spans override earlier spans.
pub fn frame_spans(
    initial: f64,
    segments: &[EnvelopeSegment],
    elapsed: Rational,
    speed: Rational,
    frames: i64,
    sample_rate: i64,
    silence_at_end: bool,
) -> Result<Vec<FrameSpan>, Error> {
    let mode = if silence_at_end {
        FrameSpanMode::SilentTail
    } else {
        FrameSpanMode::Amplitude
    };
    plan_frame_spans(initial, segments, elapsed, speed, frames, sample_rate, mode)
}

/// Prepare a resolved modulation phase, holding the values at the first and
/// last coordinates outside the authored segments.
pub fn modulation_frame_spans(
    initial: f64,
    segments: &[EnvelopeSegment],
    elapsed: Rational,
    speed: Rational,
    frames: i64,
    sample_rate: i64,
) -> Result<Vec<FrameSpan>, Error> {
    plan_frame_spans(
        initial,
        segments,
        elapsed,
        speed,
        frames,
        sample_rate,
        FrameSpanMode::Modulation,
    )
}

fn plan_frame_spans(
    initial: f64,
    segments: &[EnvelopeSegment],
    elapsed: Rational,
    speed: Rational,
    frames: i64,
    sample_rate: i64,
    mode: FrameSpanMode,
) -> Result<Vec<FrameSpan>, Error> {
    finite(initial)?;
    if frames < 0 || sample_rate <= 0 || speed == 0.into() {
        return Err(Error::Invalid("invalid envelope frame span clock".into()));
    }
    let reverse = speed < 0.into();
    let speed = if reverse {
        Rational::from(0).checked_sub(speed)?
    } else {
        speed
    };
    let rate = Rational::from(sample_rate);
    let boundary_frame = |boundary: Rational| -> Result<i64, Error> {
        let offset = if reverse {
            elapsed.checked_sub(boundary)?
        } else {
            boundary.checked_sub(elapsed)?
        };
        let numerator = i128::from(offset.numerator()) * i128::from(sample_rate);
        let denominator = i128::from(offset.denominator());
        let floor = numerator.div_euclid(denominator);
        let edge = floor + i128::from(reverse || numerator.rem_euclid(denominator) != 0);
        Ok(edge.clamp(0, i128::from(frames)) as i64)
    };
    let tail = |boundary, entry| -> Result<FrameSpan, Error> {
        let edge = boundary_frame(boundary)?;
        Ok(
            if boundary == Rational::from(0) && (reverse || mode == FrameSpanMode::Modulation) {
                constant_span(0, frames, entry)
            } else if reverse {
                constant_span(0, edge, entry)
            } else {
                constant_span(edge, frames, entry)
            },
        )
    };
    let make_span = |(first, end), boundary, duration: Rational, (entry, target), curve| {
        let offset = elapsed.checked_sub(boundary)?;
        let offset = if reverse {
            offset.checked_sub(Rational::new(first, sample_rate)?)?
        } else {
            offset
        };
        let duration_frames = duration.checked_mul(rate)?.to_f64();
        Ok::<_, Error>(FrameSpan {
            first,
            end,
            entry,
            delta: target - entry,
            origin: offset.checked_div(duration)?.to_f64(),
            duration_frames: if reverse {
                -duration_frames
            } else {
                duration_frames
            },
            origin_frame: if reverse { first } else { 0 },
            curve,
        })
    };
    let mut spans = vec![constant_span(0, frames, initial)];
    let mut boundary = Rational::from(0);
    let mut entry = initial;
    for segment in segments {
        let segment = match segment {
            EnvelopeSegment::Definite(segment) => segment,
            EnvelopeSegment::Indefinite => {
                spans.push(tail(boundary, entry)?);
                if !reverse && mode != FrameSpanMode::Modulation {
                    spans[0].entry = entry;
                }
                return Ok(spans);
            }
            EnvelopeSegment::Approach(_) => {
                return Err(Error::Invalid(
                    "captured envelope must be resolved before sampling".into(),
                ));
            }
        };
        let duration = segment.duration().checked_div(speed)?;
        let end = boundary.checked_add(duration)?;
        let (first, last) = if reverse {
            (boundary_frame(end)?, boundary_frame(boundary)?)
        } else {
            (boundary_frame(boundary)?, boundary_frame(end)?)
        };
        let target = segment.to().value();
        if boundary == 0.into() && duration > 0.into() {
            if reverse {
                spans.push(constant_span(last, frames, entry));
            } else if first > 0 && entry != initial && mode == FrameSpanMode::Modulation {
                spans.push(constant_span(0, first, entry));
            }
        }
        if first < last {
            if let Some(table) = segment.progress_table() {
                if last - first == 1 {
                    let frame = Rational::new(first, sample_rate)?;
                    let coordinate = if reverse {
                        elapsed.checked_sub(frame)?
                    } else {
                        elapsed.checked_add(frame)?
                    };
                    let progress = coordinate
                        .checked_sub(boundary)?
                        .checked_div(duration)?
                        .to_f64();
                    let value = blend(entry, target, segment_progress(progress, segment));
                    spans.push(constant_span(first, last, value));
                } else {
                    let step = duration.checked_div(((table.len() - 1) as i64).into())?;
                    let mut left = boundary;
                    for values in table.windows(2) {
                        let right = left.checked_add(step)?;
                        let (first, last) = if reverse {
                            (boundary_frame(right)?, boundary_frame(left)?)
                        } else {
                            (boundary_frame(left)?, boundary_frame(right)?)
                        };
                        if first < last {
                            spans.push(make_span(
                                (first, last),
                                left,
                                step,
                                (
                                    blend(entry, target, values[0]),
                                    blend(entry, target, values[1]),
                                ),
                                0.0,
                            )?);
                        }
                        left = right;
                    }
                }
            } else {
                spans.push(make_span(
                    (first, last),
                    boundary,
                    duration,
                    (entry, target),
                    segment.curve(),
                )?);
            }
        }
        boundary = end;
        entry = target;
    }
    if !reverse && mode != FrameSpanMode::Modulation {
        spans[0].entry = entry;
    }
    match mode {
        FrameSpanMode::Amplitude if !reverse => {}
        FrameSpanMode::SilentTail => {
            spans.push(tail(boundary, 0.0)?);
        }
        FrameSpanMode::Amplitude | FrameSpanMode::Modulation => {
            spans.push(tail(boundary, entry)?);
        }
    }
    Ok(spans)
}

/// A finite scalar initial level followed by one or more shared segments.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "CurveDefinition")]
pub struct Curve {
    initial: f64,
    segments: Vec<Segment>,
    repeat: bool,
    #[serde(skip)]
    period: Option<Rational>,
}

impl Curve {
    pub fn new(initial: f64, segments: Vec<Segment>, repeat: bool) -> Result<Self, Error> {
        finite(initial)?;
        if segments.is_empty() {
            return Err(Error::Invalid("curve requires at least one segment".into()));
        }
        let period = if repeat {
            let total = segments
                .iter()
                .try_fold(Rational::from(0), |sum, segment| {
                    sum.checked_add(segment.duration())
                })?;
            if total.numerator() == 0 {
                return Err(Error::Invalid(
                    "repeating curve requires a positive period".into(),
                ));
            }
            Some(total)
        } else {
            None
        };
        Ok(Self {
            initial,
            segments,
            repeat,
            period,
        })
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// Evaluate at a nonnegative rational distance from activation, using the
    /// authored duration magnitudes. Clock conversion belongs to the caller.
    pub fn at(&self, mut elapsed: Rational) -> Result<f64, Error> {
        if elapsed.numerator() < 0 {
            return Err(Error::Invalid("curve position precedes activation".into()));
        }
        if let Some(period) = self.period {
            elapsed = elapsed.checked_rem(period)?;
        }
        let mut value = self.initial;
        for segment in &self.segments {
            let duration = segment.duration();
            let end = segment.to().value();
            if elapsed < duration {
                let progress = segment_progress(elapsed.checked_div(duration)?.to_f64(), segment);
                return finite(blend(value, end, progress));
            }
            elapsed = elapsed.checked_sub(duration)?;
            value = end;
        }
        Ok(value)
    }
}

/// Shape normalized segment progress with a signed exponential curve.
///
/// The caller supplies progress in `[0, 1]` and a finite curve coefficient.
/// A zero coefficient gives linear progress. Both endpoints are exact.
#[inline]
pub fn curve_progress(progress: f64, curve: f64) -> f64 {
    if curve == 0.0 || progress == 0.0 || progress == 1.0 {
        return progress;
    }
    if curve > 0.0 {
        (curve * (progress - 1.0)).exp() * (-curve * progress).exp_m1() / (-curve).exp_m1()
    } else {
        (curve * progress).exp_m1() / curve.exp_m1()
    }
}

/// Observe a segment's normalized level progress at a position in `[0, 1]`.
pub fn segment_progress(progress: f64, segment: &Segment) -> f64 {
    let Some(table) = segment.progress_table() else {
        return curve_progress(progress, segment.curve());
    };
    if progress == 0.0 || progress == 1.0 {
        return progress;
    }
    let position = progress * (table.len() - 1) as f64;
    let index = (position as usize).min(table.len() - 2);
    blend(table[index], table[index + 1], position - index as f64)
}

fn blend(entry: f64, target: f64, progress: f64) -> f64 {
    let delta = target - entry;
    if delta.is_finite() {
        entry + delta * progress
    } else {
        (1.0 - progress) * entry + progress * target
    }
}

fn constant_span(first: i64, end: i64, entry: f64) -> FrameSpan {
    FrameSpan {
        first,
        end,
        entry,
        delta: 0.0,
        origin: 0.0,
        duration_frames: 1.0,
        origin_frame: 0,
        curve: 0.0,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurveDefinition {
    #[serde(default)]
    initial: f64,
    segments: Vec<Segment>,
    #[serde(default)]
    repeat: bool,
}

impl TryFrom<CurveDefinition> for Curve {
    type Error = Error;

    fn try_from(value: CurveDefinition) -> Result<Self, Error> {
        Self::new(value.initial, value.segments, value.repeat)
    }
}
