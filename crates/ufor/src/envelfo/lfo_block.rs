//! Offline sampling from an exact LFO anchor.

use super::{Body, Clock, Generator, Lfo, PositionDriver, Rate, Waveform};
use crate::{control::tempo::TempoMap, error::Error, number::Rational, oscillator};
use std::f64::consts::TAU;

/// The time, phase and activation age at the last playback event.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub at: Rational,
    pub coordinate: Rational,
    pub age: Rational,
    pub rate: Rational,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    Forward,
    Reverse,
    Paused,
}

/// Sample without interpolation on a seconds or beat clock.
pub fn sample_exact(
    definition: &Generator,
    anchor: Anchor,
    motion: Motion,
    start: i64,
    frames: usize,
    rate: i64,
    tempo: Option<&TempoMap>,
) -> Result<Vec<[f64; 2]>, Error> {
    let Body::Lfo(lfo) = definition.body() else {
        return Err(Error::Invalid("expected an LFO definition".into()));
    };
    if lfo.stopped_rate_hz().is_some() {
        return Err(Error::Invalid(
            "stopped-rate LFO requires transport sampling with a voice onset".into(),
        ));
    }
    if rate <= 0 || anchor.rate < 0.into() || anchor.age < 0.into() {
        return Err(Error::Invalid("invalid LFO block clock".into()));
    }
    let beat_points = if definition.settings().clock() == Clock::Beats {
        if start < 0 {
            return Err(Error::Invalid("clock time must be nonnegative".into()));
        }
        Some(
            tempo
                .ok_or_else(|| Error::Invalid("beat-clock LFO requires a host tempo map".into()))?
                .frame_points(rate)?,
        )
    } else {
        None
    };
    let transport = definition.settings().position_driver() == PositionDriver::Transport;
    let (coordinate, phase_rate) = if transport {
        let Rate::Literal(rate) = lfo.rate() else {
            return Err(Error::Invalid("transport LFO rate must be resolved".into()));
        };
        (lfo.phase(), *rate)
    } else {
        let rate = match motion {
            Motion::Forward => anchor.rate,
            Motion::Reverse => anchor.rate.checked_mul((-1).into())?,
            Motion::Paused => 0.into(),
        };
        (anchor.coordinate, rate)
    };
    let mut output = values(frames)?;
    let mut point = 0;
    for (offset, sample) in output.iter_mut().enumerate() {
        let frame = start
            .checked_add(offset as i64)
            .ok_or(Error::ArithmeticRange)?;
        let at = if let Some(points) = &beat_points {
            while points
                .get(point + 1)
                .is_some_and(|next| next.frame <= frame.into())
            {
                point += 1;
            }
            let current = points[point];
            let beat = if transport {
                current.transport_beat
            } else {
                current.elapsed_beat
            };
            if current.beats_per_frame == 0.into() {
                beat
            } else {
                beat.checked_add(
                    Rational::from(frame)
                        .checked_sub(current.frame)?
                        .checked_mul(current.beats_per_frame)?,
                )?
            }
        } else {
            Rational::new(frame, rate)?
        };
        let (phase, weight) = if transport {
            (
                wrapped_sum(coordinate, wrapped_product(phase_rate, at)?)?,
                1.0,
            )
        } else {
            if at < anchor.at {
                return Err(Error::Invalid(
                    "LFO query precedes its current state".into(),
                ));
            }
            let elapsed = if motion == Motion::Paused {
                0.into()
            } else {
                at.checked_sub(anchor.at)?
            };
            let phase = wrapped_sum(coordinate, wrapped_product(phase_rate, elapsed)?)?;
            (phase, activation(lfo, anchor.age.checked_add(elapsed)?)?)
        };
        let value = oscillator::shape_value(lfo.shape(), phase, lfo.duty_cycle())?;
        *sample = [lfo.center() + lfo.depth() * value, weight];
    }
    Ok(output)
}

/// Sample the raw waveform at the authored phase plus `rate * position`.
///
/// The caller supplies the rate in turns per unit of the position. The
/// product is reduced modulo one before converting to the waveform.
pub fn shape_at_position(lfo: &Lfo, position: Rational, rate: Rational) -> Result<f64, Error> {
    let phase = wrapped_sum(lfo.phase(), wrapped_product(rate, position)?)?;
    oscillator::shape_value(lfo.shape(), phase, lfo.duty_cycle())
}

