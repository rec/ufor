//! Shared sound processing, local bindings and authored target resolution.
mod settings;
use super::controls::ControlDeclaration;
use crate::control::Polarity;
use crate::error::Error;
use crate::identifier::Identifier;
use crate::modulation::{Modulation, SourceScope, Target};
use crate::number::Rational;
use crate::quantity::{exact_seconds, finite};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
pub(crate) use settings::SoundWire;
pub use settings::{
    BiquadCoefficients, EqualizerBand, EqualizerResponse, FilterBoundary, FilterOrder,
    FilterResponse, FilterTolerance, Processing, ResolvedTarget, ResonantFilter, SoundSettings,
    SoundValidation, TargetMinimum, TargetResolution, biquad_coefficients, route_depth_name,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Key,
    Velocity,
    /// Normalized note-on velocity, or 2 for a keyless sampler start.
    #[serde(rename = "note_velocity")]
    NoteVelocity,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseTiming {
    #[default]
    Event,
    Voice,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "EventDefinition", into = "EventDefinition")]
pub struct EventBinding {
    name: Identifier,
    kind: EventKind,
}
impl EventBinding {
    pub fn new(name: Identifier, kind: EventKind) -> Self {
        Self { name, kind }
    }
    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn kind(&self) -> EventKind {
        self.kind
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "CallbackControlDefinition",
    into = "CallbackControlDefinition"
)]
pub struct CallbackControlResponse {
    points: Vec<f64>,
    step: f64,
    initial: Option<f64>,
    key_pressure_group: Option<Identifier>,
}

impl CallbackControlResponse {
    /// Points are evenly spaced across the unipolar input domain.
    pub fn new(points: Vec<f64>, step: f64) -> Result<Self, Error> {
        if !(2..=128).contains(&points.len()) {
            return Err(invalid("callback control requires 2 to 128 points"));
        }
        for &point in &points {
            finite(point)?;
        }
        let step = finite(step)?;
        if step < 0.0 {
            return Err(invalid("negative callback control step"));
        }
        Ok(Self {
            points,
            step,
            initial: None,
            key_pressure_group: None,
        })
    }

    pub fn points(&self) -> &[f64] {
        &self.points
    }

    pub fn step(&self) -> f64 {
        self.step
    }

    pub fn with_initial(mut self, initial: f64) -> Result<Self, Error> {
        self.initial = Some(finite(initial)?);
        Ok(self)
    }

    pub fn initial(&self) -> Option<f64> {
        self.initial
    }

