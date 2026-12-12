//! Portable effect processors and their modulation targets.
pub mod actions;
pub mod bitcrusher;
pub mod compressor;
pub mod delay;
pub mod dynamics;
pub mod frequency_shifter;
pub mod granular;
pub mod highpass;
pub mod mix;
pub mod modal;
pub mod peak;
pub mod phaser;
pub mod resonant_delay;
pub mod reverb;
pub mod smoothing;
pub mod state_variable;
pub mod topology;
pub mod waveshaper;

use crate::envelfo::Waveform;
use crate::error::Error;
use crate::identifier::Identifier;
use crate::modulation::{Parameter, Unit};
use crate::quantity;
use crate::samples::processing::{EqualizerBand, ResonantFilter};
use crate::time::deserialize_frame;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

pub const SPECTRAL_FREEZE_WINDOW_FRAMES: usize = 1024;
pub const SPECTRAL_FREEZE_HOP_FRAMES: usize = 256;
pub const SPECTRAL_BLUR_PHASE_FLOOR_RATIO: f64 = 1.0 / (1_u64 << 40) as f64;
pub const SPECTRAL_DELAY_MAGNITUDE_FLOOR: f64 = 1e-12;
pub const SPECTRAL_MORPH_PHASE_FLOOR: f64 = 1e-12;

/// A checked declaration for the supported effect processor families.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Definition", into = "Definition")]
pub struct Processor(Definition);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetFacts {
    pub unit: Unit,
    pub default_value: f64,
    domain: Domain,
}

impl Processor {
    /// Frequency multiplier applied only to held spectral frames.
    pub fn held_pitch_ratio(&self) -> Option<f64> {
        match &self.0 {
            Definition::SpectralFreeze {
                octave_up,
                transpose_cents,
                ..
            } => Some(if *octave_up {
                2.0
            } else {
                (transpose_cents.unwrap_or_default() / 1200.0).exp2()
            }),
            _ => None,
        }
    }

    pub fn modal_bank(&self) -> Option<&modal::ModalBank> {
        match &self.0 {
            Definition::ModalBank { bank, .. } => Some(bank),
            _ => None,
        }
    }

    pub fn name(&self) -> &Identifier {
        match &self.0 {
            Definition::Gain { name, .. }
            | Definition::Multiply { name, .. }
            | Definition::FrequencyShifter { name, .. }
            | Definition::Filter { name, .. }
            | Definition::Equalizer { name, .. }
            | Definition::Gate { name, .. }
            | Definition::Expander { name, .. }
            | Definition::Compressor { name, .. }
            | Definition::Follower { name, .. }
            | Definition::PitchTracker { name, .. }
            | Definition::Limiter { name, .. }
            | Definition::TransientShaper { name, .. }
            | Definition::DynamicEq { name, .. }
            | Definition::MultibandCompressor { name, .. }
            | Definition::Reverb { name, .. }
            | Definition::PlateReverb { name, .. }
            | Definition::TapDelay { name, .. }
            | Definition::MatrixDelay { name, .. }
            | Definition::ResonantDelay { name, .. }
            | Definition::ModalBank { name, .. }
            | Definition::ModulatedDelay { name, .. }
            | Definition::Waveshaper { name, .. }
            | Definition::Rectifier { name, .. }
            | Definition::Lofi { name, .. }
            | Definition::AutoPan { name, .. }
            | Definition::PeakFollowerLimiter { name, .. }
            | Definition::OversampledGate { name, .. }
            | Definition::OversampledCompressor { name, .. }
            | Definition::HysteresisDistortion { name, .. }
            | Definition::SympatheticStrings { name, .. }
            | Definition::OctaveDivider { name, .. }
            | Definition::Bitcrusher { name, .. }
            | Definition::Phaser { name, .. }
            | Definition::Highpass { name, .. }
            | Definition::Mixer { name, .. }
            | Definition::Crossfader { name, .. }
            | Definition::Matrix { name, .. }
            | Definition::Convolution { name, .. }
            | Definition::CapturedBuffer { name, .. }
            | Definition::SpectralFreeze { name, .. }
            | Definition::SpectralBlur { name, .. }
            | Definition::ClickReducer { name, .. }
            | Definition::SpectralDenoiser { name, .. }
            | Definition::SpectralMorph { name, .. }
            | Definition::SpectralDelay { name, .. }
            | Definition::Looper { name, .. }
            | Definition::Granulator { name, .. } => name,
        }
    }