/// Sample a fixed-period transport LFO with voice-local Hz fallback.
///
/// `onset` is the voice's absolute activation time in seconds. While the host
/// plays, phase follows its beat position. While it is stopped, phase advances
/// by the physical time spent stopped since onset, ignoring seeks.
pub fn sample_transport_exact(
    definition: &Generator,
    onset: Rational,
    start: i64,
    frames: usize,
    rate: i64,
    tempo: &TempoMap,
) -> Result<Vec<[f64; 2]>, Error> {
    let Body::Lfo(lfo) = definition.body() else {
        return Err(Error::Invalid("expected an LFO definition".into()));
    };
    let (Some(stopped_rate), Rate::Literal(beat_rate)) = (lfo.stopped_rate_hz(), lfo.rate()) else {
        return Err(Error::Invalid(
            "expected a fixed-period stopped-rate LFO".into(),
        ));
    };
    if rate <= 0 || onset < 0.into() || Rational::new(start, rate)? < onset {
        return Err(Error::Invalid("invalid transport LFO block clock".into()));
    }
    let points = tempo.frame_points(rate)?;
    let onset_frame = onset.checked_mul(rate.into())?;
    let mut point = points.partition_point(|p| p.frame <= onset_frame) - 1;
    let mut stopped_frames = Rational::from(0);
    let mut output = values(frames)?;
    for (offset, sample) in output.iter_mut().enumerate() {
        let frame = Rational::from(
            start
                .checked_add(i64::try_from(offset).map_err(|_| Error::ArithmeticRange)?)
                .ok_or(Error::ArithmeticRange)?,
        );
        while let Some(next) = points.get(point + 1).filter(|p| p.frame <= frame) {
            let current = points[point];
            if current.beats_per_frame == 0.into() {
                stopped_frames = stopped_frames
                    .checked_add(next.frame.checked_sub(current.frame.max(onset_frame))?)?;
            }
            point += 1;
        }
        let current = points[point];
        let (position, phase_rate) = if current.beats_per_frame == 0.into() {
            let stopped = stopped_frames
                .checked_add(frame.checked_sub(current.frame.max(onset_frame))?)?
                .checked_div(rate.into())?;
            (stopped, stopped_rate)
        } else {
            let beat = current.transport_beat.checked_add(
                frame
                    .checked_sub(current.frame)?
                    .checked_mul(current.beats_per_frame)?,
            )?;
            (beat, *beat_rate)
        };
        let wave = shape_at_position(lfo, position, phase_rate)?;
        *sample = [lfo.center() + lfo.depth() * wave, 1.0];
    }
    Ok(output)
}

/// Return value and activation columns for a seconds-clock LFO.
/// Sine interpolation uses knots aligned to the last event's first frame.
pub fn sample(
    definition: &Lfo,
    anchor: Anchor,
    start: i64,
    frames: usize,
    rate: i64,
    interval: i64,
) -> Result<Vec<[f64; 2]>, Error> {
    if definition.stopped_rate_hz().is_some() {
        return Err(Error::Invalid(
            "stopped-rate LFO requires transport sampling with a voice onset".into(),
        ));
    }
    if rate <= 0 || interval <= 0 || anchor.rate < 0.into() || anchor.age < 0.into() {
        return Err(Error::Invalid("invalid forward LFO block clock".into()));
    }
    let at = Rational::new(start, rate)?;
    if at < anchor.at {
        return Err(Error::Invalid(
            "LFO query precedes its current state".into(),
        ));
    }
    if frames == 0 {
        return Ok(Vec::new());
    }
    let interval = if definition.shape() != Waveform::Sine
        || i128::from(anchor.rate.numerator()) * i128::from(interval) * 2
            >= i128::from(anchor.rate.denominator()) * i128::from(rate)
    {
        1
    } else {
        interval
    };
    let first_event_frame = anchor.at.checked_mul(rate.into())?.ceil();
    let offset =
        (i128::from(start) - i128::from(first_event_frame)).rem_euclid(i128::from(interval)) as i64;
    let first = start.checked_sub(offset).ok_or(Error::ArithmeticRange)?;
    let stride = usize::try_from(interval).map_err(|_| Error::ArithmeticRange)?;
    let offset = usize::try_from(offset).map_err(|_| Error::ArithmeticRange)?;
    let count = if stride == 1 {
        frames
    } else {
        (offset
            .checked_add(frames - 1)
            .ok_or(Error::ArithmeticRange)?
            / stride)
            .checked_add(2)
            .ok_or(Error::ArithmeticRange)?
    };
    let mut output = values(count)?;
    let first_time = Rational::new(first, rate)?;
    let phase = wrapped_sum(
        anchor.coordinate,
        wrapped_product(anchor.rate, first_time.checked_sub(anchor.at)?)?,
    )?;
    let step = wrapped_product(anchor.rate, Rational::new(interval, rate)?)?;
    fill_phases(definition, phase, step, &mut output)?;
    if stride > 1 {
        let mut interpolated = values(frames)?;
        for (index, value) in interpolated.iter_mut().enumerate() {
            let position = index + offset;
            let knot = position / stride;
            let from = output[knot][0];
            let to = output[knot + 1][0];
            value[0] = from + (to - from) / interval as f64 * (position % stride) as f64;
        }
        output = interpolated;
    }
    let age = anchor
        .age
        .checked_add(at.checked_sub(anchor.at)?)?
        .checked_sub(definition.delay())?;
    let delayed = frame_count(Rational::from(0).checked_sub(age)?, rate, frames)?;
    let fading = frame_count(definition.fade_in().checked_sub(age)?, rate, frames)?;
    for value in &mut output[delayed..] {
        value[1] = 1.0;
    }
    if delayed < fading {
        let weight = age
            .checked_add(Rational::new(delayed as i64, rate)?)?
            .checked_div(definition.fade_in())?
            .to_f64();
        let step = Rational::from(1)
            .checked_div(definition.fade_in().checked_mul(rate.into())?)?
            .to_f64();
        for (offset, value) in output[delayed..fading].iter_mut().enumerate() {
            value[1] = (weight + step * offset as f64).clamp(0.0, 1.0);
        }
    }
    for value in &mut output {
        value[0] = definition.center() + definition.depth() * value[0];
    }
    Ok(output)
}