    pub fn key_pressure_group(&self) -> Option<&Identifier> {
        self.key_pressure_group.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ControlDefinition", into = "ControlDefinition")]
pub struct ControlBinding {
    name: Identifier,
    control: Identifier,
    smoothing: Rational,
    callback: Option<CallbackControlResponse>,
}
impl ControlBinding {
    pub fn new(name: Identifier, control: Identifier, smoothing: Rational) -> Result<Self, Error> {
        if smoothing.numerator() < 0 {
            return Err(invalid("negative smoothing"));
        }
        Ok(Self {
            name,
            control,
            smoothing,
            callback: None,
        })
    }
    pub fn with_callback(mut self, callback: CallbackControlResponse) -> Self {
        self.callback = Some(callback);
        self
    }
    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn control(&self) -> &Identifier {
        &self.control
    }
    pub fn smoothing(&self) -> Rational {
        self.smoothing
    }
    pub fn callback(&self) -> Option<&CallbackControlResponse> {
        self.callback.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "GeneratorDefinition", into = "GeneratorDefinition")]
pub struct GeneratorBinding {
    name: Identifier,
    reference: Identifier,
    output: Option<Identifier>,
    release_timing: ReleaseTiming,
}
impl GeneratorBinding {
    pub fn new(
        name: Identifier,
        reference: Identifier,
        output: Option<Identifier>,
        release_timing: ReleaseTiming,
    ) -> Self {
        Self {
            name,
            reference,
            output,
            release_timing,
        }
    }
    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn reference(&self) -> &Identifier {
        &self.reference
    }
    pub fn output(&self) -> Option<&Identifier> {
        self.output.as_ref()
    }
    pub fn release_timing(&self) -> ReleaseTiming {
        self.release_timing
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "FollowerDefinition", into = "FollowerDefinition")]
pub struct FollowerBinding {
    name: Identifier,
    processor: Identifier,
}
impl FollowerBinding {
    pub fn new(name: Identifier, processor: Identifier) -> Self {
        Self { name, processor }
    }
    pub fn name(&self) -> &Identifier {
        &self.name
    }
    pub fn processor(&self) -> &Identifier {
        &self.processor
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    Event(EventBinding),
    Control(ControlBinding),
    Generator(GeneratorBinding),
    Follower(FollowerBinding),
}
impl Binding {
    pub fn name(&self) -> &Identifier {
        match self {
            Self::Event(v) => &v.name,
            Self::Control(v) => &v.name,
            Self::Generator(v) => &v.name,
            Self::Follower(v) => &v.name,
        }
    }
}
impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Event(v) => v.serialize(serializer),
            Self::Control(v) => v.serialize(serializer),
            Self::Generator(v) => v.serialize(serializer),
            Self::Follower(v) => v.serialize(serializer),
        }
    }
}
impl<'de> Deserialize<'de> for Binding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let result = match BindingDefinition::deserialize(deserializer)? {
            BindingDefinition::Key(mut v) => {
                v.kind = Some(EventKind::Key);
                EventBinding::try_from(v).map(Self::Event)
            }
            BindingDefinition::Velocity(mut v) => {
                v.kind = Some(EventKind::Velocity);
                EventBinding::try_from(v).map(Self::Event)
            }
            BindingDefinition::NoteVelocity(mut v) => {
                v.kind = Some(EventKind::NoteVelocity);
                EventBinding::try_from(v).map(Self::Event)
            }
            BindingDefinition::Control(v) => ControlBinding::try_from(v).map(Self::Control),
            BindingDefinition::Envelfo(v) => GeneratorBinding::try_from(v).map(Self::Generator),
            BindingDefinition::Follower(v) => FollowerBinding::try_from(v).map(Self::Follower),
        };
        result.map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum UnresolvedBinding {
    Generator(GeneratorBinding),
    Follower(FollowerBinding),
}

