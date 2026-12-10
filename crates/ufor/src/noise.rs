//! Portable scalar noise references. Hosts own voice processing and buffers.

use crate::error::Error;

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