    pub fn resolve_target(&self, field: &str) -> Option<TargetFacts> {
        let (unit, default_value, domain) = match &self.0 {
            Definition::ModalBank { bank, .. } => return bank.resolve_target(field),
            Definition::Gain { gain_db, .. } if field == "gain_db" => {
                (Unit::Db, *gain_db, Domain::Finite)
            }
            Definition::FrequencyShifter { shift_hz, .. } if field == "shift_hz" => {
                (Unit::HzOffset, *shift_hz, Domain::Closed(-2000.0, 2000.0))
            }
            Definition::Gain { mix, .. }
            | Definition::Multiply { mix, .. }
            | Definition::FrequencyShifter { mix, .. }
            | Definition::Filter { mix, .. }
            | Definition::Equalizer { mix, .. }
            | Definition::Gate { mix, .. }
            | Definition::Expander { mix, .. }
            | Definition::Compressor { mix, .. }
            | Definition::Limiter { mix, .. }
            | Definition::TransientShaper { mix, .. }
            | Definition::DynamicEq { mix, .. }
            | Definition::Reverb { mix, .. }
            | Definition::PlateReverb { mix, .. }
            | Definition::TapDelay { mix, .. }
            | Definition::MatrixDelay { mix, .. }
            | Definition::ResonantDelay { mix, .. }
            | Definition::ModulatedDelay { mix, .. }
            | Definition::Waveshaper { mix, .. }
            | Definition::Rectifier { mix, .. }
            | Definition::Lofi { mix, .. }
            | Definition::AutoPan { mix, .. }
            | Definition::PeakFollowerLimiter { mix, .. }
            | Definition::OversampledGate { mix, .. }
            | Definition::OversampledCompressor { mix, .. }
            | Definition::HysteresisDistortion { mix, .. }
            | Definition::SympatheticStrings { mix, .. }
            | Definition::OctaveDivider { mix, .. }
            | Definition::Bitcrusher { mix, .. }
            | Definition::Phaser { mix, .. }
            | Definition::Highpass { mix, .. }
            | Definition::CapturedBuffer { mix, .. }
            | Definition::SpectralFreeze { mix, .. }
            | Definition::SpectralBlur { mix, .. }
            | Definition::ClickReducer { mix, .. }
            | Definition::SpectralDenoiser { mix, .. }
            | Definition::SpectralMorph { mix, .. }
            | Definition::SpectralDelay { mix, .. }
            | Definition::Looper { mix, .. }
            | Definition::Granulator { mix, .. }
                if field == "mix" =>
            {
                (Unit::Ratio, *mix, Domain::Closed(0.0, 1.0))
            }
            Definition::SpectralMorph { morph, .. } if field == "morph" => {
                (Unit::Ratio, *morph, Domain::Closed(0.0, 1.0))
            }
            Definition::Equalizer { bands, .. } => {
                let (name, field) = field.rsplit_once('-')?;
                let band = bands.iter().find(|b| b.name().as_str() == name)?;
                match field {
                    "frequency_hz" => (Unit::Hz, band.frequency_hz(), Domain::Positive),
                    "gain_db" => (Unit::Db, band.gain_db(), Domain::Finite),
                    "resonance" => (Unit::Ratio, band.resonance()?, Domain::Positive),
                    "bandwidth_octaves" => {
                        (Unit::Ratio, band.bandwidth_octaves()?, Domain::Positive)
                    }
                    _ => return None,
                }
            }
            Definition::Filter { filters, .. } => {
                let (name, field) = field.rsplit_once('-')?;
                let filter = filters.iter().find(|f| f.name().as_str() == name)?;
                match field {
                    "cutoff_hz" => (Unit::Hz, filter.cutoff_hz(), Domain::Positive),
                    "q" => (Unit::Ratio, filter.q(), Domain::Positive),
                    _ => return None,
                }
            }
            Definition::Gate { threshold_db, .. }
            | Definition::Expander { threshold_db, .. }
            | Definition::Compressor { threshold_db, .. }
            | Definition::DynamicEq { threshold_db, .. }
                if field == "threshold_db" =>
            {
                (Unit::Db, *threshold_db, Domain::Finite)
            }
            Definition::Gate { attack_seconds, .. }
            | Definition::Expander { attack_seconds, .. }
            | Definition::Compressor { attack_seconds, .. }
            | Definition::Follower { attack_seconds, .. }
            | Definition::DynamicEq { attack_seconds, .. }
                if field == "attack_seconds" =>
            {
                (Unit::Seconds, *attack_seconds, Domain::AtLeast(0.0))
            }
            Definition::Gate {
                release_seconds, ..
            }
            | Definition::Expander {
                release_seconds, ..
            }
            | Definition::Compressor {
                release_seconds, ..
            }
            | Definition::Follower {
                release_seconds, ..
            }
            | Definition::Limiter {
                release_seconds, ..
            }
            | Definition::DynamicEq {
                release_seconds, ..
            } if field == "release_seconds" => {
                (Unit::Seconds, *release_seconds, Domain::AtLeast(0.0))
            }
            Definition::Expander { ratio, .. }
            | Definition::Compressor { ratio, .. }
            | Definition::DynamicEq { ratio, .. }
                if field == "ratio" =>
            {
                (Unit::Ratio, *ratio, Domain::AtLeast(1.0))
            }
            Definition::Gate { hysteresis_db, .. } if field == "hysteresis_db" => {
                (Unit::Db, *hysteresis_db, Domain::AtLeast(0.0))
            }
            Definition::Gate { hold_seconds, .. } if field == "hold_seconds" => {
                (Unit::Seconds, *hold_seconds, Domain::AtLeast(0.0))
            }
            Definition::Compressor { knee_db, .. } | Definition::DynamicEq { knee_db, .. }
                if field == "knee_db" =>
            {
                (Unit::Db, *knee_db, Domain::AtLeast(0.0))
            }
            Definition::Compressor { makeup_db, .. } if field == "makeup_db" => {
                (Unit::Db, *makeup_db, Domain::Finite)
            }
            Definition::Limiter { ceiling_db, .. } if field == "ceiling_db" => {
                (Unit::Db, *ceiling_db, Domain::AtMost(0.0))
            }
            Definition::TransientShaper { attack_gain_db, .. } if field == "attack_gain_db" => {
                (Unit::Db, *attack_gain_db, Domain::Closed(-24.0, 24.0))
            }
            Definition::TransientShaper {
                sustain_gain_db, ..
            } if field == "sustain_gain_db" => {
                (Unit::Db, *sustain_gain_db, Domain::Closed(-24.0, 24.0))
            }
            Definition::DynamicEq { center_hz, .. } if field == "center_hz" => {
                (Unit::Hz, *center_hz, Domain::Positive)
            }
            Definition::DynamicEq { q, .. } if field == "q" => (Unit::Ratio, *q, Domain::Positive),
            Definition::DynamicEq { maximum_cut_db, .. } if field == "maximum_cut_db" => {
                (Unit::Db, *maximum_cut_db, Domain::AtLeast(0.0))
            }
            Definition::MultibandCompressor { low, mid, high, .. } => {
                let (band, control) = field.split_once('-')?;
                let band = match band {
                    "low" => low,
                    "mid" => mid,
                    "high" => high,
                    _ => return None,
                };
                band.target(control)?
            }
            Definition::Reverb {
                predelay_seconds,
                maximum_predelay_seconds,
                decay_seconds,
                damping_hz,
                ..
            } => match field {
                "predelay_seconds" => (
                    Unit::Seconds,
                    *predelay_seconds,
                    Domain::Closed(0.0, *maximum_predelay_seconds),
                ),
                "decay_seconds" => (Unit::Seconds, *decay_seconds, Domain::Positive),
                "damping_hz" => (Unit::Hz, *damping_hz, Domain::Positive),
                _ => return None,
            },
            Definition::TapDelay {
                delay_seconds,
                maximum_delay_seconds,
                feedback,
                damping_hz,
                ..
            }
            | Definition::MatrixDelay {
                delay_seconds,
                maximum_delay_seconds,
                feedback,
                damping_hz,
                ..
            } => match field {
                "delay_seconds" => (
                    Unit::Seconds,
                    *delay_seconds,
                    Domain::OpenClosed(0.0, *maximum_delay_seconds),
                ),
                "feedback" => (Unit::Ratio, *feedback, Domain::Feedback),
                "damping_hz" => (Unit::Hz, (*damping_hz)?, Domain::Positive),
                _ => return None,
            },
            Definition::ResonantDelay { decay_seconds, .. } if field == "decay_seconds" => {
                (Unit::Seconds, *decay_seconds, Domain::Positive)
            }
            Definition::ModulatedDelay {
                base_delay_seconds,
                depth_seconds,
                maximum_delay_seconds,
                rate_hz,
                feedback,
                ..
            } => match field {
                "base_delay_seconds" => (
                    Unit::Seconds,
                    *base_delay_seconds,
                    Domain::OpenClosed(*depth_seconds, maximum_delay_seconds - depth_seconds),
                ),
                "depth_seconds" => (
                    Unit::Seconds,
                    *depth_seconds,
                    Domain::DelayDepth {
                        base: *base_delay_seconds,
                        maximum: *maximum_delay_seconds,
                    },
                ),
                "rate_hz" => (Unit::Hz, *rate_hz, Domain::AtLeast(0.0)),
                "feedback" => (Unit::Ratio, *feedback, Domain::Feedback),
                _ => return None,
            },
            Definition::Waveshaper {
                drive,
                bias,
                output_gain_db,
                ..
            } => match field {
                "drive" => (Unit::Ratio, *drive, Domain::Positive),
                "bias" => (Unit::Ratio, *bias, Domain::Finite),
                "output_gain_db" => (Unit::Db, *output_gain_db, Domain::Finite),
                _ => return None,
            },
            Definition::OctaveDivider {
                threshold,
                attack_seconds,
                release_seconds,
                ..
            } => match field {
                "threshold" => (Unit::Ratio, *threshold, Domain::Positive),
                "attack_seconds" => (Unit::Seconds, *attack_seconds, Domain::AtLeast(0.0)),
                "release_seconds" => (Unit::Seconds, *release_seconds, Domain::AtLeast(0.0)),
                _ => return None,
            },
            Definition::Bitcrusher {
                bits, hold_frames, ..
            } => match field {
                "bits" => (Unit::Ratio, *bits as f64, Domain::Integer(1.0, 24.0)),
                "hold_frames" => (
                    Unit::Ratio,
                    *hold_frames as f64,
                    Domain::Integer(1.0, 65536.0),
                ),
                _ => return None,
            },
            Definition::Phaser {
                center_hz,
                depth_cents,
                sweep,
                feedback,
                ..
            } => match field {
                "center_hz" => (Unit::Hz, *center_hz, Domain::Positive),
                "depth_cents" => (Unit::Cents, *depth_cents, Domain::AtLeast(0.0)),
                "sweep" => (Unit::Ratio, *sweep, Domain::Closed(-1.0, 1.0)),
                "feedback" => (Unit::Ratio, *feedback, Domain::Closed(-0.95, 0.95)),
                _ => return None,
            },
            Definition::Highpass { cutoff_hz, .. } if field == "cutoff_hz" => {
                (Unit::Hz, *cutoff_hz, Domain::Positive)
            }
            Definition::Mixer { inputs, .. } => {
                let port = field.strip_suffix("-gain_db")?;
                let input = inputs.iter().find(|input| input.name.as_str() == port)?;
                (Unit::Db, input.gain_db, Domain::Finite)
            }
            Definition::Crossfader { position, .. }
            | Definition::CapturedBuffer {
                mode: CaptureMode::Scrub,
                position,
                ..
            } if field == "position" => (Unit::Ratio, *position, Domain::Closed(0.0, 1.0)),
            Definition::Granulator {
                duration_seconds,
                density_hz,
                lookback_seconds,
                playback_ratio,
                position_jitter_seconds,
                maximum_duration_seconds,
                ..
            } => match field {
                "duration_seconds" => (
                    Unit::Seconds,
                    *duration_seconds,
                    Domain::OpenClosed(0.0, (*maximum_duration_seconds)?),
                ),
                "density_hz" => (Unit::Hz, *density_hz, Domain::Positive),
                "lookback_seconds" => (Unit::Seconds, *lookback_seconds, Domain::AtLeast(0.0)),
                "playback_ratio" => (Unit::Ratio, *playback_ratio, Domain::Positive),
                "position_jitter_seconds" => (
                    Unit::Seconds,
                    *position_jitter_seconds,
                    Domain::AtLeast(0.0),
                ),
                _ => return None,
            },
            _ => return None,
        };
        Some(TargetFacts {
            unit,
            default_value,
            domain,
        })
    }