/// Returns unresolved generator/follower declarations in binding order.
/// Success establishes only local facts, never full ModulationSettings validity.
#[must_use = "generator and follower references still require external resolution"]
pub fn validate_local_bindings(
    definition: &Modulation,
    bindings: &[Binding],
    controls: &BTreeMap<Identifier, ControlDeclaration>,
) -> Result<Vec<UnresolvedBinding>, Error> {
    validate_local_with_limit(
        definition,
        bindings,
        Some(controls),
        crate::quantity::MAX_RECORDS,
    )
}
pub(crate) fn validate_local_with_limit(
    definition: &Modulation,
    bindings: &[Binding],
    controls: Option<&BTreeMap<Identifier, ControlDeclaration>>,
    maximum: usize,
) -> Result<Vec<UnresolvedBinding>, Error> {
    crate::quantity::record_budget(
        definition
            .record_count()
            .checked_add(
                bindings
                    .iter()
                    .map(|b| match b {
                        Binding::Control(b) => b.callback().map_or(1, |c| 2 + c.points().len()),
                        _ => 1,
                    })
                    .sum::<usize>(),
            )
            .and_then(|n| n.checked_add(controls.map_or(0, BTreeMap::len)))
            .ok_or(Error::ArithmeticRange)?,
        maximum,
    )?;
    let sources: BTreeMap<_, _> = definition.sources().iter().map(|s| (s.name(), s)).collect();
    let names: BTreeSet<_> = bindings.iter().map(Binding::name).collect();
    if names.len() != bindings.len()
        || names.len() != sources.len()
        || names.iter().any(|n| !sources.contains_key(n))
    {
        return Err(invalid("each source requires exactly one binding"));
    }
    let mut unresolved = Vec::new();
    for binding in bindings {
        let source = sources
            .get(binding.name())
            .ok_or_else(|| invalid("unknown binding source"))?;
        match binding {
            Binding::Control(binding) => {
                if source.scope() == SourceScope::Voice {
                    return Err(invalid("control source must not have voice scope"));
                }
                if let Some(callback) = binding.callback() {
                    if callback.key_pressure_group().is_some() {
                        if source.scope() != SourceScope::Trigger {
                            return Err(invalid(
                                "callback key pressure requires a trigger-scoped source",
                            ));
                        }
                    } else {
                        if !matches!(source.scope(), SourceScope::Part | SourceScope::Trigger)
                            || definition.routes().iter().any(|r| {
                                let target = r.target();
                                let lfo_parameter = target.name().as_str().starts_with("envelfo-")
                                    && matches!(target.parameter().as_str(), "rate" | "depth");
                                let part_processing = source.scope() == SourceScope::Part
                                    && (is_sampler_direct_target(target)
                                        || target.name().as_str() == "oscillator-pair");
                                r.source() == source.name()
                                    && route_depth_name(target).is_none()
                                    && !lfo_parameter
                                    && !part_processing
                            })
                        {
                            return Err(invalid(
                                "callback controls require a sampler route depth, LFO parameter, or part-scoped sampler processing target",
                            ));
                        }
                        if source.scope() == SourceScope::Trigger
                            && (source.minimum() != 0.0
                                || source.maximum() != 1.0
                                || callback.points() != [0.0, 1.0]
                                || callback.step() != 0.0
                                || callback.initial().is_some()
                                || binding.smoothing().numerator() != 0)
                        {
                            return Err(invalid(
                                "per-key callback pressure requires raw unipolar input",
                            ));
                        }
                    }
                    if callback
                        .points()
                        .iter()
                        .any(|&p| p < source.minimum() || p > source.maximum())
                    {
                        return Err(invalid("callback control points exceed the source domain"));
                    }
                    if callback
                        .initial()
                        .is_some_and(|v| v < source.minimum() || v > source.maximum())
                    {
                        return Err(invalid(
                            "callback control initial value exceeds the source domain",
                        ));
                    }
                }
                let Some(controls) = controls else {
                    continue;
                };
                let declaration = controls
                    .get(&binding.control)
                    .ok_or_else(|| invalid("unknown control declaration"))?;
                if binding.callback().is_some() {
                    if declaration.polarity() != Polarity::Unipolar {
                        return Err(invalid("callback controls require a unipolar declaration"));
                    }
                    continue;
                }
                let minimum = if declaration.polarity() == Polarity::Bipolar {
                    -1.0
                } else {
                    0.0
                };
                if source.minimum() != minimum || source.maximum() != 1.0 {
                    return Err(invalid("control source must match declaration and scope"));
                }
            }
            Binding::Event(binding) => {
                if source.scope() != SourceScope::Voice {
                    return Err(invalid("key/velocity source must be voice scoped"));
                }
                match binding.kind {
                    EventKind::Velocity if source.minimum() != 0.0 || source.maximum() != 1.0 => {
                        return Err(invalid("velocity source domain must be [0,1]"));
                    }
                    EventKind::NoteVelocity
                        if source.minimum() != 0.0 || source.maximum() != 2.0 =>
                    {
                        return Err(invalid("note velocity source domain must be [0,2]"));
                    }
                    EventKind::Key
                        if source.minimum().fract() != 0.0
                            || source.maximum().fract() != 0.0
                            || definition
                                .routes()
                                .iter()
                                .filter(|r| r.source() == source.name())
                                .any(|r| r.points().iter().any(|p| p.input().fract() != 0.0)) =>
                    {
                        return Err(invalid("key bounds and mapping inputs must be integers"));
                    }
                    _ => (),
                }
            }
            Binding::Generator(binding) => {
                unresolved.push(UnresolvedBinding::Generator(binding.clone()))
            }
            Binding::Follower(binding) => {
                if source.scope() != SourceScope::Voice || source.minimum() != 0.0 {
                    return Err(invalid(
                        "follower source must be voice scoped with minimum zero",
                    ));
                }
                unresolved.push(UnresolvedBinding::Follower(binding.clone()));
            }
        }
    }
    Ok(unresolved)
}