fn fill_phases(
    definition: &Lfo,
    mut phase: Rational,
    step: Rational,
    output: &mut [[f64; 2]],
) -> Result<(), Error> {
    let duty = definition.duty_cycle();
    let mut first = 0;
    while first < output.len() {
        let rising = phase < duty;
        let boundary = if rising { duty } else { 1.into() };
        let count = if step == 0.into() {
            output.len() - first
        } else {
            let span = boundary.checked_sub(phase)?.checked_div(step)?.ceil();
            (output.len() - first).min(usize::try_from(span).unwrap_or(usize::MAX))
        };
        let (origin, increment) = if definition.shape() == Waveform::Triangle {
            let (distance, width) = if rising {
                (phase, duty)
            } else {
                (
                    phase.checked_sub(duty)?,
                    Rational::from(1).checked_sub(duty)?,
                )
            };
            (
                distance.checked_div(width)?,
                if count > 1 {
                    step.checked_div(width)?
                } else {
                    0.into()
                },
            )
        } else {
            (phase, step)
        };
        let (origin, increment) = (origin.to_f64(), increment.to_f64());
        for (index, sample) in output[first..first + count].iter_mut().enumerate() {
            let phase = origin + increment * index as f64;
            sample[0] = match definition.shape() {
                Waveform::Sine => (TAU * phase).sin(),
                Waveform::Parabolic => oscillator::sample_at_phase(Waveform::Parabolic, phase, 0.0),
                Waveform::Square if rising => 1.0,
                Waveform::Square => -1.0,
                Waveform::Triangle if rising => 2.0 * phase - 1.0,
                Waveform::Triangle => 1.0 - 2.0 * phase,
            }
            .clamp(-1.0, 1.0);
        }
        first += count;
        if first < output.len() {
            phase = wrapped_sum(phase, wrapped_product(step, (count as i64).into())?)?;
        }
    }
    Ok(())
}

fn wrapped_sum(left: Rational, right: Rational) -> Result<Rational, Error> {
    wrap(
        i128::from(left.numerator()) * i128::from(right.denominator())
            + i128::from(right.numerator()) * i128::from(left.denominator()),
        i128::from(left.denominator()) * i128::from(right.denominator()),
    )
}

fn wrapped_product(left: Rational, right: Rational) -> Result<Rational, Error> {
    wrap(
        i128::from(left.numerator()) * i128::from(right.numerator()),
        i128::from(left.denominator()) * i128::from(right.denominator()),
    )
}

fn wrap(numerator: i128, denominator: i128) -> Result<Rational, Error> {
    let remainder = numerator.rem_euclid(denominator);
    let (mut common, mut tail) = (denominator, remainder);
    while tail != 0 {
        (common, tail) = (tail, common % tail);
    }
    Rational::new(
        i64::try_from(remainder / common).map_err(|_| Error::ArithmeticRange)?,
        i64::try_from(denominator / common).map_err(|_| Error::ArithmeticRange)?,
    )
}

fn frame_count(duration: Rational, rate: i64, frames: usize) -> Result<usize, Error> {
    if duration <= 0.into() {
        return Ok(0);
    }
    let limit = i64::try_from(frames).map_err(|_| Error::ArithmeticRange)?;
    if duration >= Rational::new(limit, rate)? {
        return Ok(frames);
    }
    let count = duration.checked_mul(rate.into())?.ceil();
    Ok(usize::try_from(count).unwrap_or(usize::MAX).min(frames))
}

fn activation(definition: &Lfo, age: Rational) -> Result<f64, Error> {
    if age < definition.delay() {
        return Ok(0.0);
    }
    let elapsed = age.checked_sub(definition.delay())?;
    if elapsed >= definition.fade_in() {
        return Ok(1.0);
    }
    Ok(elapsed.checked_div(definition.fade_in())?.to_f64())
}

fn values(count: usize) -> Result<Vec<[f64; 2]>, Error> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("LFO block frames"))?;
    values.resize(count, [0.0; 2]);
    Ok(values)
}
