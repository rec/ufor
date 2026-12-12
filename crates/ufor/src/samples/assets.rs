//! Resolve declared sample extents and timebases before using decoded audio.

use super::{
    playback::{Slice, SlotPlayback},
    processing::{BiquadCoefficients, Processing},
    routing::{
        ChannelRoute, PanLaw, SpatialTarget, check_layout, pan_gains, sampler_matrix, stereo_matrix,
    },
    slots::{Kind, PreparedSlots},
    source::{PreparedSource, SlotSource},
};
use crate::{
    assets::Asset,
    effects::topology::Topology,
    envelfo::PreparationLimits,
    error::Error,
    events::EventKind,
    identifier::Identifier,
    interface::{ParameterContract, ParameterExport, validate_parameter_exports},
    musical::header,
    synth::score::{AudioOutput, PerformanceInput, validate_instrument_ports},
    time::{Rate, Timebase, deserialize_frame},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Validated playback metadata for the output and all referenced assets.
#[derive(Debug, Clone)]
pub struct Inventory {
    output_rate: Rate,
    required: BTreeMap<String, AssetExtent>,
}

impl Inventory {
    pub(crate) fn decode(
        value: serde_json::Value,
        limits: PreparationLimits,
    ) -> Result<Self, Error> {
        let authored: Declaration =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        Self::prepare(authored, &[], limits)
    }

    pub(crate) fn decode_score(
        value: serde_json::Value,
        limits: PreparationLimits,
    ) -> Result<Self, Error> {
        let authored: SampleScoreWire =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        let body =
            ScoreBody::deserialize(&authored.body).map_err(|error| invalid(error.to_string()))?;
        authored.inventory(&body, limits)
    }

    fn prepare(
        authored: Declaration,
        slots: &[SlotRoute],
        limits: PreparationLimits,
    ) -> Result<Self, Error> {
        let records = 1 + authored.timebases.len() + authored.assets.len() + authored.slices.len();
        if records > limits.max_records() {
            return Err(Error::Limit("sample inventory records"));
        }
        if (authored.assets.is_empty() || authored.slices.is_empty())
            && !slots.iter().any(|slot| slot.source.generated.is_some())
        {
            return Err(invalid("Sample inventory requires assets and slices"));
        }
        check_layout(&authored.output.channels)?;
        let mut rates = BTreeMap::new();
        for timebase in &authored.timebases {
            if rates.insert(timebase.name(), timebase.rate()).is_some() {
                return Err(invalid("Duplicate timebase name"));
            }
        }
        let output_rate = *rates
            .get(&authored.output.timebase)
            .ok_or_else(|| invalid("Unknown audio timebase"))?;

        let mut assets = BTreeMap::new();
        for asset in &authored.assets {
            check_layout(&asset.audio.channels)?;
            let rate = *rates
                .get(&asset.audio.timebase)
                .ok_or_else(|| invalid("Unknown audio timebase"))?;
            if asset.audio.frames < 0 {
                return Err(invalid("Audio frame count must be nonnegative"));
            }
            let extent = AssetExtent {
                rate,
                frames: asset.audio.frames,
                channels: asset.audio.channels.len(),
            };
            if assets
                .insert(&asset.name, (extent, asset.audio.channels.as_slice()))
                .is_some()
            {
                return Err(invalid("Duplicate asset ID"));
            }
        }

        let mut slices = BTreeMap::new();
        let mut required = BTreeMap::new();
        for slice in &authored.slices {
            if slices.insert(slice.name(), slice.asset()).is_some() {
                return Err(invalid("Duplicate sample slice name"));
            }
            let (extent, _) = *assets.get(slice.asset()).ok_or_else(|| {
                invalid(format!("Unknown slice asset: {}", slice.asset().as_str()))
            })?;
            if slice.end_frame() > extent.frames {
                return Err(invalid("Slice exceeds native asset frames"));
            }
            required.insert(slice.asset().as_str().to_owned(), extent);
        }
        for slot in slots {
            let generated_channels;
            let channels: &[String] = if let Some(slice) = slot.source.file_slice()? {
                let asset = slices
                    .get(slice)
                    .ok_or_else(|| invalid(format!("Unknown slice: {}", slice.as_str())))?;
                assets[asset].1
            } else {
                let source = slot
                    .source
                    .generated
                    .as_ref()
                    .expect("validated generated slot");
                for name in source.source_slices() {
                    let asset = slices
                        .get(name)
                        .ok_or_else(|| invalid("unknown generated source slice"))?;
                    if assets[asset].1.len() != 1 {
                        return Err(invalid("generated source slices must be mono"));
                    }
                }
                generated_channels = source
                    .input_channels()
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>();
                &generated_channels
            };
            let mut routes = BTreeSet::new();
            if slot.channels.is_empty() {
                return Err(invalid("sample slot requires channel routes"));
            }
            for route in &slot.channels {
                if !channels.contains(&route.input)
                    || !authored.output.channels.contains(&route.output)
                {
                    return Err(invalid("Unknown channel in slot channel map"));
                }
                if !routes.insert((&route.input, &route.output)) {
                    return Err(invalid("duplicate slot channel route"));
                }
            }
        }
        Ok(Self {
            output_rate,
            required,
        })
    }

    /// Validate decoded shapes and return the rates for integer-rate playback.
    ///
    /// The decoded inventory must contain exactly the assets named by slices.
    /// Rates keep their declared denominator, even when reducible to an integer.
    pub fn integer_rates(
        &self,
        decoded_shapes: &BTreeMap<String, Vec<usize>>,
    ) -> Result<(i64, BTreeMap<String, i64>), Error> {
        let output_rate = self
            .output_rate
            .integer_hz()
            .ok_or_else(|| invalid("Sampler output rate must be an integer"))?;
        if !self.required.keys().eq(decoded_shapes.keys()) {
            return Err(invalid(
                "Decoded assets must match the referenced asset IDs",
            ));
        }
        let mut native_rates = BTreeMap::new();
        for (name, extent) in &self.required {
            let shape = decoded_shapes[name].as_slice();
            if !matches!(shape, [frames, channels] if i64::try_from(*frames) == Ok(extent.frames) && *channels == extent.channels)
            {
                return Err(invalid(format!(
                    "Decoded asset {name} does not match its frame/channel layout"
                )));
            }
            let rate = extent
                .rate
                .integer_hz()
                .ok_or_else(|| invalid("Sampler native rate must be an integer"))?;
            native_rates.insert(name.clone(), rate);
        }
        Ok((output_rate, native_rates))
    }
}

#[derive(Clone, Copy, Debug)]
struct AssetExtent {
    rate: Rate,
    frames: i64,
    channels: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioLayout {
    timebase: Identifier,
    channels: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioDescription {
    timebase: Identifier,
    channels: Vec<String>,
    #[serde(deserialize_with = "deserialize_frame")]
    frames: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InventoryAsset {
    name: Identifier,
    audio: AudioDescription,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    timebases: Vec<Timebase>,
    assets: Vec<InventoryAsset>,
    slices: Vec<Slice>,
    output: AudioLayout,
}

/// An authored version 4 sampler score and its validated preparation data.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct SampleInstrumentScore {
    wire: SampleScoreWire<Box<RawValue>>,
    #[serde(skip)]
    slots: Arc<PreparedSlots>,
    #[serde(skip)]
    inventory: Inventory,
    #[serde(skip)]
    pan_law: PanLaw,
    #[serde(skip)]
    effect_buses: Vec<EffectBus>,
    #[serde(skip)]
    slot_effect_mixes: BTreeMap<Identifier, SlotEffectMix>,
}

/// Static route gains and slot-before-instrument equalizer coefficients.
#[derive(Debug)]
pub struct SlotMix {
    pub routes: Vec<Vec<f64>>,
    pub equalizer: Vec<BiquadCoefficients>,
}

/// A shared stereo graph receiving post-pan slot sends.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectBus {
    pub name: Identifier,
    pub input_channels: [String; 2],
    pub graph: Value,
    pub returns: Vec<ChannelRoute>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectSend {
    pub bus: Identifier,
    pub gain: f64,
}

/// Direct gain applies only to the dry path, after the sends are taken.
#[derive(Clone, Debug)]
pub struct SlotEffectMix {
    pub direct_gain: f64,
    pub sends: Vec<EffectSend>,
}

impl SampleInstrumentScore {
    pub fn name(&self) -> &str {
        &self.wire.name
    }

    pub fn title(&self) -> &str {
        &self.wire.title
    }

    pub fn tags(&self) -> &[String] {
        &self.wire.tags
    }

    pub fn assets(&self) -> impl Iterator<Item = &Asset> {
        self.wire
            .assets
            .iter()
            .map(|declaration| &declaration.asset)
    }

    pub fn parameters(&self) -> &[ParameterExport] {
        &self.wire.parameters
    }

    pub(crate) fn parameter_contract(
        &self,
        export: &ParameterExport,
    ) -> Result<ParameterContract, Error> {
        let internal = self
            .slots
            .instrument_parameters()
            .iter()
            .find(|parameter| parameter.target() == export.binding())
            .ok_or_else(|| invalid("exported parameter requires a declared internal parameter"))?;
        ParameterContract::from(internal).narrow(export)
    }

    pub fn timebases(&self) -> &[Timebase] {
        &self.wire.timebases
    }

    pub fn input(&self) -> &PerformanceInput {
        &self.wire.inputs[0]
    }

    pub fn output(&self) -> &AudioOutput {
        &self.wire.outputs[0]
    }

    pub fn slots(&self) -> &PreparedSlots {
        &self.slots
    }

    pub fn into_slots(self) -> Arc<PreparedSlots> {
        self.slots
    }

    pub fn inventory(&self) -> &Inventory {
        &self.inventory
    }

    pub fn effect_buses(&self) -> &[EffectBus] {
        &self.effect_buses
    }

    pub fn slot_effect_mix(&self, slot: &Identifier) -> Option<&SlotEffectMix> {
        self.slot_effect_mixes.get(slot)
    }

    /// Resolve static rendering values at the declared output sample rate.
    pub fn prepare_slot_mixes(&self) -> Result<BTreeMap<Identifier, SlotMix>, Error> {
        let rate = self
            .inventory
            .output_rate
            .integer_hz()
            .ok_or_else(|| invalid("Sampler output rate must be an integer"))?
            as f64;
        let common = &self.slots.processing;
        let common_eq = static_equalizer(common, rate)?;
        let inputs: BTreeMap<_, _> = self
            .wire
            .assets
            .iter()
            .map(|asset| (asset.asset.name(), &asset.audio.channels))
            .collect();
        let outputs = &self.wire.outputs[0].stream.channels;
        self.slots
            .trace_slots
            .iter()
            .map(|(name, slot)| {
                let processing = &slot.processing;
                let mut equalizer = static_equalizer(processing, rate)?;
                equalizer.extend(common_eq.iter().copied());
                let authored = slot
                    .channels
                    .as_deref()
                    .map_err(|error| invalid(error.clone()))?;
                let pan = common.pan() + processing.pan();
                let generated_channels;
                let source_channels = match &slot.source {
                    PreparedSource::File { asset, .. } => inputs[asset].as_slice(),
                    PreparedSource::Generated(source) => {
                        generated_channels = source
                            .input_channels()
                            .iter()
                            .map(|name| (*name).to_owned())
                            .collect::<Vec<_>>();
                        &generated_channels
                    }
                };
                let balance = common.stereo_balance() + processing.stereo_balance();
                let mut routes = sampler_matrix(
                    source_channels,
                    outputs,
                    authored,
                    self.pan_law,
                    pan,
                    balance,
                )?;
                if let Some(axis) = self.slots.spatial_targets(name).next() {
                    let start = axis
                        .pair_start(outputs, authored)
                        .expect("prepared spatial target has a canonical pair");
                    if axis == SpatialTarget::Pan {
                        if outputs != &["left", "right"] {
                            routes[0][start..start + 2].copy_from_slice(&pan_gains(
                                pan,
                                self.pan_law,
                                false,
                            )?);
                        }
                    } else {
                        let width = common.stereo_width() - 1.0 + processing.stereo_width();
                        let position = common.stereo_position() + processing.stereo_position();
                        for (row, coefficients) in routes.iter_mut().zip(stereo_matrix(
                            balance,
                            width,
                            position,
                            self.pan_law,
                        )?) {
                            row[start..start + 2].copy_from_slice(&coefficients);
                        }
                    }
                }
                Ok((name.clone(), SlotMix { routes, equalizer }))
            })
            .collect()
    }

    pub(crate) fn decode_json(text: &str, limits: PreparationLimits) -> Result<Self, Error> {
        let wire: SampleScoreWire<Box<RawValue>> =
            serde_json::from_str(text).map_err(|error| invalid(error.to_string()))?;
        wire.prepare_raw(limits)
    }

    pub(crate) fn to_toml(&self) -> Result<toml::Value, Error> {
        #[derive(Deserialize)]
        struct BodyPlayback {
            slots: Vec<PlaybackOverride>,
        }
        #[derive(Deserialize)]
        struct PlaybackOverride {
            playback: Option<SlotPlayback>,
        }
        let authored: BodyPlayback = serde_json::from_str(self.wire.body.get())
            .map_err(|error| invalid(error.to_string()))?;
        let mut value =
            serde_json::to_value(&self.wire).map_err(|error| invalid(error.to_string()))?;
        if let Some(slots) = value["body"]["slots"].as_array_mut() {
            for (slot, authored) in slots.iter_mut().zip(authored.slots) {
                if let Some(playback) = authored.playback {
                    playback.check_toml()?;
                    slot["playback"] = serde_json::to_value(&playback)
                        .map_err(|error| invalid(error.to_string()))?;
                }
                if slot.get("envelope").is_some_and(Value::is_null) {
                    slot["envelope"] = Value::Bool(false);
                }
            }
        }
        crate::codec::toml_value(value, false)
    }
}

impl PartialEq for SampleInstrumentScore {
    fn eq(&self, other: &Self) -> bool {
        serde_json::to_string(&self.wire).expect("serializable sampler score")
            == serde_json::to_string(&other.wire).expect("serializable sampler score")
    }
}

impl<'de> Deserialize<'de> for SampleInstrumentScore {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        SampleScoreWire::<Value>::deserialize(d)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SampleScoreWire<Body = Value> {
    format: String,
    version: i64,
    #[serde(default = "sample_score_kind")]
    kind: String,
    name: String,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default)]
    parameters: Vec<ParameterExport>,
    timebases: Vec<Timebase>,
    inputs: [PerformanceInput; 1],
    outputs: [AudioOutput; 1],
    assets: Vec<ScoreAsset>,
    body: Body,
}

impl SampleScoreWire {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<SampleInstrumentScore, Error> {
        let body = to_raw_value(&self.body).map_err(|error| invalid(error.to_string()))?;
        SampleScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            name: self.name,
            title: self.title,
            tags: self.tags,
            description: self.description,
            parameters: self.parameters,
            timebases: self.timebases,
            inputs: self.inputs,
            outputs: self.outputs,
            assets: self.assets,
            body,
        }
        .prepare_raw(limits)
    }
}

impl SampleScoreWire<Box<RawValue>> {
    fn prepare_raw(self, limits: PreparationLimits) -> Result<SampleInstrumentScore, Error> {
        let body =
            serde_json::from_str(self.body.get()).map_err(|error| invalid(error.to_string()))?;
        let inventory = self.inventory(&body, limits)?;
        let slots = PreparedSlots::decode(self.body.get(), limits)?;
        if !self.inputs[0]
            .stream
            .kinds
            .contains(&EventKind::KeyPressure)
        {
            if slots.eligibility().requires_key_pressure_input() {
                return Err(invalid(
                    "key pressure conditions require a key_pressure input",
                ));
            }
            if slots.key_pressure_control.is_some() {
                return Err(invalid(
                    "key pressure control requires a key_pressure input",
                ));
            }
        }
        self.validate_spatial_routes(&body, &slots)?;
        self.validate_effect_mixes(&body, limits)?;
        let slot_effect_mixes = body
            .slots
            .into_iter()
            .filter(|slot| slot.direct_gain != 1.0 || !slot.sends.is_empty())
            .map(|slot| {
                (
                    slot.name,
                    SlotEffectMix {
                        direct_gain: slot.direct_gain,
                        sends: slot.sends,
                    },
                )
            })
            .collect();
        Ok(SampleInstrumentScore {
            wire: self,
            slots: Arc::new(slots),
            inventory,
            pan_law: body.pan_law,
            effect_buses: body.effect_buses,
            slot_effect_mixes,
        })
    }

    fn validate_effect_mixes(
        &self,
        body: &ScoreBody,
        limits: PreparationLimits,
    ) -> Result<(), Error> {
        let records = body
            .effect_buses
            .iter()
            .map(|bus| 1 + bus.returns.len())
            .sum::<usize>()
            + body
                .slots
                .iter()
                .map(|slot| slot.sends.len())
                .sum::<usize>();
        limits.check_records(records)?;
        let channels = &self.outputs[0].stream.channels;
        let mut names = BTreeSet::new();
        for bus in &body.effect_buses {
            if !names.insert(&bus.name) {
                return Err(invalid("duplicate effect bus ID"));
            }
            if bus.input_channels[0] == bus.input_channels[1]
                || bus
                    .input_channels
                    .iter()
                    .any(|channel| !channels.contains(channel))
            {
                return Err(invalid(
                    "effect bus needs two distinct declared input channels",
                ));
            }
            let graph = Topology::decode_sampler_bus(bus.graph.clone(), limits, &self.name)?;
            let mut routes = BTreeSet::new();
            if bus.returns.is_empty() {
                return Err(invalid("effect bus requires return routes"));
            }
            for route in &bus.returns {
                if !route.gain.is_finite()
                    || !channels.contains(&route.output)
                    || !graph
                        .output_channels()
                        .iter()
                        .any(|channel| channel.as_str() == route.input)
                {
                    return Err(invalid(
                        "effect bus return requires valid channels and a finite gain",
                    ));
                }
                if !routes.insert((&route.input, &route.output)) {
                    return Err(invalid("duplicate effect bus return route"));
                }
            }
        }
        for slot in &body.slots {
            if !slot.direct_gain.is_finite() || slot.direct_gain < 0.0 {
                return Err(invalid("slot direct gain must be finite and nonnegative"));
            }
            let mut sends = BTreeSet::new();
            for send in &slot.sends {
                if !send.gain.is_finite() || send.gain < 0.0 {
                    return Err(invalid("effect send gain must be finite and nonnegative"));
                }
                if !names.contains(&send.bus) {
                    return Err(invalid("unknown effect bus"));
                }
                if !sends.insert(&send.bus) {
                    return Err(invalid("duplicate slot effect send"));
                }
            }
        }
        Ok(())
    }
}

impl<Body> SampleScoreWire<Body> {
    fn inventory(&self, body: &ScoreBody, limits: PreparationLimits) -> Result<Inventory, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "instrument" {
            return Err(invalid("expected a recs version 4 sample instrument score"));
        }
        header(&self.name, &self.title, self.tags.clone())?;
        validate_parameter_exports(&self.parameters)?;
        if body.slots.is_empty() {
            return Err(invalid("sample instrument requires at least one slot"));
        }
        let [input] = &self.inputs;
        let [output] = &self.outputs;
        validate_instrument_ports(&self.timebases, input, output, Some(EventKind::KeyPressure))?;
        let mut assets = Vec::with_capacity(self.assets.len());
        for declaration in &self.assets {
            if !declaration.asset.location().is_finite_audio_source() {
                return Err(invalid(
                    "sample instruments require finite, seekable assets",
                ));
            }
            assets.push(InventoryAsset {
                name: declaration.asset.name().clone(),
                audio: declaration.audio.clone(),
            });
        }
        Inventory::prepare(
            Declaration {
                timebases: self.timebases.clone(),
                assets,
                slices: body.slices.clone(),
                output: AudioLayout {
                    timebase: output.stream.timebase.clone(),
                    channels: output.stream.channels.clone(),
                },
            },
            &body.slots,
            limits,
        )
    }

    fn validate_spatial_routes(
        &self,
        body: &ScoreBody,
        slots: &PreparedSlots,
    ) -> Result<(), Error> {
        let assets: BTreeMap<_, _> = self
            .assets
            .iter()
            .map(|asset| (asset.asset.name(), &asset.audio.channels))
            .collect();
        let slices: BTreeMap<_, _> = body
            .slices
            .iter()
            .map(|slice| (slice.name(), slice.asset()))
            .collect();
        for slot in &body.slots {
            let generated_channels;
            let inputs: &[String] = if let Some(slice) = slot.source.file_slice()? {
                assets[slices[slice]].as_slice()
            } else {
                generated_channels = slot
                    .source
                    .generated
                    .as_ref()
                    .expect("validated generated slot")
                    .input_channels()
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>();
                &generated_channels
            };
            for axis in slots.spatial_targets(&slot.name) {
                axis.validate_routes(inputs, &self.outputs[0].stream.channels, &slot.channels)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ScoreAsset {
    #[serde(flatten)]
    asset: Asset,
    audio: AudioDescription,
}

#[derive(Deserialize)]
struct ScoreBody {
    #[serde(default, rename = "kind")]
    _kind: Kind,
    #[serde(default)]
    pan_law: PanLaw,
    slices: Vec<Slice>,
    #[serde(default)]
    effect_buses: Vec<EffectBus>,
    slots: Vec<SlotRoute>,
}

fn static_equalizer(processing: &Processing, rate: f64) -> Result<Vec<BiquadCoefficients>, Error> {
    for filter in processing.filters() {
        let name = filter.name().as_str();
        let (minimum, maximum) = filter
            .cutoff_bounds(rate)
            .map_err(|_| invalid(format!("Filter {name}: invalid cutoff bounds")))?;
        if filter
            .boundary()
            .resolve(filter.cutoff_hz(), minimum, maximum)
            .is_none()
        {
            return Err(invalid(format!(
                "Filter {name}: invalid cutoff/Q at frame 0"
            )));
        }
    }
    processing
        .equalizer()
        .iter()
        .map(|band| band.biquad_coefficients(rate))
        .collect()
}

#[derive(Deserialize)]
struct SlotRoute {
    name: Identifier,
    #[serde(flatten)]
    source: SlotSource,
    channels: Vec<ChannelRoute>,
    #[serde(default = "unity_gain")]
    direct_gain: f64,
    #[serde(default)]
    sends: Vec<EffectSend>,
}

fn unity_gain() -> f64 {
    1.0
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn sample_score_kind() -> String {
    "instrument".into()
}
