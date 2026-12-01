//! Linear delay taps and bounded fixed-tap crossfades.

use crate::error::Error;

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
