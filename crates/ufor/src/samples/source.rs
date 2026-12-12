//! Authored generated signals and resolved sampler source identity.

use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Deserializer, Serialize, de};

/// Periodic sampler waveforms with a positive fundamental.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BandLimitedWaveform {
    Triangle,
    Square,
    Saw,
}

/// Bounded, zero-mean white noise distributions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseDistribution {
    Uniform,
    SumOfFourUniforms,
}

/// A continuous source whose voice lifetime follows note release.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum GeneratedSource {
    Wavetable {
        #[serde(deserialize_with = "cycles")]
        cycles: Vec<Identifier>,
        #[serde(default, deserialize_with = "phase")]
        phase_cycles: f64,
        #[serde(default, deserialize_with = "normalized")]
        scan: f64,
    },
    Granular {
        slice: Identifier,
        #[serde(default, deserialize_with = "normalized")]
        position: f64,
        #[serde(default, deserialize_with = "normalized")]
        freeze: f64,
        #[serde(default = "duration", deserialize_with = "grain_duration")]
        duration_seconds: f64,
        #[serde(default = "density", deserialize_with = "grain_density")]
        density_hz: f64,
    },
    Partials {
        #[serde(deserialize_with = "frame_rate")]
        frame_rate_hz: i64,
        #[serde(deserialize_with = "partials")]
        partials: Vec<Partial>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        residual_slice: Option<Identifier>,
    },
    Sine {
        #[serde(deserialize_with = "phase")]
        phase_cycles: f64,
    },
    /// Harmonic limits depend on the resolved pitch and output sample rate.
    BandLimited {
        waveform: BandLimitedWaveform,
        #[serde(deserialize_with = "phase")]
        phase_cycles: f64,
    },
    Silence {},
    Noise {
        distribution: NoiseDistribution,
        #[serde(deserialize_with = "noise_peak")]
        peak: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stereo: bool,
    },
    Unison {
        waveform: UnisonWaveform,
        #[serde(deserialize_with = "phase")]
        phase_cycles: f64,
        #[serde(deserialize_with = "unison_voices")]
        voices: Vec<UnisonVoice>,
    },
    OscillatorPair {
        waveform: UnisonWaveform,
        #[serde(deserialize_with = "phase")]
        phase_cycles: f64,
        mode: OscillatorPairMode,
        #[serde(deserialize_with = "detune")]
        modulator_detune_cents: f64,
        #[serde(deserialize_with = "oscillator_pair_depth")]
        depth: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stereo: bool,
    },
}