    pub fn validate_parameter(&self, parameter: &Parameter) -> Result<(), Error> {
        let target = parameter.target();
        let facts = (target.name() == self.name())
            .then(|| self.resolve_target(target.parameter().as_str()))
            .flatten()
            .ok_or_else(|| Error::Invalid("unknown effect modulation target".into()))?;
        if parameter.unit() != facts.unit || parameter.default_value() != facts.default_value {
            return Err(Error::Invalid(
                "effect parameter unit and default must match the processor".into(),
            ));
        }
        facts.domain.check(parameter.minimum())?;
        facts.domain.check(parameter.maximum())
    }

    /// Validate the targets owned by this processor and any coupled range limits.
    pub fn validate_parameters<'a>(
        &self,
        parameters: impl IntoIterator<Item = &'a Parameter>,
    ) -> Result<(), Error> {
        let mut base = None;
        let mut depth = None;
        for parameter in parameters {
            self.validate_parameter(parameter)?;
            match parameter.target().parameter().as_str() {
                "base_delay_seconds" => base = Some((parameter.minimum(), parameter.maximum())),
                "depth_seconds" => depth = Some(parameter.maximum()),
                _ => (),
            }
        }
        if let Definition::ModulatedDelay {
            base_delay_seconds,
            depth_seconds,
            maximum_delay_seconds,
            ..
        } = &self.0
        {
            let (minimum, maximum) = base.unwrap_or((*base_delay_seconds, *base_delay_seconds));
            let depth = depth.unwrap_or(*depth_seconds);
            if minimum <= depth || maximum + depth > *maximum_delay_seconds {
                return Err(Error::Invalid(
                    "modulation domains exceed the prepared delay span".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Domain {
    Finite,
    Positive,
    AtLeast(f64),
    AtMost(f64),
    Closed(f64, f64),
    OpenClosed(f64, f64),
    Integer(f64, f64),
    Feedback,
    DelayDepth { base: f64, maximum: f64 },
}

impl Domain {
    fn check(self, value: f64) -> Result<(), Error> {
        quantity::finite(value)?;
        let valid = match self {
            Self::Finite => true,
            Self::Positive => value > 0.0,
            Self::AtLeast(minimum) => value >= minimum,
            Self::AtMost(maximum) => value <= maximum,
            Self::Closed(minimum, maximum) => (minimum..=maximum).contains(&value),
            Self::OpenClosed(minimum, maximum) => minimum < value && value <= maximum,
            Self::Integer(minimum, maximum) => {
                value.fract() == 0.0 && (minimum..=maximum).contains(&value)
            }
            Self::Feedback => (0.0..1.0).contains(&value),
            Self::DelayDepth { base, maximum } => {
                (0.0..base).contains(&value) && base + value <= maximum
            }
        };
        if valid {
            Ok(())
        } else {
            Err(Error::Invalid(
                "effect parameter is outside its domain".into(),
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AutoPanWave {
    #[default]
    Triangle,
    Parabolic,
    #[serde(rename = "pulse_75")]
    Pulse75,
    Square,
    #[serde(rename = "pulse_25")]
    Pulse25,
    #[serde(rename = "pulse_12_5")]
    Pulse125,
    Ramp,
    Saw,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OversampledDetectorLink {
    #[default]
    Independent,
    CallbackHeldRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Definition {
    Gain {
        name: Identifier,
        #[serde(default, deserialize_with = "decibels")]
        gain_db: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Multiply {
        name: Identifier,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    FrequencyShifter {
        name: Identifier,
        #[serde(default, deserialize_with = "hertz")]
        shift_hz: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Filter {
        name: Identifier,
        filters: Vec<ResonantFilter>,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Equalizer {
        name: Identifier,
        bands: Vec<EqualizerBand>,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Gate {
        name: Identifier,
        #[serde(default = "gate_threshold", deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default = "six", deserialize_with = "decibels")]
        hysteresis_db: f64,
        #[serde(default = "short_time", deserialize_with = "seconds")]
        hold_seconds: f64,
        #[serde(default = "fast_attack", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "short_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Expander {
        name: Identifier,
        #[serde(default = "gate_threshold", deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default = "two")]
        ratio: f64,
        #[serde(default = "fast_attack", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "short_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Compressor {
        name: Identifier,
        #[serde(default = "compressor_threshold", deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default = "four")]
        ratio: f64,
        #[serde(default = "six", deserialize_with = "decibels")]
        knee_db: f64,
        #[serde(default = "short_time", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "long_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default, deserialize_with = "decibels")]
        makeup_db: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Follower {
        name: Identifier,
        #[serde(default)]
        sample_and_hold: bool,
        #[serde(default = "short_time", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "long_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    PitchTracker {
        name: Identifier,
        #[serde(default = "pitch_minimum", deserialize_with = "hertz")]
        minimum_hz: f64,
        #[serde(default = "pitch_maximum", deserialize_with = "hertz")]
        maximum_hz: f64,
        #[serde(default = "pitch_confidence")]
        minimum_confidence: f64,
        #[serde(default)]
        sample_and_hold: bool,
    },
    Limiter {
        name: Identifier,
        #[serde(default = "limiter_ceiling", deserialize_with = "decibels")]
        ceiling_db: f64,
        #[serde(default = "lookahead", deserialize_with = "seconds")]
        lookahead_seconds: f64,
        #[serde(default = "short_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    TransientShaper {
        name: Identifier,
        #[serde(default, deserialize_with = "decibels")]
        attack_gain_db: f64,
        #[serde(default, deserialize_with = "decibels")]
        sustain_gain_db: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    DynamicEq {
        name: Identifier,
        #[serde(default = "eq_center", deserialize_with = "hertz")]
        center_hz: f64,
        #[serde(default = "one")]
        q: f64,
        #[serde(default = "compressor_threshold", deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default = "one")]
        ratio: f64,
        #[serde(default = "six", deserialize_with = "decibels")]
        knee_db: f64,
        #[serde(default = "short_time", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "long_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "eq_cut", deserialize_with = "decibels")]
        maximum_cut_db: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    MultibandCompressor {
        name: Identifier,
        #[serde(default = "lower_crossover", deserialize_with = "hertz")]
        lower_crossover_hz: f64,
        #[serde(default = "upper_crossover", deserialize_with = "hertz")]
        upper_crossover_hz: f64,
        #[serde(default)]
        low: CompressorBand,
        #[serde(default)]
        mid: CompressorBand,
        #[serde(default)]
        high: CompressorBand,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    PlateReverb {
        name: Identifier,
        #[serde(default, deserialize_with = "seconds")]
        predelay_seconds: f64,
        #[serde(default = "one")]
        input_gain: f64,
        #[serde(default = "one")]
        dry_gain: f64,
        #[serde(default)]
        wet_gain: f64,
        #[serde(default = "plate_cutoff", deserialize_with = "hertz")]
        tone_hz: f64,
        #[serde(default = "plate_cutoff", deserialize_with = "hertz")]
        damping_hz: f64,
        #[serde(default = "plate_density")]
        tail_density: f64,
        #[serde(default = "plate_decay")]
        decay: f64,
        #[serde(default = "plate_modulation_rate", deserialize_with = "hertz")]
        modulation_hz: f64,
        #[serde(default = "plate_modulation_depth", deserialize_with = "seconds")]
        modulation_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Reverb {
        name: Identifier,
        #[serde(default, deserialize_with = "seconds")]
        predelay_seconds: f64,
        #[serde(default = "reverb_predelay", deserialize_with = "seconds")]
        maximum_predelay_seconds: f64,
        #[serde(default = "two", deserialize_with = "seconds")]
        decay_seconds: f64,
        #[serde(default = "delay_damping", deserialize_with = "hertz")]
        damping_hz: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        retime_fade_frames: i64,
        #[serde(default = "reverb_mix")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    TapDelay {
        name: Identifier,
        #[serde(deserialize_with = "seconds")]
        delay_seconds: f64,
        #[serde(deserialize_with = "seconds")]
        maximum_delay_seconds: f64,
        #[serde(default)]
        feedback: f64,
        #[serde(
            default,
            deserialize_with = "quantity::deserialize_optional_hertz",
            skip_serializing_if = "Option::is_none"
        )]
        damping_hz: Option<f64>,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        retime_fade_frames: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    MatrixDelay {
        name: Identifier,
        #[serde(deserialize_with = "seconds")]
        delay_seconds: f64,
        #[serde(deserialize_with = "seconds")]
        maximum_delay_seconds: f64,
        #[serde(default)]
        feedback: f64,
        #[serde(
            default,
            deserialize_with = "quantity::deserialize_optional_hertz",
            skip_serializing_if = "Option::is_none"
        )]
        damping_hz: Option<f64>,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        retime_fade_frames: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
        feedback_matrix: Vec<Vec<f64>>,
    },
    ModalBank {
        name: Identifier,
        bank: modal::ModalBank,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    ResonantDelay {
        name: Identifier,
        #[serde(deserialize_with = "hertz")]
        frequency_hz: f64,
        #[serde(default = "delay_damping", deserialize_with = "hertz")]
        damping_hz: f64,
        #[serde(default = "one", deserialize_with = "seconds")]
        decay_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    ModulatedDelay {
        name: Identifier,
        #[serde(deserialize_with = "seconds")]
        base_delay_seconds: f64,
        #[serde(default, deserialize_with = "seconds")]
        depth_seconds: f64,
        #[serde(deserialize_with = "seconds")]
        maximum_delay_seconds: f64,
        #[serde(deserialize_with = "hertz")]
        rate_hz: f64,
        #[serde(default)]
        waveform: Waveform,
        #[serde(default)]
        channel_phase_offsets: Vec<f64>,
        #[serde(default)]
        feedback: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Waveshaper {
        name: Identifier,
        #[serde(default)]
        curve: waveshaper::Curve,
        #[serde(default = "one")]
        drive: f64,
        #[serde(default)]
        bias: f64,
        #[serde(default, deserialize_with = "decibels")]
        output_gain_db: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Rectifier {
        name: Identifier,
        #[serde(default)]
        amount: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Lofi {
        name: Identifier,
        #[serde(default)]
        bit_reduction: f64,
        #[serde(default)]
        decimation: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    AutoPan {
        name: Identifier,
        #[serde(default)]
        wave: AutoPanWave,
        #[serde(default, deserialize_with = "hertz")]
        frequency_hz: f64,
        #[serde(default = "half")]
        phase_offset: f64,
        #[serde(default)]
        depth: f64,
        #[serde(default)]
        dry: f64,
        #[serde(default)]
        wet: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    HysteresisDistortion {
        name: Identifier,
        #[serde(default)]
        input_gain: f64,
        #[serde(default)]
        depth: f64,
        #[serde(default = "one")]
        tone: f64,
        #[serde(default = "one_stage")]
        stages: u8,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SympatheticStrings {
        name: Identifier,
        #[serde(default = "strings_count")]
        count: u8,
        #[serde(default)]
        wet: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    OversampledCompressor {
        name: Identifier,
        #[serde(default, deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default = "one")]
        ratio: f64,
        #[serde(default, deserialize_with = "decibels")]
        input_gain_db: f64,
        #[serde(default, deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default, deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default)]
        detector_link: OversampledDetectorLink,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    OversampledGate {
        name: Identifier,
        #[serde(default, deserialize_with = "decibels")]
        threshold_db: f64,
        #[serde(default, deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default, deserialize_with = "seconds")]
        hold_seconds: f64,
        #[serde(default, deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default)]
        detector_link: OversampledDetectorLink,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    PeakFollowerLimiter {
        name: Identifier,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    OctaveDivider {
        name: Identifier,
        #[serde(default = "short_time")]
        threshold: f64,
        #[serde(default = "fast_attack", deserialize_with = "seconds")]
        attack_seconds: f64,
        #[serde(default = "short_release", deserialize_with = "seconds")]
        release_seconds: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Bitcrusher {
        name: Identifier,
        #[serde(default = "crusher_bits")]
        bits: i64,
        #[serde(default = "one_frame", deserialize_with = "deserialize_frame")]
        hold_frames: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Phaser {
        name: Identifier,
        #[serde(default = "phaser_center", deserialize_with = "hertz")]
        center_hz: f64,
        #[serde(default = "phaser_depth", deserialize_with = "cents")]
        depth_cents: f64,
        #[serde(default)]
        sweep: f64,
        #[serde(default)]
        feedback: f64,
        #[serde(default = "half")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Highpass {
        name: Identifier,
        #[serde(default = "highpass_cutoff", deserialize_with = "hertz")]
        cutoff_hz: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
        #[serde(default = "threshold")]
        tail_threshold: f64,
        #[serde(default = "floor")]
        state_floor: f64,
    },
    Mixer {
        name: Identifier,
        inputs: Vec<MixerInput>,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        switch_fade_frames: i64,
    },
    Crossfader {
        name: Identifier,
        law: CrossfadeLaw,
        #[serde(default = "half")]
        position: f64,
    },
    Matrix {
        name: Identifier,
        input_channels: Vec<Identifier>,
        output_channels: Vec<Identifier>,
        coefficients: Vec<Vec<f64>>,
    },
    Convolution {
        name: Identifier,
        input_channels: Vec<Identifier>,
        output_channels: Vec<Identifier>,
        kernels: Vec<ConvolutionKernel>,
        #[serde(default = "partition_frames", deserialize_with = "deserialize_frame")]
        partition_frames: i64,
    },
    CapturedBuffer {
        name: Identifier,
        mode: CaptureMode,
        #[serde(default = "capture_window", deserialize_with = "seconds")]
        window_seconds: f64,
        #[serde(default)]
        position: f64,
        #[serde(default = "fade")]
        maximum_pending_actions: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SpectralFreeze {
        name: Identifier,
        #[serde(default)]
        octave_up: bool,
        #[serde(
            default,
            deserialize_with = "optional_cents",
            skip_serializing_if = "Option::is_none"
        )]
        transpose_cents: Option<f64>,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SpectralBlur {
        name: Identifier,
        #[serde(default = "blur_hops")]
        time_hops: u8,
        #[serde(default = "blur_radius")]
        frequency_radius_bins: u8,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    ClickReducer {
        name: Identifier,
        #[serde(default = "click_threshold")]
        threshold: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SpectralDenoiser {
        name: Identifier,
        noise_magnitude: f64,
        #[serde(default = "denoiser_gain")]
        minimum_gain: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SpectralMorph {
        name: Identifier,
        #[serde(default = "half")]
        morph: f64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    SpectralDelay {
        name: Identifier,
        bands: Vec<SpectralDelayBand>,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Looper {
        name: Identifier,
        #[serde(deserialize_with = "seconds")]
        maximum_recording_seconds: f64,
        #[serde(default = "fade")]
        maximum_pending_actions: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
    Granulator {
        name: Identifier,
        #[serde(deserialize_with = "seconds")]
        duration_seconds: f64,
        #[serde(deserialize_with = "hertz")]
        density_hz: f64,
        #[serde(default, deserialize_with = "seconds")]
        lookback_seconds: f64,
        #[serde(default = "one")]
        playback_ratio: f64,
        #[serde(default, deserialize_with = "seconds")]
        position_jitter_seconds: f64,
        #[serde(deserialize_with = "seconds")]
        history_seconds: f64,
        #[serde(default, deserialize_with = "authored_seconds")]
        maximum_duration_seconds: Option<f64>,
        maximum_grains: i64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        freeze_crossfade_frames: i64,
        #[serde(default = "one")]
        mix: f64,
        #[serde(default = "fade", deserialize_with = "deserialize_frame")]
        bypass_fade_frames: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CrossfadeLaw {
    Linear,
    EqualPower,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CaptureMode {
    Reverse,
    Scrub,
    Stutter,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MixerInput {
    name: Identifier,
    #[serde(default, deserialize_with = "decibels")]
    gain_db: f64,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    solo: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvolutionKernel {
    input_channel: Identifier,
    output_channel: Identifier,
    asset: Identifier,
    channel: Identifier,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompressorBand {
    #[serde(default = "compressor_threshold", deserialize_with = "decibels")]
    threshold_db: f64,
    #[serde(default = "one")]
    ratio: f64,
    #[serde(default = "six", deserialize_with = "decibels")]
    knee_db: f64,
    #[serde(default = "short_time", deserialize_with = "seconds")]
    attack_seconds: f64,
    #[serde(default = "long_release", deserialize_with = "seconds")]
    release_seconds: f64,
    #[serde(default, deserialize_with = "decibels")]
    makeup_db: f64,
}

impl Default for CompressorBand {
    fn default() -> Self {
        Self {
            threshold_db: compressor_threshold(),
            ratio: one(),
            knee_db: six(),
            attack_seconds: short_time(),
            release_seconds: long_release(),
            makeup_db: 0.0,
        }
    }
}

impl CompressorBand {
    fn target(&self, field: &str) -> Option<(Unit, f64, Domain)> {
        Some(match field {
            "threshold_db" => (Unit::Db, self.threshold_db, Domain::Finite),
            "ratio" => (Unit::Ratio, self.ratio, Domain::AtLeast(1.0)),
            "knee_db" => (Unit::Db, self.knee_db, Domain::AtLeast(0.0)),
            "attack_seconds" => (Unit::Seconds, self.attack_seconds, Domain::AtLeast(0.0)),
            "release_seconds" => (Unit::Seconds, self.release_seconds, Domain::AtLeast(0.0)),
            "makeup_db" => (Unit::Db, self.makeup_db, Domain::Finite),
            _ => return None,
        })
    }
}

impl Definition {
    fn bypass(&self) -> Option<(f64, i64)> {
        match self {
            Definition::ModalBank {
                bank,
                bypass_fade_frames,
                ..
            } => Some((bank.mix(), *bypass_fade_frames)),
            Definition::Gain {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Multiply {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::FrequencyShifter {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Filter {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Equalizer {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Gate {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Expander {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Compressor {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Limiter {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::TransientShaper {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::DynamicEq {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::PlateReverb {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Reverb {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::TapDelay {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::MatrixDelay {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::ResonantDelay {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::ModulatedDelay {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Waveshaper {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Rectifier {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Lofi {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::AutoPan {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::PeakFollowerLimiter {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::OversampledGate {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::OversampledCompressor {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::HysteresisDistortion {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SympatheticStrings {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::OctaveDivider {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Bitcrusher {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Phaser {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Highpass {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::CapturedBuffer {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SpectralFreeze {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SpectralBlur {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::ClickReducer {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SpectralDenoiser {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SpectralMorph {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::SpectralDelay {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Looper {
                mix,
                bypass_fade_frames,
                ..
            }
            | Definition::Granulator {
                mix,
                bypass_fade_frames,
                ..
            } => Some((*mix, *bypass_fade_frames)),
            Definition::Follower { .. }
            | Definition::PitchTracker { .. }
            | Definition::MultibandCompressor { .. }
            | Definition::Mixer { .. }
            | Definition::Crossfader { .. }
            | Definition::Matrix { .. }
            | Definition::Convolution { .. } => None,
        }
    }
}

impl TryFrom<Definition> for Processor {
    type Error = Error;

    fn try_from(mut value: Definition) -> Result<Self, Error> {
        if let Definition::Granulator {
            duration_seconds,
            history_seconds,
            maximum_duration_seconds,
            ..
        } = &mut value
        {
            maximum_duration_seconds.get_or_insert(duration_seconds.max(*history_seconds));
        }
        if let Some((mix, frames)) = value.bypass() {
            Domain::Closed(0.0, 1.0).check(mix)?;
            if frames < 1 {
                return Err(Error::Invalid(
                    "effect bypass fade requires positive frames".into(),
                ));
            }
        }
        if let Definition::MatrixDelay {
            feedback_matrix, ..
        } = &value
        {
            check_feedback_matrix(feedback_matrix)?;
        }
        let fields: &[&str] = match &value {
            Definition::ModalBank { .. } => &[],
            Definition::Gain { .. } => &["gain_db"],
            Definition::FrequencyShifter { .. } => &["shift_hz"],
            Definition::Filter {
                filters,
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                if filters.is_empty()
                    || filters
                        .iter()
                        .map(ResonantFilter::name)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != filters.len()
                {
                    return Err(Error::Invalid(
                        "effect filter requires unique named stages".into(),
                    ));
                }
                &[]
            }
            Definition::Multiply { .. } => &[],
            Definition::Equalizer {
                bands,
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                if bands.is_empty()
                    || bands
                        .iter()
                        .map(EqualizerBand::name)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != bands.len()
                {
                    return Err(Error::Invalid(
                        "equalizer requires unique named bands".into(),
                    ));
                }
                &[]
            }
            Definition::Gate { .. } => &[
                "threshold_db",
                "hysteresis_db",
                "hold_seconds",
                "attack_seconds",
                "release_seconds",
            ],
            Definition::Expander { .. } => {
                &["threshold_db", "ratio", "attack_seconds", "release_seconds"]
            }
            Definition::Compressor { .. } => &[
                "threshold_db",
                "ratio",
                "knee_db",
                "attack_seconds",
                "release_seconds",
                "makeup_db",
            ],
            Definition::Follower {
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                &["attack_seconds", "release_seconds"]
            }
            Definition::PitchTracker {
                minimum_hz,
                maximum_hz,
                minimum_confidence,
                ..
            } => {
                Domain::Positive.check(*minimum_hz)?;
                Domain::Positive.check(*maximum_hz)?;
                Domain::Closed(0.0, 1.0).check(*minimum_confidence)?;
                if minimum_hz >= maximum_hz {
                    return Err(Error::Invalid(
                        "pitch tracker requires a positive ascending range".into(),
                    ));
                }
                &[]
            }
            Definition::Limiter {
                lookahead_seconds, ..
            } => {
                Domain::Positive.check(*lookahead_seconds)?;
                &["ceiling_db", "release_seconds"]
            }
            Definition::TransientShaper { .. } => &["attack_gain_db", "sustain_gain_db"],
            Definition::DynamicEq {
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                &[
                    "center_hz",
                    "q",
                    "threshold_db",
                    "ratio",
                    "knee_db",
                    "attack_seconds",
                    "release_seconds",
                    "maximum_cut_db",
                ]
            }
            Definition::MultibandCompressor {
                lower_crossover_hz,
                upper_crossover_hz,
                low,
                mid,
                high,
                tail_threshold,
                state_floor,
                ..
            } => {
                Domain::Positive.check(*lower_crossover_hz)?;
                Domain::Positive.check(*upper_crossover_hz)?;
                if lower_crossover_hz >= upper_crossover_hz {
                    return Err(Error::Invalid(
                        "multiband crossover frequencies must strictly increase".into(),
                    ));
                }
                check_tail(*tail_threshold, *state_floor)?;
                for band in [low, mid, high] {
                    for field in [
                        "threshold_db",
                        "ratio",
                        "knee_db",
                        "attack_seconds",
                        "release_seconds",
                        "makeup_db",
                    ] {
                        let (_, value, domain) =
                            band.target(field).expect("declared compressor field");
                        domain.check(value)?;
                    }
                }
                &[]
            }
            Definition::PlateReverb {
                predelay_seconds,
                input_gain,
                dry_gain,
                wet_gain,
                tone_hz,
                damping_hz,
                tail_density,
                decay,
                modulation_hz,
                modulation_seconds,
                ..
            } => {
                Domain::Closed(0.0, 10.0).check(*predelay_seconds)?;
                for value in [input_gain, dry_gain, wet_gain] {
                    Domain::Closed(0.0, 1.0).check(*value)?;
                }
                Domain::Closed(1.0, 20000.0).check(*tone_hz)?;
                Domain::Closed(10.0, 20000.0).check(*damping_hz)?;
                Domain::Feedback.check(*tail_density)?;
                Domain::Feedback.check(*decay)?;
                Domain::Closed(0.01, 4.0).check(*modulation_hz)?;
                Domain::Closed(0.0, 0.01).check(*modulation_seconds)?;
                &[]
            }
            Definition::Reverb {
                retime_fade_frames,
                tail_threshold,
                state_floor,
                ..
            } => {
                check_retime(*retime_fade_frames)?;
                check_tail(*tail_threshold, *state_floor)?;
                &["predelay_seconds", "decay_seconds", "damping_hz"]
            }
            Definition::TapDelay {
                retime_fade_frames,
                damping_hz,
                tail_threshold,
                state_floor,
                ..
            }
            | Definition::MatrixDelay {
                retime_fade_frames,
                damping_hz,
                tail_threshold,
                state_floor,
                ..
            } => {
                check_retime(*retime_fade_frames)?;
                check_tail(*tail_threshold, *state_floor)?;
                if damping_hz.is_some() {
                    &["delay_seconds", "feedback", "damping_hz"]
                } else {
                    &["delay_seconds", "feedback"]
                }
            }
            Definition::ResonantDelay {
                frequency_hz,
                damping_hz,
                tail_threshold,
                state_floor,
                ..
            } => {
                Domain::Positive.check(*frequency_hz)?;
                Domain::Positive.check(*damping_hz)?;
                check_tail(*tail_threshold, *state_floor)?;
                &["decay_seconds"]
            }
            Definition::ModulatedDelay {
                base_delay_seconds,
                rate_hz,
                channel_phase_offsets,
                tail_threshold,
                state_floor,
                ..
            } => {
                Domain::Positive.check(*base_delay_seconds)?;
                Domain::Positive.check(*rate_hz)?;
                check_tail(*tail_threshold, *state_floor)?;
                for &phase in channel_phase_offsets {
                    Domain::Closed(0.0, 1.0).check(phase)?;
                }
                &["depth_seconds", "feedback"]
            }
            Definition::Waveshaper { .. } => &["drive", "bias", "output_gain_db"],
            Definition::PeakFollowerLimiter { .. } => &[],
            Definition::HysteresisDistortion {
                input_gain,
                depth,
                tone,
                stages,
                ..
            } => {
                for value in [input_gain, depth, tone] {
                    Domain::Closed(0.0, 1.0).check(*value)?;
                }
                Domain::Closed(1.0, 4.0).check(f64::from(*stages))?;
                &[]
            }
            Definition::SympatheticStrings { count, wet, .. } => {
                Domain::Closed(0.0, f64::from(strings_count())).check(f64::from(*count))?;
                Domain::Closed(0.0, 1.0).check(*wet)?;
                &[]
            }
            Definition::OversampledCompressor {
                threshold_db,
                ratio,
                input_gain_db,
                attack_seconds,
                release_seconds,
                ..
            } => {
                Domain::Closed(-100.0, 0.0).check(*threshold_db)?;
                Domain::Closed(1.0, 50.0).check(*ratio)?;
                Domain::Closed(-100.0, 100.0).check(*input_gain_db)?;
                Domain::Closed(0.0, 10.0).check(*attack_seconds)?;
                Domain::Closed(0.0, 10.0).check(*release_seconds)?;
                &[]
            }
            Definition::OversampledGate {
                threshold_db,
                attack_seconds,
                hold_seconds,
                release_seconds,
                ..
            } => {
                Domain::Closed(-100.0, 0.0).check(*threshold_db)?;
                for time in [attack_seconds, hold_seconds, release_seconds] {
                    Domain::Closed(0.0, 10.0).check(*time)?;
                }
                &[]
            }
            Definition::Rectifier { amount, .. } => {
                Domain::Closed(0.0, 1.0).check(*amount)?;
                &[]
            }
            Definition::Lofi {
                bit_reduction,
                decimation,
                ..
            } => {
                Domain::Closed(0.0, 100.0).check(*bit_reduction)?;
                Domain::Closed(0.0, 100.0).check(*decimation)?;
                &[]
            }
            Definition::AutoPan {
                frequency_hz,
                phase_offset,
                depth,
                dry,
                wet,
                ..
            } => {
                Domain::Closed(0.0, f64::from(f32::MAX)).check(*frequency_hz)?;
                for value in [phase_offset, depth, dry, wet] {
                    Domain::Closed(0.0, 1.0).check(*value)?;
                }
                &[]
            }
            Definition::OctaveDivider {
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                &["threshold", "attack_seconds", "release_seconds"]
            }
            Definition::Bitcrusher { .. } => &["bits", "hold_frames"],
            Definition::Phaser {
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                &["center_hz", "depth_cents", "sweep", "feedback"]
            }
            Definition::Highpass {
                tail_threshold,
                state_floor,
                ..
            } => {
                check_tail(*tail_threshold, *state_floor)?;
                &["cutoff_hz"]
            }
            Definition::Mixer {
                inputs,
                switch_fade_frames,
                ..
            } => {
                check_names(inputs.iter().map(|input| &input.name))?;
                check_retime(*switch_fade_frames)?;
                &[]
            }
            Definition::Crossfader { .. } => &["position"],
            Definition::Matrix {
                input_channels,
                output_channels,
                coefficients,
                ..
            } => {
                check_names(input_channels)?;
                check_names(output_channels)?;
                if coefficients.len() != output_channels.len()
                    || coefficients
                        .iter()
                        .any(|row| row.len() != input_channels.len())
                {
                    return Err(Error::Invalid(
                        "matrix rows/columns must match output/input channels".into(),
                    ));
                }
                for &coefficient in coefficients.iter().flatten() {
                    quantity::finite(coefficient)?;
                }
                &[]
            }
            Definition::Convolution {
                input_channels,
                output_channels,
                kernels,
                partition_frames,
                ..
            } => {
                check_names(input_channels)?;
                check_names(output_channels)?;
                if *partition_frames < 1 || partition_frames & (partition_frames - 1) != 0 {
                    return Err(Error::Invalid(
                        "convolution partition_frames must be a power of two".into(),
                    ));
                }
                let mut pairs = BTreeSet::new();
                for kernel in kernels {
                    if !input_channels.contains(&kernel.input_channel)
                        || !output_channels.contains(&kernel.output_channel)
                        || !pairs.insert((&kernel.input_channel, &kernel.output_channel))
                    {
                        return Err(Error::Invalid(
                            "convolution kernels require unique declared channel pairs".into(),
                        ));
                    }
                }
                if kernels.is_empty() {
                    return Err(Error::Invalid(
                        "convolution requires at least one kernel".into(),
                    ));
                }
                &[]
            }
            Definition::CapturedBuffer {
                mode,
                window_seconds,
                position,
                maximum_pending_actions,
                ..
            } => {
                Domain::OpenClosed(0.0, 2.0).check(*window_seconds)?;
                if *mode != CaptureMode::Scrub && *position != 0.0 {
                    return Err(Error::Invalid(
                        "position is only authored in scrub mode".into(),
                    ));
                }
                if *maximum_pending_actions < 1 {
                    return Err(Error::Invalid(
                        "captured buffer requires positive maximum_pending_actions".into(),
                    ));
                }
                if *mode == CaptureMode::Scrub {
                    &["position"]
                } else {
                    &[]
                }
            }
            Definition::SpectralFreeze {
                octave_up,
                transpose_cents,
                ..
            } => {
                if let Some(interval) = transpose_cents {
                    if *octave_up {
                        return Err(Error::Invalid("Choose octave_up or transpose_cents".into()));
                    }
                    Domain::Closed(-2400.0, 2400.0).check(*interval)?;
                }
                &[]
            }
            Definition::SpectralBlur {
                time_hops,
                frequency_radius_bins,
                ..
            } => {
                if !(1..=8).contains(time_hops) || *frequency_radius_bins > 8 {
                    return Err(Error::Invalid(
                        "spectral blur requires time_hops in [1, 8] and frequency_radius_bins in [0, 8]".into(),
                    ));
                }
                &[]
            }
            Definition::SpectralMorph { .. } => &["morph"],
            Definition::ClickReducer { threshold, .. } => {
                Domain::Positive.check(*threshold)?;
                &[]
            }
            Definition::SpectralDenoiser {
                noise_magnitude,
                minimum_gain,
                ..
            } => {
                Domain::Closed(0.0, 1.0).check(*noise_magnitude)?;
                Domain::Closed(0.0, 1.0).check(*minimum_gain)?;
                &[]
            }
            Definition::SpectralDelay { bands, .. } => {
                if bands.last().is_none_or(|b| {
                    usize::from(b.upper_bin) != SPECTRAL_FREEZE_WINDOW_FRAMES / 2 + 1
                }) || bands.windows(2).any(|p| p[0].upper_bin >= p[1].upper_bin)
                    || bands.iter().any(|b| {
                        b.upper_bin == 0
                            || b.delay_hops > 64
                            || !(0.0..=0.95).contains(&b.feedback)
                            || (b.delay_hops == 0 && b.feedback != 0.0)
                    })
                {
                    return Err(Error::Invalid(
                        "invalid spectral delay band partition".into(),
                    ));
                }
                &[]
            }
            Definition::Looper {
                maximum_recording_seconds,
                maximum_pending_actions,
                ..
            } => {
                Domain::Positive.check(*maximum_recording_seconds)?;
                if *maximum_pending_actions < 1 {
                    return Err(Error::Invalid(
                        "looper requires positive maximum_pending_actions".into(),
                    ));
                }
                &[]
            }
            Definition::Granulator {
                duration_seconds,
                lookback_seconds,
                playback_ratio,
                position_jitter_seconds,
                history_seconds,
                maximum_grains,
                freeze_crossfade_frames,
                ..
            } => {
                Domain::Positive.check(*history_seconds)?;
                let required =
                    lookback_seconds + position_jitter_seconds + duration_seconds * playback_ratio;
                if *history_seconds < required {
                    return Err(Error::Invalid(
                        "granulator history is too short for its read span".into(),
                    ));
                }
                if *maximum_grains < 1 || *freeze_crossfade_frames < 1 {
                    return Err(Error::Invalid(
                        "granulator requires positive grain and fade counts".into(),
                    ));
                }
                &[
                    "duration_seconds",
                    "density_hz",
                    "lookback_seconds",
                    "playback_ratio",
                    "position_jitter_seconds",
                ]
            }
        };
        let processor = Self(value);
        for field in fields {
            let facts = processor
                .resolve_target(field)
                .expect("declared processor field");
            facts.domain.check(facts.default_value)?;
        }
        Ok(processor)
    }
}

impl From<Processor> for Definition {
    fn from(value: Processor) -> Self {
        value.0
    }
}

fn decibels<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "db")
}
fn check_tail(threshold: f64, floor: f64) -> Result<(), Error> {
    Domain::Positive.check(threshold)?;
    Domain::Positive.check(floor)?;
    if floor >= threshold {
        return Err(Error::Invalid(
            "effect state_floor must be below tail_threshold".into(),
        ));
    }
    Ok(())
}
fn check_retime(frames: i64) -> Result<(), Error> {
    if frames < 1 {
        return Err(Error::Invalid(
            "effect retime fade requires positive frames".into(),
        ));
    }
    Ok(())
}
fn check_names<'a>(names: impl IntoIterator<Item = &'a Identifier>) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(Error::Invalid("effect requires unique names".into()));
        }
    }
    if seen.is_empty() {
        return Err(Error::Invalid("effect requires at least one name".into()));
    }
    Ok(())
}
fn check_feedback_matrix(rows: &[Vec<f64>]) -> Result<(), Error> {
    if rows.is_empty() || rows.iter().any(|row| row.len() != rows.len()) {
        return Err(Error::Invalid(
            "delay feedback matrix must be nonempty and square".into(),
        ));
    }
    let mut partials = vec![0.0; rows.len()];
    for row in rows {
        for value in row {
            Domain::Closed(-1.0, 1.0).check(*value)?;
        }
        let sum = mix::absolute_row_sum(row.iter().copied(), &mut partials)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        if sum > 1.0 {
            return Err(Error::Invalid(
                "delay feedback matrix absolute row sums exceed one".into(),
            ));
        }
    }
    Ok(())
}
fn hertz<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "hz")
}
fn seconds<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "seconds")
}
fn authored_seconds<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    seconds(d).map(Some)
}
fn cents<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "cents")
}
fn optional_cents<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    #[derive(Deserialize)]
    struct Cents(#[serde(deserialize_with = "cents")] f64);
    Option::<Cents>::deserialize(d).map(|value| value.map(|c| c.0))
}
fn one_stage() -> u8 {
    1
}

fn strings_count() -> u8 {
    88
}

fn plate_cutoff() -> f64 {
    14080.0
}
fn plate_density() -> f64 {
    0.8
}
fn plate_decay() -> f64 {
    0.45
}
fn plate_modulation_rate() -> f64 {
    0.275
}
fn plate_modulation_depth() -> f64 {
    0.0015
}

fn one() -> f64 {
    1.0
}
fn fade() -> i64 {
    64
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpectralDelayBand {
    upper_bin: u16,
    delay_hops: u8,
    #[serde(default)]
    feedback: f64,
}

fn blur_hops() -> u8 {
    4
}
fn blur_radius() -> u8 {
    2
}
fn threshold() -> f64 {
    1e-12
}
fn floor() -> f64 {
    1e-30
}
fn gate_threshold() -> f64 {
    -40.0
}
fn compressor_threshold() -> f64 {
    -18.0
}
fn limiter_ceiling() -> f64 {
    -1.0
}
fn two() -> f64 {
    2.0
}
fn four() -> f64 {
    4.0
}
fn six() -> f64 {
    6.0
}
fn fast_attack() -> f64 {
    0.001
}
fn lookahead() -> f64 {
    0.005
}
fn short_time() -> f64 {
    0.01
}
fn short_release() -> f64 {
    0.05
}
fn long_release() -> f64 {
    0.1
}
fn eq_center() -> f64 {
    1000.0
}
fn eq_cut() -> f64 {
    12.0
}
fn lower_crossover() -> f64 {
    200.0
}
fn upper_crossover() -> f64 {
    4000.0
}
fn reverb_predelay() -> f64 {
    0.25
}
fn reverb_mix() -> f64 {
    0.25
}
fn delay_damping() -> f64 {
    6000.0
}
fn crusher_bits() -> i64 {
    8
}
fn one_frame() -> i64 {
    1
}
fn phaser_center() -> f64 {
    800.0
}
fn phaser_depth() -> f64 {
    2400.0
}
fn half() -> f64 {
    0.5
}
fn click_threshold() -> f64 {
    0.2
}
fn pitch_minimum() -> f64 {
    55.0
}
fn pitch_maximum() -> f64 {
    1800.0
}
fn pitch_confidence() -> f64 {
    0.85
}
fn denoiser_gain() -> f64 {
    0.1
}
fn highpass_cutoff() -> f64 {
    20.0
}
fn partition_frames() -> i64 {
    256
}
fn capture_window() -> f64 {
    0.25
}