fn is_sampler_direct_target(target: &Target) -> bool {
    let name = target.name().as_str();
    let field = target.parameter().as_str();
    (name == "processing"
        && matches!(
            field,
            "amplitude"
                | "tuning_cents"
                | "pan"
                | "stereo_balance"
                | "stereo_width"
                | "stereo_position"
        ))
        || (name.starts_with("filter-") && matches!(field, "cutoff_hz" | "q"))
        || (name.starts_with("eq-")
            && matches!(field, "frequency_hz" | "gain_db" | "bandwidth_octaves"))
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
fn control_kind() -> String {
    "control".into()
}
fn generator_kind() -> String {
    "envelfo".into()
}
fn follower_kind() -> String {
    "follower".into()
}
fn smoothing() -> Smoothing {
    Smoothing::Text("1/200".into())
}
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Smoothing {
    Integer(i64),
    Text(String),
}
impl Smoothing {
    fn value(self) -> Result<Rational, Error> {
        match self {
            Self::Integer(v) => exact_seconds(&v.to_string()),
            Self::Text(v) => exact_seconds(&v),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventDefinition {
    name: Identifier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<EventKind>,
}
impl TryFrom<EventDefinition> for EventBinding {
    type Error = Error;
    fn try_from(v: EventDefinition) -> Result<Self, Error> {
        Ok(Self::new(
            v.name,
            v.kind
                .ok_or_else(|| invalid("event binding requires kind"))?,
        ))
    }
}
impl From<EventBinding> for EventDefinition {
    fn from(v: EventBinding) -> Self {
        Self {
            name: v.name,
            kind: Some(v.kind),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallbackControlDefinition {
    points: Vec<f64>,
    #[serde(default)]
    step: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initial: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_pressure_group: Option<Identifier>,
}
impl TryFrom<CallbackControlDefinition> for CallbackControlResponse {
    type Error = Error;

    fn try_from(v: CallbackControlDefinition) -> Result<Self, Error> {
        let mut response = Self::new(v.points, v.step)?;
        response.key_pressure_group = v.key_pressure_group;
        match v.initial {
            Some(initial) => response.with_initial(initial),
            None => Ok(response),
        }
    }
}
impl From<CallbackControlResponse> for CallbackControlDefinition {
    fn from(v: CallbackControlResponse) -> Self {
        Self {
            points: v.points,
            step: v.step,
            initial: v.initial,
            key_pressure_group: v.key_pressure_group,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlDefinition {
    name: Identifier,
    #[serde(default = "control_kind")]
    kind: String,
    control: Identifier,
    #[serde(default = "smoothing")]
    smoothing: Smoothing,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    callback: Option<CallbackControlResponse>,
}
impl TryFrom<ControlDefinition> for ControlBinding {
    type Error = Error;
    fn try_from(v: ControlDefinition) -> Result<Self, Error> {
        if v.kind != "control" {
            return Err(invalid("expected control binding"));
        }
        let mut binding = Self::new(v.name, v.control, v.smoothing.value()?)?;
        binding.callback = v.callback;
        Ok(binding)
    }
}
impl From<ControlBinding> for ControlDefinition {
    fn from(v: ControlBinding) -> Self {
        Self {
            name: v.name,
            kind: control_kind(),
            control: v.control,
            smoothing: Smoothing::Text(v.smoothing.to_string()),
            callback: v.callback,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeneratorDefinition {
    name: Identifier,
    #[serde(default = "generator_kind")]
    kind: String,
    reference: Identifier,
    #[serde(default)]
    output: Option<Identifier>,
    #[serde(default)]
    release_timing: ReleaseTiming,
}
impl TryFrom<GeneratorDefinition> for GeneratorBinding {
    type Error = Error;
    fn try_from(v: GeneratorDefinition) -> Result<Self, Error> {
        if v.kind != "envelfo" {
            return Err(invalid("expected envelfo binding"));
        }
        Ok(Self::new(v.name, v.reference, v.output, v.release_timing))
    }
}
impl From<GeneratorBinding> for GeneratorDefinition {
    fn from(v: GeneratorBinding) -> Self {
        Self {
            name: v.name,
            kind: generator_kind(),
            reference: v.reference,
            output: v.output,
            release_timing: v.release_timing,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowerDefinition {
    name: Identifier,
    #[serde(default = "follower_kind")]
    kind: String,
    processor: Identifier,
}
impl TryFrom<FollowerDefinition> for FollowerBinding {
    type Error = Error;
    fn try_from(v: FollowerDefinition) -> Result<Self, Error> {
        if v.kind != "follower" {
            return Err(invalid("expected follower binding"));
        }
        Ok(Self::new(v.name, v.processor))
    }
}
impl From<FollowerBinding> for FollowerDefinition {
    fn from(v: FollowerBinding) -> Self {
        Self {
            name: v.name,
            kind: follower_kind(),
            processor: v.processor,
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum BindingDefinition {
    Key(EventDefinition),
    Velocity(EventDefinition),
    #[serde(rename = "note_velocity")]
    NoteVelocity(EventDefinition),
    Control(ControlDefinition),
    Envelfo(GeneratorDefinition),
    Follower(FollowerDefinition),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "EventConnectionDefinition",
    into = "EventConnectionDefinition"
)]
pub struct EnvelfoEventConnection {
    source: Identifier,
    port: String,
    destination: Identifier,
    cue: Identifier,
    every: i64,
    offset: i64,
    probability: f64,
    delay: Rational,
}
impl EnvelfoEventConnection {
    pub fn source(&self) -> &Identifier {
        &self.source
    }
    pub fn port(&self) -> &str {
        &self.port
    }
    pub fn destination(&self) -> &Identifier {
        &self.destination
    }
    pub fn cue(&self) -> &Identifier {
        &self.cue
    }
    pub fn every(&self) -> i64 {
        self.every
    }
    pub fn offset(&self) -> i64 {
        self.offset
    }
    pub fn probability(&self) -> f64 {
        self.probability
    }
    pub fn delay(&self) -> Rational {
        self.delay
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventConnectionDefinition {
    source: Identifier,
    port: String,
    destination: Identifier,
    cue: Identifier,
    #[serde(default = "event_every")]
    every: i64,
    #[serde(default)]
    offset: i64,
    #[serde(default = "event_probability")]
    probability: f64,
    #[serde(default = "event_delay")]
    delay: Smoothing,
}
fn event_every() -> i64 {
    1
}
fn event_probability() -> f64 {
    1.0
}
fn event_delay() -> Smoothing {
    Smoothing::Integer(0)
}
impl TryFrom<EventConnectionDefinition> for EnvelfoEventConnection {
    type Error = Error;
    fn try_from(v: EventConnectionDefinition) -> Result<Self, Error> {
        crate::quantity::finite(v.probability)?;
        if v.port.is_empty()
            || v.port.chars().take(4097).count() > 4096
            || v.every < 1
            || v.offset < 0
            || !(0.0..=1.0).contains(&v.probability)
        {
            return Err(invalid("invalid generator event connection"));
        }
        Ok(Self {
            source: v.source,
            port: v.port,
            destination: v.destination,
            cue: v.cue,
            every: v.every,
            offset: v.offset,
            probability: v.probability,
            delay: v.delay.value()?,
        })
    }
}
impl From<EnvelfoEventConnection> for EventConnectionDefinition {
    fn from(v: EnvelfoEventConnection) -> Self {
        Self {
            source: v.source,
            port: v.port,
            destination: v.destination,
            cue: v.cue,
            every: v.every,
            offset: v.offset,
            probability: v.probability,
            delay: Smoothing::Text(v.delay.to_string()),
        }
    }
}