/// A waveform shared by the components of a multi-oscillator source.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnisonWaveform {
    Sine,
    Triangle,
    Square,
    Saw,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OscillatorPairMode {
    Ring,
    Frequency,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnisonVoice {
    #[serde(deserialize_with = "detune")]
    pub detune_cents: f64,
    #[serde(deserialize_with = "unison_gain")]
    pub left_gain: f64,
    #[serde(deserialize_with = "unison_gain")]
    pub right_gain: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Partial {
    pub frequency_hz: f64,
    #[serde(default, deserialize_with = "phase")]
    pub phase_cycles: f64,
    pub gain: f64,
    pub amplitude: Vec<AmplitudePoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AmplitudePoint {
    pub frame: i64,
    pub value: f64,
}

impl GeneratedSource {
    pub fn source_slices(&self) -> &[Identifier] {
        match self {
            Self::Wavetable { cycles, .. } => cycles,
            Self::Granular { slice, .. } => std::slice::from_ref(slice),
            Self::Partials { residual_slice, .. } => residual_slice.as_slice(),
            _ => &[],
        }
    }

    pub(super) fn records(&self) -> usize {
        self.source_slices().len()
            + match self {
                Self::Partials { partials, .. } => partials
                    .iter()
                    .map(|p| 1 + p.amplitude.len())
                    .sum::<usize>(),
                _ => 0,
            }
    }

    pub fn parameter_default(&self, name: &str, field: &str) -> Option<f64> {
        match (self, name, field) {
            (Self::Wavetable { scan, .. }, "wavetable", "scan") => Some(*scan),
            (
                Self::Granular {
                    position,
                    freeze,
                    duration_seconds,
                    density_hz,
                    ..
                },
                "granular",
                field,
            ) => match field {
                "position" => Some(*position),
                "freeze" => Some(*freeze),
                "duration_seconds" => Some(*duration_seconds),
                "density_hz" => Some(*density_hz),
                _ => None,
            },
            _ => None,
        }
    }

    /// Generated input labels in channel order.
    pub fn input_channels(&self) -> &'static [&'static str] {
        match self {
            Self::Noise { stereo: true, .. }
            | Self::OscillatorPair { stereo: true, .. }
            | Self::Unison { .. } => &["left", "right"],
            _ => &["mono"],
        }
    }

    pub(crate) fn phase_cycles(&self) -> Option<f64> {
        match self {
            Self::Sine { phase_cycles }
            | Self::Wavetable { phase_cycles, .. }
            | Self::BandLimited { phase_cycles, .. }
            | Self::Unison { phase_cycles, .. }
            | Self::OscillatorPair { phase_cycles, .. } => Some(*phase_cycles),
            Self::Silence {}
            | Self::Noise { .. }
            | Self::Granular { .. }
            | Self::Partials { .. } => None,
        }
    }
}

/// Prepared file coordinates or a generated source, before any audio work.
#[derive(Clone, Debug, PartialEq)]
pub enum PreparedSource {
    File {
        slice: Identifier,
        asset: Identifier,
        slice_start: i64,
        alignment_frames: i64,
    },
    Generated(GeneratedSource),
}

#[derive(Deserialize)]
pub(super) struct SlotSource {
    #[serde(default, deserialize_with = "present")]
    slice: Option<Identifier>,
    #[serde(default, rename = "source", deserialize_with = "present")]
    pub(super) generated: Option<GeneratedSource>,
}

impl SlotSource {
    pub(super) fn file_slice(&self) -> Result<Option<&Identifier>, Error> {
        match (&self.slice, &self.generated) {
            (Some(slice), None) => Ok(Some(slice)),
            (None, Some(_)) => Ok(None),
            _ => Err(Error::Invalid(
                "Sampler slot requires either a file slice or a generated source".into(),
            )),
        }
    }
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn phase<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    if (0.0..1.0).contains(&value) {
        Ok(value)
    } else {
        Err(de::Error::custom(
            "Generated phase_cycles must be in [0, 1)",
        ))
    }
}

fn cycles<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Identifier>, D::Error> {
    let values = Vec::deserialize(d)?;
    if !(1..=256).contains(&values.len()) {
        return Err(de::Error::custom("wavetable requires 1 to 256 cycles"));
    }
    Ok(values)
}

fn partials<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Partial>, D::Error> {
    let values = Vec::<Partial>::deserialize(d)?;
    if !(1..=256).contains(&values.len()) {
        return Err(de::Error::custom("expected 1 to 256 partials"));
    }
    for p in &values {
        if !p.frequency_hz.is_finite()
            || p.frequency_hz <= 0.0
            || !p.gain.is_finite()
            || p.amplitude.first().map(|v| v.frame) != Some(0)
            || p.amplitude.windows(2).any(|w| w[0].frame >= w[1].frame)
            || p.amplitude
                .iter()
                .any(|v| !v.value.is_finite() || v.value < 0.0)
        {
            return Err(de::Error::custom("invalid partial or amplitude track"));
        }
    }
    Ok(values)
}

fn frame_rate<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let rate = i64::deserialize(d)?;
    if rate <= 0 {
        return Err(de::Error::custom("expected a positive frame rate"));
    }
    Ok(rate)
}

fn duration() -> f64 {
    0.1
}
fn density() -> f64 {
    20.0
}

fn normalized<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    bounded(d, 0.0, 1.0)
}
fn grain_duration<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    bounded(d, 0.001, 2.0)
}
fn grain_density<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    bounded(d, 0.1, 1000.0)
}
fn bounded<'de, D: Deserializer<'de>>(d: D, low: f64, high: f64) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    if !(low..=high).contains(&value) {
        return Err(de::Error::custom(
            "sampler source control outside its domain",
        ));
    }
    Ok(value)
}

fn noise_peak<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    if value > 0.0 && value <= 1.0 {
        Ok(value)
    } else {
        Err(de::Error::custom("Generated noise peak must be in (0, 1]"))
    }
}

fn unison_voices<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<UnisonVoice>, D::Error> {
    let voices = Vec::deserialize(d)?;
    if (2..=9).contains(&voices.len()) {
        Ok(voices)
    } else {
        Err(de::Error::custom("Unison requires two through nine voices"))
    }
}

fn detune<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let cents = f64::deserialize(d)?;
    if (-12000.0..=12000.0).contains(&cents) {
        Ok(cents)
    } else {
        Err(de::Error::custom(
            "Oscillator detune must be in [-12000, 12000] cents",
        ))
    }
}

fn oscillator_pair_depth<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let depth = f64::deserialize(d)?;
    if (0.0..=100.0).contains(&depth) {
        Ok(depth)
    } else {
        Err(de::Error::custom(
            "Oscillator pair depth must be in [0, 100]",
        ))
    }
}

fn unison_gain<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let gain = f64::deserialize(d)?;
    if (-1.0..=1.0).contains(&gain) {
        Ok(gain)
    } else {
        Err(de::Error::custom("Unison gain must be in [-1, 1]"))
    }
}
