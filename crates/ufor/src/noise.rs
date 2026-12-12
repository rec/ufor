//! Portable scalar noise references. Hosts own voice processing and buffers.

use crate::error::Error;
use crate::synth::{NoiseKind, NoiseSettings};
use std::f64::consts::PI;

const WHITE_SCALE: i64 = 1 << 52;
const PINK_LAYERS: u32 = 16;

/// Return one noise-v1 word at a zero-based voice sample index.
pub fn white_word(key: u64, index: u64) -> u64 {
    let value = key.wrapping_add(index.wrapping_add(1).wrapping_mul(0x9e3779b97f4a7c15));
    let value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

/// Return the existing white-noise sample in [-1, 1).
pub fn white_sample(key: u64, index: u64) -> f64 {
    numerator(white_word(key, index)) as f64 / WHITE_SCALE as f64
}

/// Return a pink-noise sample without advancing any stream state.
pub fn pink_sample(key: u64, index: u64) -> f64 {
    let total: i64 = (0..PINK_LAYERS)
        .map(|layer| {
            let layer_key = white_word(!key, u64::from(layer));
            numerator(white_word(layer_key, index >> layer))
        })
        .sum();
    total as f64 / (i64::from(PINK_LAYERS) * WHITE_SCALE) as f64
}

/// Advance the brown-noise integrator by one sample.
pub fn brown_sample(key: u64, index: u64, previous: f64, sample_rate: f64) -> Result<f64, Error> {
    if !sample_rate.is_finite()
        || sample_rate <= 0.0
        || !(-1.0..=1.0).contains(&previous)
        || (index == 0 && previous != 0.0)
    {
        return Err(Error::ArithmeticRange);
    }
    let weight = 64.0 / (64.0 + sample_rate);
    Ok((1.0 - weight) * previous + weight * white_sample(key, index))
}

fn numerator(word: u64) -> i64 {
    (word >> 11) as i64 - WHITE_SCALE
}

/// Rate-dependent source constants, shared by every voice of one template.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    kind: NoiseKind,
    rate: f64,
    constants: [f64; 12],
}

impl Source {
    pub fn new(kind: NoiseKind, rate: f64) -> Result<Self, Error> {
        use NoiseSettings::*;
        kind.validate()?;
        if !rate.is_finite() || rate <= 0.0 {
            return Err(Error::ArithmeticRange);
        }
        let mut constants = [0.0; 12];
        if let NoiseKind::Configured(settings) = kind {
            match settings {
                Colored { .. } => {
                    for (i, c) in constants.iter_mut().enumerate() {
                        let g = (PI / (4_u32 << i) as f64).tan();
                        *c = g / (1.0 + g);
                    }
                }
                BandLimited { low_hz, high_hz } => {
                    if high_hz >= rate / 2.0 {
                        return Err(Error::ArithmeticRange);
                    }
                    constants[0] = (PI * low_hz / rate).tan();
                    constants[1] = (PI * high_hz / rate).tan();
                }
                Velvet { density_hz }
                | Pitched {
                    frequency_hz: density_hz,
                } => {
                    let maximum = if matches!(settings, Pitched { .. }) {
                        rate / 2.0
                    } else {
                        rate
                    };
                    if !(rate / 4294967296.0..=maximum).contains(&density_hz) {
                        return Err(Error::ArithmeticRange);
                    }
                    constants[0] = (rate / density_hz + 0.5).floor();
                }
                Dust { density_hz }
                | Stepped {
                    rate_hz: density_hz,
                }
                | Interpolated {
                    rate_hz: density_hz,
                } if density_hz > rate => return Err(Error::ArithmeticRange),
                _ => {}
            }
        }
        Ok(Self {
            kind,
            rate,
            constants,
        })
    }

    pub fn memory_size(&self) -> usize {
        use NoiseSettings::*;
        match self.kind {
            NoiseKind::Brown => 1,
            NoiseKind::Configured(settings) => match settings {
                Colored { .. } => 12,
                BandLimited { .. } => 8,
                Stepped { .. } | Interpolated { .. } => 3,
                Crackle { .. } => 2,
                Lfsr { .. } | Pitched { .. } => 1,
                _ => 0,
            },
            _ => 0,
        }
    }

