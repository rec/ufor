//! Autonomous scalar envelope curves and shared segment interpolation.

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
    pub duration_frames: f64,
    pub curve: f64,
}

/// The exact position at the last playback event of a resolved envelope phase.
#[derive(Clone, Copy, Debug)]
pub struct FrameAnchor {
    pub at: Rational,
    pub coordinate: Rational,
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
        if self.rate < 0.into() {
            return Err(Error::Invalid("envelope rate must be nonnegative".into()));
        }
        if self.rate == 0.into() {
            return Ok(None);
        }
        let scale = if indefinite {
            1.into()
        } else {
            segments.iter().try_fold(0.into(), |sum: Rational, part| {
                let EnvelopeSegment::Definite(part) = part else {
                    return Err(Error::Invalid(
                        "envelope phase requires resolved segments".into(),
                    ));
                };
                sum.checked_add(part.duration())
            })?
        };
        if scale == 0.into() {
            return Ok(None);
        }
        let speed = self.rate.checked_mul(scale)?;
        let elapsed = self
            .coordinate
            .checked_div(self.rate)?
            .checked_add(at.checked_sub(self.at)?)?;
        Ok(Some((elapsed, speed)))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FrameSpanMode {
    Amplitude,
    ReleaseAmplitude,
    Modulation,
}

/// Resolve half-open frame spans for a forward, already materialized envelope
/// phase. Later spans override earlier spans. Release tails settle to silence.
pub fn frame_spans(
    initial: f64,
    segments: &[EnvelopeSegment],
    elapsed: Rational,
    speed: Rational,
    frames: i64,
    sample_rate: i64,
    release: bool,
) -> Result<Vec<FrameSpan>, Error> {
    let mode = if release {
        FrameSpanMode::ReleaseAmplitude
    } else {
        FrameSpanMode::Amplitude
    };
    plan_frame_spans(initial, segments, elapsed, speed, frames, sample_rate, mode)
}

/// Prepare a resolved modulation phase, holding the initial and final levels
/// before and after the authored segments.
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
    if frames < 0 || sample_rate <= 0 || speed <= 0.into() {
        return Err(Error::Invalid("invalid envelope frame span clock".into()));
    }
    let rate = Rational::from(sample_rate);
    let boundary_frame = |boundary: Rational| -> Result<i64, Error> {
        let offset = boundary.checked_sub(elapsed)?;
        let numerator = i128::from(offset.numerator()) * i128::from(sample_rate);
        let denominator = i128::from(offset.denominator());
        let ceil =
            numerator.div_euclid(denominator) + i128::from(numerator.rem_euclid(denominator) != 0);
        Ok(ceil.clamp(0, i128::from(frames)) as i64)
    };
    let mut spans = vec![constant_span(0, frames, initial)];
    let mut boundary = Rational::from(0);
    let mut entry = initial;
    for segment in segments {
        let segment = match segment {
            EnvelopeSegment::Definite(segment) => segment,
            EnvelopeSegment::Indefinite => {
                spans.push(constant_span(boundary_frame(boundary)?, frames, entry));
                if mode != FrameSpanMode::Modulation {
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
        let first = boundary_frame(boundary)?;
        let last = boundary_frame(end)?;
        let target = segment.to().value();
        if first < last {
            spans.push(FrameSpan {
                first,
                end: last,
                entry,
                delta: target - entry,
                origin: elapsed
                    .checked_sub(boundary)?
                    .checked_div(duration)?
                    .to_f64(),
                duration_frames: duration.checked_mul(rate)?.to_f64(),
                curve: segment.curve(),
            });
        }
        boundary = end;
        entry = target;
    }
    if mode != FrameSpanMode::Modulation {
        spans[0].entry = entry;
    }
    match mode {
        FrameSpanMode::Amplitude => {}
        FrameSpanMode::ReleaseAmplitude => {
            spans.push(constant_span(boundary_frame(boundary)?, frames, 0.0));
        }
        FrameSpanMode::Modulation => {
            spans.push(constant_span(boundary_frame(boundary)?, frames, entry));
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
                let progress =
                    curve_progress(elapsed.checked_div(duration)?.to_f64(), segment.curve());
                let delta = end - value;
                return finite(if delta.is_finite() {
                    value + delta * progress
                } else {
                    (1.0 - progress) * value + progress * end
                });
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

fn constant_span(first: i64, end: i64, entry: f64) -> FrameSpan {
    FrameSpan {
        first,
        end,
        entry,
        delta: 0.0,
        origin: 0.0,
        duration_frames: 1.0,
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
