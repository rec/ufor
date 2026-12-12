//! Shared processing declarations and authored target resolution.
#![doc = include_str!("../../../../../doc/rust-sound-settings.md")]
use super::{Binding, ControlBinding, EnvelfoEventConnection, invalid, is_sampler_direct_target};
use crate::control::{Polarity, Scope};
use crate::envelfo::wire::{Ordered, RootWire};
use crate::envelfo::{
    self, Body, Clock, EnvelopeSegment, EnvelopeStageControls, Generator, PositionDriver,
    PreparationLimits, Rate,
};
use crate::error::Error;
use crate::identifier::Identifier;
use crate::modulation::math::{add_partial, sum_partials};
use crate::modulation::{
    Interpolation, Modulation, ModulationDefinition, Operation, Parameter, SourceScope, Target,
    Unit,
};
use crate::number::Rational;
use crate::quantity;
use crate::samples::bindings::{BindingValidation, validate_available_bindings};
use crate::samples::controls::ControlDeclaration;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterResponse {
    Lowpass,
    Highpass,
    Bandpass,
    Notch,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterBoundary {
    #[default]
    Error,
    Clamp,
}

impl FilterBoundary {
    /// Resolve a cutoff against prepared inclusive bounds, without allocation.
    pub fn resolve(self, cutoff_hz: f64, minimum_hz: f64, maximum_hz: f64) -> Option<f64> {
        if !cutoff_hz.is_finite()
            || minimum_hz
                .partial_cmp(&maximum_hz)
                .is_none_or(|o| o.is_gt())
        {
            return None;
        }
        match self {
            Self::Clamp => Some(cutoff_hz.clamp(minimum_hz, maximum_hz)),
            Self::Error => (minimum_hz..=maximum_hz)
                .contains(&cutoff_hz)
                .then_some(cutoff_hz),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOrder {
    #[default]
    BeforeAmplitude,
    AfterAmplitude,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqualizerResponse {
    #[default]
    Peaking,
    LowShelf,
    HighShelf,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EqualizerBand {
    name: Identifier,
    frequency_hz: f64,
    gain_db: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    resonance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bandwidth_octaves: Option<f64>,
    response: EqualizerResponse,
}

enum BiquadError {
    Invalid(&'static str),
    ArithmeticRange,
}

impl<'de> Deserialize<'de> for EqualizerBand {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            name: Identifier,
            #[serde(deserialize_with = "hertz")]
            frequency_hz: f64,
            #[serde(deserialize_with = "decibels")]
            gain_db: f64,
            resonance: Option<f64>,
            bandwidth_octaves: Option<f64>,
            #[serde(default)]
            response: EqualizerResponse,
        }

        let wire = Wire::deserialize(deserializer)?;
        match (wire.resonance, wire.bandwidth_octaves) {
            (Some(width), None) | (None, Some(width)) => {
                require_positive::<D::Error>(
                    quantity::finite(width).map_err(serde::de::Error::custom)?,
                )?;
            }
            _ => {
                return Err(serde::de::Error::custom(
                    "EQ band requires exactly one of resonance and bandwidth_octaves",
                ));
            }
        }
        Ok(Self {
            name: wire.name,
            frequency_hz: wire.frequency_hz,
            gain_db: wire.gain_db,
            resonance: wire.resonance,
            bandwidth_octaves: wire.bandwidth_octaves,
            response: wire.response,
        })
    }
}

impl EqualizerBand {
    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn frequency_hz(&self) -> f64 {
        self.frequency_hz
    }
    pub fn gain_db(&self) -> f64 {
        self.gain_db
    }
    pub fn resonance(&self) -> Option<f64> {
        self.resonance
    }

    pub fn bandwidth_octaves(&self) -> Option<f64> {
        self.bandwidth_octaves
    }

    pub fn response(&self) -> EqualizerResponse {
        self.response
    }

    /// Return normalized RBJ EQ coefficients at the requested sample rate.
    pub fn biquad_coefficients(&self, rate_hz: f64) -> Result<BiquadCoefficients, Error> {
        let width = self
            .bandwidth_octaves
            .or(self.resonance)
            .expect("validated EQ width");
        self.biquad_coefficients_at(rate_hz, self.frequency_hz, self.gain_db, width)
    }

    /// Resolve coefficients using the band's response and width units with new values.
    pub fn biquad_coefficients_at(
        &self,
        rate_hz: f64,
        frequency_hz: f64,
        gain_db: f64,
        width: f64,
    ) -> Result<BiquadCoefficients, Error> {
        self.response
            .calculate_biquad(
                rate_hz,
                frequency_hz,
                gain_db,
                width,
                self.bandwidth_octaves.is_some(),
            )
            .map_err(|error| match error {
                BiquadError::Invalid(message) => invalid(message),
                BiquadError::ArithmeticRange => Error::ArithmeticRange,
            })
    }

    /// Resolve automated coefficients in an audio callback without allocating.
    pub fn try_biquad_coefficients_at(
        &self,
        rate_hz: f64,
        frequency_hz: f64,
        gain_db: f64,
        width: f64,
    ) -> Option<BiquadCoefficients> {
        self.response.try_biquad_coefficients(
            rate_hz,
            frequency_hz,
            gain_db,
            width,
            self.bandwidth_octaves.is_some(),
        )
    }
}

impl EqualizerResponse {
    /// Resolve a prepared response without allocating. The width is Q unless
    /// `width_is_octaves` selects bandwidth in octaves.
    pub fn try_biquad_coefficients(
        self,
        rate_hz: f64,
        frequency_hz: f64,
        gain_db: f64,
        width: f64,
        width_is_octaves: bool,
    ) -> Option<BiquadCoefficients> {
        self.calculate_biquad(rate_hz, frequency_hz, gain_db, width, width_is_octaves)
            .ok()
    }

    fn calculate_biquad(
        self,
        rate_hz: f64,
        frequency_hz: f64,
        gain_db: f64,
        width: f64,
        width_is_octaves: bool,
    ) -> Result<BiquadCoefficients, BiquadError> {
        if !(rate_hz.is_finite() && 0.0 < frequency_hz && frequency_hz < rate_hz / 2.0) {
            return Err(BiquadError::Invalid(
                "EQ frequency must lie strictly below Nyquist",
            ));
        }
        if !width.is_finite() || width <= 0.0 {
            return Err(BiquadError::Invalid("EQ width must be finite and positive"));
        }
        let gain = 10_f64.powf(gain_db / 40.0);
        if !gain.is_finite() || gain == 0.0 {
            return Err(BiquadError::Invalid(
                "EQ gain cannot be represented by finite coefficients",
            ));
        }
        let omega = std::f64::consts::TAU * (frequency_hz / rate_hz);
        let sine = omega.sin();
        let alpha = if width_is_octaves {
            let warp = if omega == 0.0 { 1.0 } else { omega / sine };
            sine * (std::f64::consts::LN_2 / 2.0 * width * warp).sinh()
        } else {
            (sine / 2.0) / width
        };
        if !alpha.is_finite() {
            return Err(BiquadError::Invalid(
                "EQ width cannot be represented by finite coefficients",
            ));
        }
        let coefficients = if self == Self::Peaking {
            let a0 = 1.0 + alpha / gain;
            let b1 = -2.0 * omega.cos() / a0;
            BiquadCoefficients {
                b0: (1.0 + alpha * gain) / a0,
                b1,
                b2: (1.0 - alpha * gain) / a0,
                a1: b1,
                a2: (1.0 - alpha / gain) / a0,
            }
        } else {
            let direction = if self == Self::LowShelf { 1.0 } else { -1.0 };
            let cosine = direction * omega.cos();
            let (plus, minus) = (gain + 1.0, gain - 1.0);
            let beta = 2.0 * gain.sqrt() * alpha;
            let a0 = plus + minus * cosine + beta;
            if a0 == 0.0 || !a0.is_finite() {
                return Err(BiquadError::Invalid(
                    "EQ shelf cannot be represented by finite coefficients",
                ));
            }
            BiquadCoefficients {
                b0: gain * (plus - minus * cosine + beta) / a0,
                b1: 2.0 * direction * gain * (minus - plus * cosine) / a0,
                b2: gain * (plus - minus * cosine - beta) / a0,
                a1: -2.0 * direction * (minus + plus * cosine) / a0,
                a2: (plus + minus * cosine - beta) / a0,
            }
        };
        let BiquadCoefficients { b0, b1, b2, a1, a2 } = coefficients;
        [b0, b1, b2, a1, a2]
            .into_iter()
            .all(f64::is_finite)
            .then_some(coefficients)
            .ok_or(BiquadError::ArithmeticRange)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FilterTolerance {
    #[serde(deserialize_with = "positive")]
    coefficient: f64,
    #[serde(deserialize_with = "positive_db")]
    response_db: f64,
}

impl Default for FilterTolerance {
    fn default() -> Self {
        Self {
            coefficient: 1e-12,
            response_db: 1e-6,
        }
    }
}

impl FilterTolerance {
    pub fn coefficient(&self) -> f64 {
        self.coefficient
    }
    pub fn response_db(&self) -> f64 {
        self.response_db
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResonantFilter {
    name: Identifier,
    response: FilterResponse,
    #[serde(deserialize_with = "hertz")]
    cutoff_hz: f64,
    #[serde(default = "default_q", deserialize_with = "positive")]
    q: f64,
    #[serde(default = "one_stage", deserialize_with = "filter_stages")]
    stages: u8,
    #[serde(default)]
    boundary: FilterBoundary,
    #[serde(default = "minimum_hz", deserialize_with = "hertz")]
    minimum_hz: f64,
    #[serde(default = "nyquist_ratio", deserialize_with = "filter_nyquist")]
    nyquist_ratio: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tolerance"
    )]
    tolerance: Option<FilterTolerance>,
}

impl ResonantFilter {
    /// Resolve the filter's authored cutoff bounds at the host's sample rate.
    pub fn cutoff_bounds(&self, rate_hz: f64) -> Result<(f64, f64), Error> {
        if !rate_hz.is_finite() || rate_hz <= 0.0 {
            return Err(invalid("Filter sample rate must be positive and finite"));
        }
        let upper = rate_hz / 2.0 * self.nyquist_ratio;
        if self.minimum_hz >= upper {
            return Err(invalid("Filter minimum_hz must be below its Nyquist bound"));
        }
        Ok((self.minimum_hz, upper))
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn response(&self) -> FilterResponse {
        self.response
    }
    pub fn cutoff_hz(&self) -> f64 {
        self.cutoff_hz
    }
    pub fn q(&self) -> f64 {
        self.q
    }
    pub fn stages(&self) -> u8 {
        self.stages
    }
    pub fn boundary(&self) -> FilterBoundary {
        self.boundary
    }
    pub fn minimum_hz(&self) -> f64 {
        self.minimum_hz
    }
    pub fn nyquist_ratio(&self) -> f64 {
        self.nyquist_ratio
    }
    pub fn tolerance(&self) -> FilterTolerance {
        self.tolerance.clone().unwrap_or_default()
    }
}

/// One normalized RBJ Audio EQ Cookbook biquad, in direct-form coefficient order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoefficients {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

pub fn biquad_coefficients(
    filter: &ResonantFilter,
    rate_hz: f64,
) -> Result<BiquadCoefficients, Error> {
    let (minimum, maximum) = filter.cutoff_bounds(rate_hz)?;
    let cutoff = filter
        .boundary
        .resolve(filter.cutoff_hz, minimum, maximum)
        .ok_or_else(|| invalid("Filter cutoff is outside its configured rate bounds"))?;
    let omega = std::f64::consts::TAU * cutoff / rate_hz;
    let alpha = omega.sin() / (2.0 * filter.q);
    let cosine = omega.cos();
    let (b0, b1, b2) = match filter.response {
        FilterResponse::Lowpass => ((1.0 - cosine) / 2.0, 1.0 - cosine, (1.0 - cosine) / 2.0),
        FilterResponse::Highpass => ((1.0 + cosine) / 2.0, -(1.0 + cosine), (1.0 + cosine) / 2.0),
        FilterResponse::Bandpass => (alpha, 0.0, -alpha),
        FilterResponse::Notch => (1.0, -2.0 * cosine, 1.0),
    };
    let a0 = 1.0 + alpha;
    Ok(BiquadCoefficients {
        b0: quantity::finite(b0 / a0)?,
        b1: quantity::finite(b1 / a0)?,
        b2: quantity::finite(b2 / a0)?,
        a1: quantity::finite(-2.0 * cosine / a0)?,
        a2: quantity::finite((1.0 - alpha) / a0)?,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Processing {
    #[serde(skip_serializing_if = "Option::is_none")]
    modal_bank: Option<crate::effects::modal::ModalBank>,
    #[serde(deserialize_with = "decibels")]
    volume_db: f64,
    invert_polarity: bool,
    #[serde(deserialize_with = "cents")]
    tuning_cents: f64,
    #[serde(deserialize_with = "finite_number")]
    pan: f64,
    #[serde(deserialize_with = "finite_number")]
    stereo_balance: f64,
    #[serde(deserialize_with = "finite_number", skip_serializing_if = "unity")]
    stereo_width: f64,
    #[serde(deserialize_with = "finite_number", skip_serializing_if = "zero")]
    stereo_position: f64,
    #[serde(deserialize_with = "equalizer")]
    equalizer: Vec<EqualizerBand>,
    #[serde(deserialize_with = "filters")]
    filters: Vec<ResonantFilter>,
    filter_order: FilterOrder,
}

fn unity(value: &f64) -> bool {
    *value == 1.0
}

fn zero(value: &f64) -> bool {
    *value == 0.0
}

impl Default for Processing {
    fn default() -> Self {
        Self {
            modal_bank: None,
            volume_db: 0.0,
            invert_polarity: false,
            tuning_cents: 0.0,
            pan: 0.0,
            stereo_balance: 0.0,
            stereo_width: 1.0,
            stereo_position: 0.0,
            equalizer: Vec::new(),
            filters: Vec::new(),
            filter_order: FilterOrder::default(),
        }
    }
}

impl Processing {
    pub fn modal_bank(&self) -> Option<&crate::effects::modal::ModalBank> {
        self.modal_bank.as_ref()
    }
    pub fn volume_db(&self) -> f64 {
        self.volume_db
    }
    pub fn invert_polarity(&self) -> bool {
        self.invert_polarity
    }
    pub fn tuning_cents(&self) -> f64 {
        self.tuning_cents
    }
    pub fn pan(&self) -> f64 {
        self.pan
    }
    pub fn stereo_balance(&self) -> f64 {
        self.stereo_balance
    }
    pub fn stereo_width(&self) -> f64 {
        self.stereo_width
    }
    pub fn stereo_position(&self) -> f64 {
        self.stereo_position
    }
    pub fn equalizer(&self) -> &[EqualizerBand] {
        &self.equalizer
    }
    pub fn filters(&self) -> &[ResonantFilter] {
        &self.filters
    }
    pub fn filter_order(&self) -> FilterOrder {
        self.filter_order
    }
}

/// A base SoundSettings body with authored declarations in wire order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SoundSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    processing: Option<Processing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    envelope: Option<Generator>,
    envelfos: Ordered<Generator>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modulation: Option<Modulation>,
    bindings: Vec<Binding>,
    event_connections: Vec<EnvelfoEventConnection>,
    #[serde(skip)]
    records: usize,
    #[serde(skip)]
    sampler: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTarget {
    pub unit: Unit,
    pub default_value: f64,
    pub duration: Option<Rational>,
    pub scope: Option<Scope>,
    pub minimum: TargetMinimum,
}

impl ResolvedTarget {
    pub fn validate_parameter(&self, parameter: &Parameter) -> Result<(), Error> {
        if parameter.unit() != self.unit || parameter.default_value() != self.default_value {
            return Err(invalid(
                "parameter unit and default must match the bound setting",
            ));
        }
        if self.scope.is_some_and(|scope| scope != parameter.scope()) {
            return Err(invalid(
                "Envelope parameter scope must match its definition",
            ));
        }
        self.minimum.validate(parameter.minimum())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetMinimum {
    Unrestricted,
    Nonnegative,
    Positive,
}

impl TargetMinimum {
    fn for_field(field: &str) -> Self {
        match field {
            "amplitude" => Self::Nonnegative,
            "resonance" | "bandwidth_octaves" | "q" => Self::Positive,
            _ => Self::Unrestricted,
        }
    }

    fn validate(self, minimum: f64) -> Result<(), Error> {
        match self {
            Self::Nonnegative if minimum < 0.0 => Err(invalid(
                "Modulation domain conflicts with the authored setting: requires a nonnegative domain",
            )),
            Self::Positive if minimum <= 0.0 => Err(invalid(
                "Modulation domain conflicts with the authored setting: requires a positive domain",
            )),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetResolution {
    Resolved(ResolvedTarget),
    UnresolvedGenerator { scope: Scope },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundValidation {
    pub unresolved_controls: Vec<Identifier>,
    pub generator_checks: BindingValidation,
}

impl SoundValidation {
    pub fn is_complete(&self) -> bool {
        self.unresolved_controls.is_empty()
            && self.generator_checks.unresolved_bindings().is_empty()
            && self.generator_checks.unresolved_connections().is_empty()
            && self.generator_checks.unresolved_targets().is_empty()
    }

    pub fn require_complete(&self) -> Result<(), Error> {
        if self.is_complete() {
            Ok(())
        } else {
            Err(invalid("sound settings need external context"))
        }
    }
}

impl SoundSettings {
    fn uses_signed_multiplier(&self, target: &Target) -> bool {
        self.sampler
            && matches!(
                (target.name().as_str(), target.parameter().as_str()),
                ("processing", "amplitude") | ("oscillator-pair", "depth_scale")
            )
    }

    pub(crate) fn records(&self) -> usize {
        self.records
    }

    pub fn processing(&self) -> &Processing {
        static DEFAULT: std::sync::LazyLock<Processing> =
            std::sync::LazyLock::new(Processing::default);
        self.processing.as_ref().unwrap_or(&DEFAULT)
    }
    pub fn envelope(&self) -> Option<&Generator> {
        self.envelope.as_ref()
    }
    pub fn amplitude_stage_controls(&self) -> &[EnvelopeStageControls] {
        match self.envelope().map(Generator::body) {
            Some(Body::Envelope(value)) => value.stage_controls(),
            _ => &[],
        }
    }

    pub(crate) fn modulation_stage_controls(&self) -> impl Iterator<Item = &EnvelopeStageControls> {
        self.envelfos()
            .iter()
            .flat_map(|(_, generator)| match generator.body() {
                Body::Envelope(value) => value.stage_controls(),
                _ => &[],
            })
    }

    fn stage_control_names(&self) -> impl Iterator<Item = &Identifier> {
        self.amplitude_stage_controls()
            .iter()
            .chain(self.modulation_stage_controls())
            .flat_map(|stage| {
                stage
                    .duration_depths
                    .keys()
                    .chain(stage.target_depths.keys())
                    .collect::<BTreeSet<_>>()
            })
    }

    pub fn envelfos(&self) -> &[(Identifier, Generator)] {
        &self.envelfos.0
    }
    pub fn modulation(&self) -> &Modulation {
        static DEFAULT: std::sync::LazyLock<Modulation> =
            std::sync::LazyLock::new(Modulation::default);
        self.modulation.as_ref().unwrap_or(&DEFAULT)
    }
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub(crate) fn callback_key_pressure_bindings(&self) -> impl Iterator<Item = &ControlBinding> {
        self.bindings.iter().filter_map(|binding| match binding {
            Binding::Control(b)
                if b.callback().is_some()
                    && self.modulation().sources().iter().any(|source| {
                        source.name() == b.name() && source.scope() == SourceScope::Trigger
                    }) =>
            {
                Some(b)
            }
            _ => None,
        })
    }
    pub fn event_connections(&self) -> &[EnvelfoEventConnection] {
        &self.event_connections
    }

    pub fn resolve_target(&self, target: &Target) -> Result<TargetResolution, Error> {
        let name = target.name().as_str();
        let field = target.parameter().as_str();
        if name == "modal_bank" {
            let facts = self
                .processing()
                .modal_bank()
                .and_then(|b| b.resolve_target(field))
                .ok_or_else(|| unknown(target))?;
            return Ok(TargetResolution::Resolved(ResolvedTarget {
                unit: facts.unit,
                default_value: facts.default_value,
                duration: None,
                scope: Some(Scope::Voice),
                minimum: TargetMinimum::Unrestricted,
            }));
        }
        if self.sampler && matches!(name, "wavetable" | "granular") {
            let (unit, low, high) = match (name, field) {
                ("wavetable", "scan") | ("granular", "position" | "freeze") => {
                    (Unit::Ratio, 0.0, 1.0)
                }
                ("granular", "duration_seconds") => (Unit::Seconds, 0.001, 2.0),
                ("granular", "density_hz") => (Unit::Hz, 0.1, 1000.0),
                _ => return Err(unknown(target)),
            };
            let parameter = self
                .modulation()
                .parameters()
                .iter()
                .find(|p| p.target() == target)
                .ok_or_else(|| unknown(target))?;
            if parameter.minimum() < low || parameter.maximum() > high {
                return Err(invalid("sampler source parameter outside domain"));
            }
            return Ok(TargetResolution::Resolved(ResolvedTarget {
                unit,
                default_value: parameter.default_value(),
                duration: None,
                scope: Some(Scope::Voice),
                minimum: TargetMinimum::Unrestricted,
            }));
        }
        if self.sampler && name == "oscillator-pair" {
            let (unit, default_value) = match field {
                "detune_cents" => (Unit::Cents, 0.0),
                "depth_scale" => (Unit::Ratio, 1.0),
                _ => return Err(unknown(target)),
            };
            return Ok(TargetResolution::Resolved(ResolvedTarget {
                unit,
                default_value,
                duration: None,
                scope: Some(Scope::Voice),
                minimum: TargetMinimum::Unrestricted,
            }));
        }
        if route_depth_name(target).is_some() {
            let parameter = self
                .modulation()
                .parameters()
                .iter()
                .find(|&p| p.target() == target)
                .ok_or_else(|| unknown(target))?;
            return Ok(TargetResolution::Resolved(ResolvedTarget {
                unit: Unit::Ratio,
                default_value: parameter.default_value(),
                duration: None,
                scope: Some(Scope::Voice),
                minimum: TargetMinimum::Unrestricted,
            }));
        }
        let p = self.processing();
        let ordinary = match name {
            "processing" => match field {
                "amplitude" => Some((Unit::Ratio, 1.0)),
                "volume_db" => Some((Unit::Db, p.volume_db)),
                "tuning_cents" => Some((Unit::Cents, p.tuning_cents)),
                "pan" => Some((Unit::Normalized, p.pan)),
                "stereo_balance" => Some((Unit::Normalized, p.stereo_balance)),
                "stereo_width" => Some((Unit::Normalized, p.stereo_width)),
                "stereo_position" => Some((Unit::Normalized, p.stereo_position)),
                _ => None,
            },
            _ if name.starts_with("eq-") => p
                .equalizer
                .iter()
                .find(|b| b.name.as_str() == &name[3..])
                .and_then(|b| match field {
                    "gain_db" => Some((Unit::Db, b.gain_db)),
                    "frequency_hz" => Some((Unit::Hz, b.frequency_hz)),
                    "resonance" => b.resonance.map(|v| (Unit::Ratio, v)),
                    "bandwidth_octaves" => b.bandwidth_octaves.map(|v| (Unit::Ratio, v)),
                    _ => None,
                }),
            _ if name.starts_with("filter-") => p
                .filters
                .iter()
                .find(|f| f.name.as_str() == &name[7..])
                .and_then(|f| match field {
                    "cutoff_hz" => Some((Unit::Hz, f.cutoff_hz)),
                    "q" => Some((Unit::Ratio, f.q)),
                    _ => None,
                }),
            _ => None,
        };
        if let Some((unit, default_value)) = ordinary {
            return Ok(TargetResolution::Resolved(ResolvedTarget {
                unit,
                default_value,
                duration: None,
                scope: None,
                minimum: if self.uses_signed_multiplier(target) {
                    TargetMinimum::Unrestricted
                } else {
                    TargetMinimum::for_field(field)
                },
            }));
        }
        let generator = if name == "envelope" {
            self.envelope.as_ref()
        } else {
            self.named_generator(name)
        }
        .ok_or_else(|| unknown(target))?;
        let settings = generator.settings();
        let scope = settings.scope();
        let body = match generator.body() {
            Body::Reference(_) => return Ok(TargetResolution::UnresolvedGenerator { scope }),
            Body::Lfo(lfo) if target.lfo_name().is_some() => {
                let Rate::Literal(rate) = lfo.rate() else {
                    return Err(invalid("LFO parameter targets require a materialized rate"));
                };
                if scope != Scope::Voice
                    || settings.clock() != Clock::Seconds
                    || settings.position_driver() != PositionDriver::Elapsed
                {
                    return Err(invalid(
                        "LFO targets require a voice LFO on a seconds clock with elapsed position",
                    ));
                }
                if !lfo.markers().is_empty() {
                    return Err(invalid(
                        "LFOs targeted by rate or depth modulation cannot have markers",
                    ));
                }
                let (unit, default_value) = match field {
                    "rate" => (Unit::Hz, rate.to_f64()),
                    _ => (Unit::Ratio, lfo.depth()),
                };
                return Ok(TargetResolution::Resolved(ResolvedTarget {
                    unit,
                    default_value,
                    duration: None,
                    scope: Some(scope),
                    minimum: TargetMinimum::Nonnegative,
                }));
            }
            Body::Envelope(body) => body,
            _ => return Err(unknown(target)),
        };
        let (phase, address) = field.split_once('-').ok_or_else(|| unknown(target))?;
        let (index, parameter) = address.split_once('-').ok_or_else(|| unknown(target))?;
        let position = index
            .parse::<usize>()
            .ok()
            .filter(|v| v.to_string() == index)
            .ok_or_else(|| unknown(target))?;
        let segment = match phase {
            "on" => body.segments().get(position),
            "release" => body.release().get(position),
            _ => None,
        }
        .ok_or_else(|| unknown(target))?;
        let (unit, default_value, duration) = match (parameter, segment) {
            ("duration", EnvelopeSegment::Definite(segment)) => {
                let duration = segment.duration();
                let unit = match generator.settings().clock() {
                    Clock::Seconds => Unit::Seconds,
                    Clock::Beats => Unit::Beats,
                };
                (unit, duration.to_f64(), Some(duration))
            }
            ("time_constant", EnvelopeSegment::Approach(segment)) => {
                (Unit::Seconds, segment.time_constant(), None)
            }
            ("duration", _) => return Err(invalid("segment duration cannot be modulated")),
            _ => return Err(unknown(target)),
        };
        Ok(TargetResolution::Resolved(ResolvedTarget {
            unit,
            default_value,
            duration,
            scope: Some(scope),
            minimum: TargetMinimum::Unrestricted,
        }))
    }

    fn named_generator(&self, target_name: &str) -> Option<&Generator> {
        let name = target_name.strip_prefix("envelfo-")?;
        self.envelfos
            .0
            .iter()
            .find_map(|(id, value)| (id.as_str() == name).then_some(value))
    }

    /// Resolve engine-owned addresses before falling back to shared settings.
    pub fn resolve_target_with(
        &self,
        target: &Target,
        engine: impl FnOnce(&Target) -> Option<ResolvedTarget>,
    ) -> Result<TargetResolution, Error> {
        match engine(target) {
            Some(facts) => Ok(TargetResolution::Resolved(facts)),
            None => self.resolve_target(target),
        }
    }

    /// Validate supplied instrument controls and report obligations in declaration order.
    pub fn validate_context(
        &self,
        controls: Option<&BTreeMap<Identifier, ControlDeclaration>>,
        limits: PreparationLimits,
    ) -> Result<SoundValidation, Error> {
        self.validate_context_with_targets(controls, limits, |_| None)
    }

    /// Validate a settings layer with the owning engine's authored target facts.
    pub fn validate_context_with_targets(
        &self,
        controls: Option<&BTreeMap<Identifier, ControlDeclaration>>,
        limits: PreparationLimits,
        engine: impl Fn(&Target) -> Option<ResolvedTarget>,
    ) -> Result<SoundValidation, Error> {
        if !self.sampler && self.modulation_stage_controls().next().is_some() {
            return Err(invalid(
                "Modulation envelope stage controls require a sampler",
            ));
        }
        if !self.sampler && self.callback_key_pressure_bindings().next().is_some() {
            return Err(invalid("Callback key pressure requires a sampler"));
        }
        if !self.amplitude_stage_controls().is_empty()
            && self
                .modulation()
                .parameters()
                .iter()
                .any(|parameter| parameter.target().name().as_str() == "envelope")
        {
            return Err(invalid(
                "Stage controls cannot use latched envelope duration modulation",
            ));
        }
        limits.check_records(
            self.records
                .checked_add(controls.map_or(0, BTreeMap::len))
                .ok_or(Error::ArithmeticRange)?,
        )?;
        let mut generator_checks = validate_available_bindings(
            self.modulation(),
            &self.bindings,
            controls,
            &self.envelfos.0.iter().cloned().collect(),
            &self.event_connections,
            limits,
        )?;
        if self
            .bindings
            .iter()
            .any(|b| matches!(b, Binding::Follower(_)))
        {
            return Err(invalid("follower bindings require an effect graph"));
        }
        let mut outstanding = Vec::new();
        for parameter in self.modulation().parameters() {
            let target = parameter.target();
            if target.name().as_str() == "modal_bank" {
                let bank = self
                    .processing()
                    .modal_bank()
                    .ok_or_else(|| unknown(target))?;
                for value in [parameter.minimum(), parameter.maximum()] {
                    bank.check(target.parameter().as_str(), value)?;
                }
            }
            if target.name().as_str() == "oscillator-pair"
                && target.parameter().as_str() == "detune_cents"
                && (parameter.minimum() < -120000.0 || parameter.maximum() > 120000.0)
            {
                return Err(invalid(
                    "Oscillator pair detune adjustment exceeds 120000 cents",
                ));
            }
            match self.resolve_target_with(target, &engine)? {
                TargetResolution::Resolved(value) => value.validate_parameter(parameter)?,
                TargetResolution::UnresolvedGenerator { scope } => {
                    if scope != parameter.scope() {
                        return Err(invalid("Envelfo parameter scope must match its use"));
                    }
                    TargetMinimum::for_field(target.parameter().as_str())
                        .validate(parameter.minimum())?;
                    outstanding.push(target.clone());
                }
            }
            if target.lfo_name().is_some() {
                let expected = if target.parameter().as_str() == "rate" {
                    Unit::Hz
                } else {
                    Unit::Ratio
                };
                if parameter.unit() != expected {
                    return Err(invalid("LFO rate uses Hz and depth uses a ratio"));
                }
                if parameter.scope() != Scope::Voice || parameter.minimum() < 0.0 {
                    return Err(invalid(
                        "LFO parameters require voice scope and nonnegative bounds",
                    ));
                }
                if target.parameter().as_str() == "depth" {
                    let maximum = match self
                        .named_generator(target.name().as_str())
                        .map(Generator::body)
                    {
                        Some(Body::Lfo(lfo)) => 1.0 - lfo.center().abs(),
                        _ => 1.0,
                    };
                    if parameter.maximum() > maximum {
                        return Err(invalid("LFO depth exceeds the range about the center"));
                    }
                }
            }
        }
        let event_sources: BTreeSet<_> = self
            .bindings
            .iter()
            .filter_map(|b| match b {
                Binding::Event(b) => Some(b.name()),
                _ => None,
            })
            .collect();
        let control_sources: BTreeSet<_> = self
            .bindings
            .iter()
            .filter_map(|b| match b {
                Binding::Control(b) => Some(b.name()),
                _ => None,
            })
            .collect();
        for route in self.modulation().routes() {
            if route.operation() == Operation::Multiply
                && !self.uses_signed_multiplier(route.target())
                && route.points().iter().any(|p| p.amount() < 0.0)
            {
                return Err(invalid("sound processing multipliers must be nonnegative"));
            }
            let name = route.target().name().as_str();
            if route.target().lfo_name().is_some() {
                if !event_sources.contains(route.source())
                    && !control_sources.contains(route.source())
                {
                    return Err(invalid(
                        "LFO parameters require control, key or velocity bindings",
                    ));
                }
            } else if (name == "envelope" || name.starts_with("envelfo-"))
                && !event_sources.contains(route.source())
            {
                return Err(invalid(
                    "Envelope parameters require key or velocity latching",
                ));
            }
        }
        self.validate_route_depths(&control_sources)?;
        generator_checks.unresolved_targets = outstanding;
        let mut unresolved_controls: Vec<_> = if controls.is_none() {
            self.bindings
                .iter()
                .filter_map(|b| match b {
                    Binding::Control(b) => Some(b.control().clone()),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.sampler {
            for name in self.stage_control_names() {
                if let Some(controls) = controls {
                    let declaration = controls.get(name).ok_or_else(|| {
                        invalid(&format!(
                            "Unknown envelope stage control: {}",
                            name.as_str()
                        ))
                    })?;
                    if declaration.polarity() != Polarity::Unipolar {
                        return Err(invalid(&format!(
                            "Envelope stage control must be unipolar: {}",
                            name.as_str()
                        )));
                    }
                } else {
                    unresolved_controls.push(name.clone());
                }
            }
        }
        Ok(SoundValidation {
            unresolved_controls,
            generator_checks,
        })
    }

    fn validate_route_depths(&self, control_sources: &BTreeSet<&Identifier>) -> Result<(), Error> {
        let definition = self.modulation();
        let depths: BTreeMap<_, _> = definition
            .parameters()
            .iter()
            .filter_map(|p| route_depth_name(p.target()).map(|name| (p.target(), (name, p))))
            .collect();
        if depths.is_empty() {
            return Ok(());
        }
        let routes: BTreeMap<_, _> = definition
            .routes()
            .iter()
            .map(|r| (r.name().as_str(), r))
            .collect();
        let parameters: BTreeMap<_, _> = definition
            .parameters()
            .iter()
            .map(|p| (p.target(), p))
            .collect();
        let generators: BTreeMap<_, _> = self.envelfos().iter().map(|(n, g)| (n, g)).collect();
        let bound_generators: BTreeMap<_, _> = self
            .bindings()
            .iter()
            .filter_map(|b| match b {
                Binding::Generator(b) => generators.get(b.reference()).map(|g| (b.name(), *g)),
                _ => None,
            })
            .collect();
        let mut bounds: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for route in definition.routes() {
            if !depths.contains_key(route.target()) {
                continue;
            }
            if !control_sources.contains(route.source()) {
                return Err(invalid("Route depth requires control bindings"));
            }
            let amounts = route.points().iter().map(|p| p.amount());
            let lower = amounts.clone().fold(f64::INFINITY, f64::min);
            let upper = amounts.fold(f64::NEG_INFINITY, f64::max);
            bounds
                .entry(route.target())
                .or_default()
                .push((route.operation(), [lower, upper]));
        }
        for (target, (name, depth)) in depths {
            if depth.scope() != Scope::Voice || depth.minimum() < -1.0 || depth.maximum() > 1.0 {
                return Err(invalid(
                    "Route depth requires voice scope and bounds within [-1, 1]",
                ));
            }
            let route = routes
                .get(name)
                .filter(|r| {
                    parameters[r.target()].scope() == Scope::Voice
                        && is_sampler_direct_target(r.target())
                })
                .ok_or_else(|| {
                    invalid("Route depth requires a voice pitch, amplitude, spatial, filter cutoff or Q, or equalizer frequency, gain, or bandwidth route")
                })?;
            let linear_amplitude = route.target().name().as_str() == "processing"
                && route.target().parameter().as_str() == "amplitude"
                && route.operation() == Operation::Multiply
                && route.interpolation() == Interpolation::Linear;
            if !bound_generators.get(route.source()).is_some_and(|g| {
                (matches!(g.body(), Body::Envelope(_))
                    || matches!(g.body(), Body::Lfo(lfo) if lfo.center() == 0.0)
                    || matches!(g.body(), Body::Patch(_)) && linear_amplitude)
                    && g.settings().scope() == Scope::Voice
                    && g.settings().clock() == Clock::Seconds
                    && g.settings().position_driver() == PositionDriver::Elapsed
            }) {
                return Err(invalid(
                    "Route depth requires a centered voice LFO, a voice envelope, or a linear amplitude voice patch on a seconds clock",
                ));
            }
            let bounds = bounds.get(target).map_or(&[][..], Vec::as_slice);
            if bounds.iter().any(|(op, _)| *op == Operation::Multiply) {
                if !linear_amplitude
                    || bounds
                        .iter()
                        .any(|(op, [low, _])| *op != Operation::Multiply || *low < 0.0)
                {
                    return Err(invalid(
                        "Multiplicative route depth requires nonnegative control factors on a linear amplitude route",
                    ));
                }
                for i in 0..2 {
                    let extreme = depth.default_value()
                        * bounds.iter().map(|(_, pair)| pair[i]).product::<f64>();
                    if !(depth.minimum()..=depth.maximum()).contains(&extreme) {
                        return Err(invalid(
                            "Route depth control range exceeds its declared domain",
                        ));
                    }
                }
                continue;
            }
            if bounds
                .iter()
                .flat_map(|(_, pair)| pair)
                .any(|v| v.abs() > 2.0)
            {
                return Err(invalid(
                    "Route depth control range exceeds its declared domain",
                ));
            }
            let mut partials = vec![0.0; bounds.len()];
            for (i, limit) in [depth.minimum(), depth.maximum()].into_iter().enumerate() {
                let mut count = 0;
                for (_, bound) in bounds {
                    let amount = if i == 0 {
                        bound[0].min(0.0)
                    } else {
                        bound[1].max(0.0)
                    };
                    add_partial(&mut partials, &mut count, amount)
                        .map_err(|_| Error::ArithmeticRange)?;
                }
                let extreme = depth.default_value()
                    + sum_partials(&partials[..count]).map_err(|_| Error::ArithmeticRange)?;
                if (i == 0 && extreme < limit) || (i == 1 && extreme > limit) {
                    return Err(invalid(
                        "Route depth control range exceeds its declared domain",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn decode<'de, D: Deserializer<'de>>(
        d: D,
        limits: PreparationLimits,
    ) -> Result<Self, D::Error> {
        Self::decode_with_targets(d, limits, false, |_| None)
    }

    pub(crate) fn decode_with_targets<'de, D: Deserializer<'de>>(
        d: D,
        limits: PreparationLimits,
        sampler: bool,
        engine: impl Fn(&Target) -> Option<ResolvedTarget>,
    ) -> Result<Self, D::Error> {
        SoundWire::deserialize(d)?
            .prepare(limits, None, sampler, engine)
            .map_err(serde::de::Error::custom)
    }
}

/// Return the consumer route ID of a sampler route depth address.
pub fn route_depth_name(target: &Target) -> Option<&str> {
    if target.parameter().as_str() == "depth" {
        return target.name().as_str().strip_prefix("route-");
    }
    None
}

impl<'de> Deserialize<'de> for SoundSettings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::decode(d, PreparationLimits::default())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SoundWire {
    #[serde(deserialize_with = "processing")]
    processing: Option<Processing>,
    pub(crate) envelope: Option<serde_json::Value>,
    envelfos: Ordered<RootWire>,
    #[serde(deserialize_with = "modulation")]
    modulation: Option<ModulationDefinition>,
    bindings: Vec<Binding>,
    event_connections: Vec<EnvelfoEventConnection>,
}

impl SoundWire {
    pub(crate) fn omit_empty_modulation(&mut self) {
        if self
            .modulation
            .as_ref()
            .is_some_and(ModulationDefinition::is_empty)
        {
            self.modulation = None;
        }
    }

    pub(crate) fn prepare(
        self,
        limits: PreparationLimits,
        controls: Option<&BTreeMap<Identifier, ControlDeclaration>>,
        sampler: bool,
        engine: impl Fn(&Target) -> Option<ResolvedTarget>,
    ) -> Result<SoundSettings, Error> {
        let data = serde_json::to_value(&self).map_err(|error| invalid(&error.to_string()))?;
        let records = envelfo::preparation_records(&data, limits)?;
        let envelope = self.envelope.map(|value| {
            let generator = RootWire::envelope(value)?;
            if !matches!(generator.body(), Body::Envelope(body) if body.polarity() == Polarity::Unipolar)
                || generator.settings().scope() != Scope::Voice {
                return Err(invalid("amplitude Envelope requires voice scope and unipolar levels"));
            }
            Ok(generator)
        }).transpose()?;
        let value = SoundSettings {
            processing: self.processing,
            envelope,
            envelfos: Ordered(
                self.envelfos
                    .0
                    .into_iter()
                    .map(|(name, raw)| Ok((name, raw.prepare()?)))
                    .collect::<Result<_, Error>>()?,
            ),
            modulation: self
                .modulation
                .map(|m| m.prepare(limits.max_records()))
                .transpose()?,
            bindings: self.bindings,
            event_connections: self.event_connections,
            records,
            sampler,
        };
        // The enclosing instrument has already budgeted its shared controls.
        let context_limits =
            PreparationLimits::new(limits.max_records() + controls.map_or(0, BTreeMap::len))?;
        value.validate_context_with_targets(controls, context_limits, engine)?;
        Ok(value)
    }
}

fn unknown(target: &Target) -> Error {
    invalid(&format!(
        "unknown local parameter: {}.{}",
        target.name().as_str(),
        target.parameter().as_str()
    ))
}

fn default_q() -> f64 {
    1.0 / 2.0_f64.sqrt()
}
fn one_stage() -> u8 {
    1
}
fn minimum_hz() -> f64 {
    1.0
}
fn nyquist_ratio() -> f64 {
    0.999
}

fn filter_stages<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(d)?;
    if matches!(value, 1 | 2) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("filter stages must be 1 or 2"))
    }
}
fn filter_nyquist<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    if value > 0.0 && value < 1.0 {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "Nyquist ratio must be between zero and one",
        ))
    }
}
fn tolerance<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FilterTolerance>, D::Error> {
    FilterTolerance::deserialize(d).map(Some)
}
fn processing<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Processing>, D::Error> {
    Processing::deserialize(d).map(Some)
}
fn modulation<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ModulationDefinition>, D::Error> {
    ModulationDefinition::deserialize(d).map(Some)
}
fn equalizer<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<EqualizerBand>, D::Error> {
    let values = Vec::<EqualizerBand>::deserialize(d)?;
    if values
        .iter()
        .map(|b| &b.name)
        .collect::<BTreeSet<_>>()
        .len()
        != values.len()
    {
        return Err(serde::de::Error::custom("duplicate EQ band name"));
    }
    Ok(values)
}
fn filters<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ResonantFilter>, D::Error> {
    let values = Vec::<ResonantFilter>::deserialize(d)?;
    if values
        .iter()
        .map(|f| &f.name)
        .collect::<BTreeSet<_>>()
        .len()
        != values.len()
    {
        return Err(serde::de::Error::custom("duplicate filter name"));
    }
    Ok(values)
}

fn finite_number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::finite(f64::deserialize(d)?).map_err(serde::de::Error::custom)
}
fn positive<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    require_positive(finite_number(d)?)
}
fn hertz<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    require_positive(quantity::deserialize_scalar(d, "hz")?)
}
fn positive_db<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    require_positive(quantity::deserialize_scalar(d, "db")?)
}
fn decibels<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "db")
}
fn cents<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "cents")
}
fn require_positive<E: serde::de::Error>(value: f64) -> Result<f64, E> {
    if value > 0.0 {
        Ok(value)
    } else {
        Err(E::custom("expected a positive scalar"))
    }
}