    /// State begins at zero and belongs to a single voice. Value is the
    /// resolved noise parameter for this frame, or None for the authored value.
    pub fn sample(
        &self,
        key: u64,
        index: u64,
        state: &mut [f64; 12],
        value: Option<f64>,
    ) -> Result<f64, Error> {
        use NoiseKind::*;
        use NoiseSettings::*;
        let rate = self.rate;
        if let Some(v) = value {
            let valid = match self.kind {
                Configured(Colored { .. }) => (-6.0..=6.0).contains(&v),
                Configured(Pitched { .. }) => v > 0.0 && v <= rate / 2.0,
                Configured(Dust { .. } | Stepped { .. } | Interpolated { .. }) => {
                    v > 0.0 && v <= rate
                }
                _ => false,
            };
            if !valid {
                return Err(Error::ArithmeticRange);
            }
        }
        let settings = match self.kind {
            White => return Ok(white_sample(key, index)),
            Pink => return Ok(pink_sample(key, index)),
            Brown => {
                state[0] = brown_sample(key, index, state[0], rate)?;
                return Ok(state[0]);
            }
            Blue | Violet => {
                let draw = if self.kind == Blue {
                    pink_sample
                } else {
                    white_sample
                };
                return Ok((draw(key, index) - draw(key, index.wrapping_sub(1))) * 0.5);
            }
            Binary => return Ok(sign(key, index)),
            Gaussian => {
                let radius = (-2.0 * ((1.0 - white_sample(key, index)) * 0.5).ln()).sqrt();
                return Ok(radius * (PI * white_sample(!key, index)).cos() / 4.0);
            }
            Configured(settings) => settings,
        };
        Ok(match settings {
            Dust { density_hz } => {
                let draw = (white_word(!key, index) >> 11) as f64 / 9007199254740992.0;
                if draw < value.unwrap_or(density_hz) / rate {
                    white_sample(key, index)
                } else {
                    0.0
                }
            }
            Velvet { .. } => {
                let size = self.constants[0] as u64;
                let cell = index / size;
                if index % size == white_word(key, cell) % size {
                    sign(!key, cell)
                } else {
                    0.0
                }
            }
            Stepped { rate_hz } | Interpolated { rate_hz } => {
                if index == 0 {
                    state[1] = white_sample(key, 0);
                    state[2] = white_sample(!key, 0);
                }
                let mut out = state[1];
                if matches!(settings, Interpolated { .. }) {
                    out += (state[2] - out) * (state[0] / rate);
                }
                state[0] += value.unwrap_or(rate_hz);
                if state[0] >= rate {
                    state[0] -= rate;
                    state[1] = state[2];
                    state[2] = white_sample(key, index.wrapping_add(1));
                }
                out
            }
            Lfsr { bits } => {
                let register = if index == 0 {
                    1 + white_word(key, 0) % ((1_u64 << bits) - 1)
                } else {
                    state[0] as u64
                };
                let mask = match bits {
                    7 => 0x60,
                    15 => 0x6000,
                    _ => 0x420000,
                };
                let bit = register & 1;
                state[0] = ((register >> 1) ^ (bit * mask)) as f64;
                if bit == 1 { 1.0 } else { -1.0 }
            }
            Crackle { chaos } => {
                if index == 0 {
                    state[0] = 0.3 + 0.25 * white_sample(key, 0);
                }
                let x = (chaos * state[0] - state[1] - 0.05).abs();
                state[1] = state[0];
                state[0] = x;
                x - state[1]
            }
            Pitched { frequency_hz } => {
                let length = self.constants[0] as u64;
                let position = state[0] / rate * length as f64;
                let left = position as u64;
                let a = white_sample(key, left % length);
                let b = white_sample(key, (left + 1) % length);
                state[0] += value.unwrap_or(frequency_hz);
                if state[0] >= rate {
                    state[0] -= rate;
                }
                a + (b - a) * (position - left as f64)
            }
            Colored {
                slope_db_per_octave,
            } => {
                let gain = 10.0_f64.powf(value.unwrap_or(slope_db_per_octave) / 20.0);
                let mut x = white_sample(key, index);
                for (s, c) in state.iter_mut().zip(self.constants) {
                    let delta = c * (x - *s);
                    let low = *s + delta;
                    *s = low + delta;
                    x = (x + (gain - 1.0) * (x - low)) / gain.max(1.0);
                }
                x
            }
            BandLimited { .. } => {
                let mut x = white_sample(key, index);
                for band in 0..2 {
                    let g = self.constants[band];
                    for (stage, k) in [0.7653668647301796, 1.8477590650225735].iter().enumerate() {
                        let i = band * 4 + stage * 2;
                        let high = (x - (k + g) * state[i] - state[i + 1]) / (1.0 + g * (k + g));
                        let mid = state[i] + g * high;
                        let low = state[i + 1] + g * mid;
                        state[i] = mid + g * high;
                        state[i + 1] = low + g * mid;
                        x = if band == 0 { high } else { low };
                    }
                }
                x
            }
        })
    }
}

fn sign(key: u64, index: u64) -> f64 {
    if white_word(key, index) >> 63 == 1 {
        1.0
    } else {
        -1.0
    }
}
