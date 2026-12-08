//! Portable channel routes and sampler pan laws.

use super::processing::{Binding, Processing, SoundSettings};
use crate::{envelfo::Body, error::Error, modulation::Operation, quantity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PanLaw {
    #[default]
    Native,
    Sfizz,
}

impl PanLaw {
    pub(crate) fn validate_sampler_spatial(
        self,
        instrument: &SoundSettings,
        slot: &SoundSettings,
    ) -> Result<(), Error> {
        for target in SpatialTarget::ALL {
            let (instrument_low, instrument_high) = spatial_bounds(instrument, target)?;
            let (slot_low, slot_high) = spatial_bounds(slot, target)?;
            let low = quantity::finite(instrument_low - target.neutral() + slot_low)?;
            let high = quantity::finite(instrument_high - target.neutral() + slot_high)?;
            if self == Self::Native && (low < -1.0 || high > 1.0) {
                return Err(invalid(format!(
                    "combined {} range [{low}, {high}] exceeds [-1, 1]",
                    target.parameter()
                )));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialTarget {
    Pan,
    StereoBalance,
    StereoWidth,
    StereoPosition,
}

impl SpatialTarget {
    pub(super) const ALL: [Self; 4] = [
        Self::Pan,
        Self::StereoBalance,
        Self::StereoWidth,
        Self::StereoPosition,
    ];

    fn neutral(self) -> f64 {
        if self == Self::StereoWidth { 1.0 } else { 0.0 }
    }

    fn base(self, processing: &Processing) -> f64 {
        match self {
            Self::Pan => processing.pan(),
            Self::StereoBalance => processing.stereo_balance(),
            Self::StereoWidth => processing.stereo_width(),
            Self::StereoPosition => processing.stereo_position(),
        }
    }

    fn parameter(self) -> &'static str {
        match self {
            Self::Pan => "pan",
            Self::StereoBalance => "stereo_balance",
            Self::StereoWidth => "stereo_width",
            Self::StereoPosition => "stereo_position",
        }
    }

    pub(super) fn is_active(self, settings: &SoundSettings) -> bool {
        self.base(settings.processing()) != self.neutral()
            || settings.modulation().routes().iter().any(|route| {
                route.target().name().as_str() == "processing"
                    && route.target().parameter().as_str() == self.parameter()
            })
    }

    pub(super) fn validate_routes(
        self,
        inputs: &[String],
        outputs: &[String],
        routes: &[ChannelRoute],
    ) -> Result<(), Error> {
        let expected_inputs = match self {
            Self::Pan => &["mono"][..],
            _ => &["left", "right"][..],
        };
        let name = self.parameter();
        let stereo_output = outputs.len() >= 2 && outputs.len() % 2 == 0;
        if inputs != expected_inputs || !stereo_output {
            return Err(invalid(format!(
                "{name} requires its native layout and stereo output"
            )));
        }
        if self.pair_start(outputs, routes).is_none() {
            return Err(invalid(format!(
                "{name} requires the canonical channel map"
            )));
        }
        Ok(())
    }

    pub(super) fn pair_start(self, outputs: &[String], routes: &[ChannelRoute]) -> Option<usize> {
        let [left, right] = routes else {
            return None;
        };
        let (inputs, gain) = match self {
            Self::Pan => (["mono", "mono"], FRAC_1_SQRT_2),
            _ => (["left", "right"], 1.0),
        };
        if outputs.len() % 2 != 0
            || routes
                .iter()
                .zip(inputs)
                .any(|(route, input)| route.input != input || route.gain != gain)
        {
            return None;
        }
        outputs
            .chunks_exact(2)
            .position(|pair| pair[0] == left.output && pair[1] == right.output)
            .map(|index| 2 * index)
    }
}

/// Conservative range of a pan or balance parameter in one settings layer.
///
/// Materialize generator references before using these bounds for playback.
/// A delayed or fading inline LFO includes the neutral value of each route.
pub fn spatial_bounds(
    settings: &SoundSettings,
    target: SpatialTarget,
) -> Result<(f64, f64), Error> {
    let base = target.base(settings.processing());
    let fading: BTreeSet<_> = settings
        .envelfos()
        .iter()
        .filter_map(|(name, generator)| match generator.body() {
            Body::Lfo(lfo) if lfo.delay().numerator() != 0 || lfo.fade_in().numerator() != 0 => {
                Some(name)
            }
            _ => None,
        })
        .collect();
    let weighted: BTreeSet<_> = settings
        .bindings()
        .iter()
        .filter_map(|binding| match binding {
            Binding::Generator(binding) if fading.contains(binding.reference()) => {
                Some(binding.name())
            }
            _ => None,
        })
        .collect();
    let mut low = base;
    let mut high = base;
    let mut multipliers = Vec::new();
    for route in settings.modulation().routes().iter().filter(|route| {
        route.target().name().as_str() == "processing"
            && route.target().parameter().as_str() == target.parameter()
    }) {
        let neutral = match route.operation() {
            Operation::Add => 0.0,
            Operation::Multiply => 1.0,
        };
        let amounts = route
            .points()
            .iter()
            .map(|point| point.amount())
            .chain(weighted.contains(route.source()).then_some(neutral));
        let (minimum, maximum) = amounts.fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(minimum, maximum), amount| (minimum.min(amount), maximum.max(amount)),
        );
        match route.operation() {
            Operation::Add => {
                low = quantity::finite(low + minimum)?;
                high = quantity::finite(high + maximum)?;
            }
            Operation::Multiply => multipliers.push((minimum, maximum)),
        }
    }
    for (minimum, maximum) in multipliers {
        let bounds = [low * minimum, low * maximum, high * minimum, high * maximum];
        low = quantity::finite(bounds.into_iter().fold(f64::INFINITY, f64::min))?;
        high = quantity::finite(bounds.into_iter().fold(f64::NEG_INFINITY, f64::max))?;
    }
    Ok((low, high))
}

/// Validate the composed native-law positions for both axes.
pub fn validate_sampler_spatial(
    instrument: &SoundSettings,
    slot: &SoundSettings,
) -> Result<(), Error> {
    PanLaw::Native.validate_sampler_spatial(instrument, slot)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelRoute {
    pub input: String,
    pub output: String,
    pub gain: f64,
}

/// Absolute stereo gains for a mono pan or stereo balance position.
pub fn pan_gains(position: f64, law: PanLaw, stereo: bool) -> Result<[f64; 2], Error> {
    let position = if law == PanLaw::Sfizz && position.is_finite() {
        position.clamp(-1.0, 1.0)
    } else {
        position
    };
    if !(-1.0..=1.0).contains(&position) {
        return Err(invalid("pan position must be between -1 and 1"));
    }
    if stereo && law == PanLaw::Native {
        return Ok([1.0 - position.max(0.0), 1.0 + position.min(0.0)]);
    }
    let angle = (position + 1.0) * PI / 4.0;
    let left = if position == 1.0 { 0.0 } else { angle.cos() };
    let right = if position == -1.0 { 0.0 } else { angle.sin() };
    let compensation = match (law, stereo) {
        (PanLaw::Native, _) => 1.0,
        (PanLaw::Sfizz, true) => 10_f64.powf(6.0 / 20.0) / SQRT_2,
        (PanLaw::Sfizz, false) => 10_f64.powf(3.0 / 20.0),
    };
    Ok([left * compensation, right * compensation])
}

/// Stereo input/output coefficients for balance, width, then output position.
pub fn stereo_matrix(
    balance: f64,
    width: f64,
    position: f64,
    law: PanLaw,
) -> Result<[[f64; 2]; 2], Error> {
    let width = if law == PanLaw::Sfizz && width.is_finite() {
        width.clamp(-1.0, 1.0)
    } else {
        width
    };
    if !(-1.0..=1.0).contains(&width) {
        return Err(invalid("stereo width must be between -1 and 1"));
    }
    let [left, right] = pan_gains(balance, law, true)?;
    let [out_left, out_right] = if position == 0.0 {
        [1.0, 1.0]
    } else {
        let output = pan_gains(position, law, true)?;
        if law == PanLaw::Sfizz {
            let center = 10_f64.powf(6.0 / 20.0) / 2.0;
            output.map(|gain| gain / center)
        } else {
            output
        }
    };
    let angle = (width + 1.0) * PI / 4.0;
    let direct = if width == -1.0 { 0.0 } else { angle.sin() };
    let cross = if width == 1.0 { 0.0 } else { angle.cos() };
    Ok([
        [left * direct * out_left, left * cross * out_right],
        [right * cross * out_left, right * direct * out_right],
    ])
}

/// Resolve named routes into rows in input order and columns in output order.
pub fn channel_matrix(
    inputs: &[String],
    outputs: &[String],
    routes: &[ChannelRoute],
) -> Result<Vec<Vec<f64>>, Error> {
    check_layout(inputs)?;
    check_layout(outputs)?;
    let mut matrix = vec![vec![0.0; outputs.len()]; inputs.len()];
    let mut occupied = BTreeSet::new();
    for route in routes {
        let input = inputs
            .iter()
            .position(|name| name == &route.input)
            .ok_or_else(|| invalid("unknown route input channel"))?;
        let output = outputs
            .iter()
            .position(|name| name == &route.output)
            .ok_or_else(|| invalid("unknown route output channel"))?;
        if !occupied.insert((input, output)) {
            return Err(invalid("duplicate channel route"));
        }
        matrix[input][output] = quantity::finite(route.gain)?;
    }
    Ok(matrix)
}

/// Apply sampler pan to an explicit matrix for a supported stereo layout.
pub fn sampler_matrix(
    inputs: &[String],
    outputs: &[String],
    routes: &[ChannelRoute],
    law: PanLaw,
    pan: f64,
    balance: f64,
) -> Result<Vec<Vec<f64>>, Error> {
    let mut matrix = channel_matrix(inputs, outputs, routes)?;
    if outputs == ["left", "right"] {
        let gains = if inputs == ["mono"] {
            Some(pan_gains(pan, law, false)?.map(|gain| gain / FRAC_1_SQRT_2))
        } else if inputs == ["left", "right"] {
            Some(pan_gains(balance, law, true)?)
        } else {
            None
        };
        if let Some(gains) = gains {
            for row in &mut matrix {
                for (value, gain) in row.iter_mut().zip(gains) {
                    *value = quantity::finite(*value * gain)?;
                }
            }
        }
    }
    Ok(matrix)
}

pub(crate) fn check_layout(channels: &[String]) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    if channels.is_empty()
        || channels
            .iter()
            .any(|name| name.is_empty() || !seen.insert(name))
    {
        return Err(invalid(
            "channel layouts must contain distinct nonempty names",
        ));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
