//! Linear delay taps and bounded fixed-tap crossfades.

use crate::{envelfo::Waveform, error::Error, oscillator::sample_at_phase};

/// Resolve the moving read distance for one channel. The host checks this
/// distance against the prepared ring capacity before reading it.
#[inline]
pub fn modulated_frames(
    waveform: Waveform,
    phase: f64,
    channel_offset: f64,
    base_seconds: f64,
    depth_seconds: f64,
    sample_rate: f64,
) -> Result<f64, Error> {
    if !(0.0..1.0).contains(&phase)
        || !(0.0..=1.0).contains(&channel_offset)
        || !base_seconds.is_finite()
        || !depth_seconds.is_finite()
        || depth_seconds < 0.0
        || base_seconds <= depth_seconds
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let phase = (phase + channel_offset) % 1.0;
    let lfo = sample_at_phase(waveform, phase, 0.5);
    let frames = (base_seconds + depth_seconds * lfo) * sample_rate;
    if !frames.is_finite() {
        return Err(Error::ArithmeticRange);
    }
    Ok(frames.max(1.0))
}

/// Advance the common modulation clock after the current frame has been read.
#[inline]
pub fn advance_phase(phase: f64, rate_hz: f64, sample_rate: f64) -> Result<f64, Error> {
    if !(0.0..1.0).contains(&phase)
        || !rate_hz.is_finite()
        || rate_hz < 0.0
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let next = phase + rate_hz / sample_rate;
    if !next.is_finite() {
        return Err(Error::ArithmeticRange);
    }
    Ok(next % 1.0)
}

/// A fractional read in a ring whose write cursor indexes the current frame.
#[derive(Clone, Copy, Debug)]
pub struct LinearTap {
    newer: usize,
    older: usize,
    fraction: f64,
}

impl LinearTap {
    /// Resolve a delay in frames against a prepared ring. Zero is available
    /// when the host has already written the current input, as in predelay.
    #[inline]
    pub fn new(write: usize, capacity: usize, delay: f64) -> Result<Self, Error> {
        if write >= capacity || !delay.is_finite() || delay < 0.0 || delay > capacity as f64 {
            return Err(Error::ArithmeticRange);
        }
        let whole = delay.floor() as usize;
        if whole > capacity {
            return Err(Error::ArithmeticRange);
        }
        let newer = if write >= whole {
            write - whole
        } else {
            capacity - (whole - write)
        };
        let older = if newer == 0 { capacity - 1 } else { newer - 1 };
        Ok(Self {
            newer,
            older,
            fraction: delay - whole as f64,
        })
    }

    /// Interpolate between two samples supplied by the host ring.
    #[inline]
    pub fn read(self, mut sample: impl FnMut(usize) -> f64) -> f64 {
        (1.0 - self.fraction) * sample(self.newer) + self.fraction * sample(self.older)
    }
}

/// One prepared read head. The destination head uses the gain left over from
/// retiring heads, which each decay linearly over their own remaining frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadHead {
    pub delay: f64,
    pub gain: f64,
    pub step: f64,
    pub remaining: usize,
    pub active: bool,
}

/// Set the destination for this frame and refresh its residual gain. The
/// caller validates the ring's delay bounds and provides the prepared heads.
#[inline]
pub fn retime(
    heads: &mut [ReadHead],
    current: &mut usize,
    delay: f64,
    fade_frames: usize,
) -> Result<(), Error> {
    if *current >= heads.len()
        || !heads[*current].active
        || fade_frames == 0
        || !delay.is_finite()
        || delay < 0.0
    {
        return Err(Error::ArithmeticRange);
    }
    let gain = (1.0
        - heads
            .iter()
            .enumerate()
            .filter(|(index, head)| head.active && *index != *current)
            .map(|(_, head)| head.gain)
            .sum::<f64>())
    .max(0.0);
    if heads[*current].delay == delay {
        heads[*current].gain = gain;
        return Ok(());
    }
    let destination = heads
        .iter()
        .position(|head| !head.active)
        .ok_or(Error::ArithmeticRange)?;
    let previous = &mut heads[*current];
    previous.gain = gain;
    previous.remaining = fade_frames;
    previous.step = gain / fade_frames as f64;
    heads[destination] = ReadHead {
        delay,
        active: true,
        ..ReadHead::default()
    };
    *current = destination;
    Ok(())
}

/// Advance retiring heads after their contributions have been read.
#[inline]
pub fn advance_heads(heads: &mut [ReadHead], current: usize) {
    for (index, head) in heads.iter_mut().enumerate() {
        if !head.active || index == current {
            continue;
        }
        head.remaining = head.remaining.saturating_sub(1);
        if head.remaining == 0 {
            head.active = false;
            head.gain = 0.0;
        } else {
            head.gain = (head.gain - head.step).max(0.0);
        }
    }
}
