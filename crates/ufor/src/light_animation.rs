//! Versioned light animations with shared generator controls and public exports.

pub mod operation;
pub use crate::arrangement::resolved::ResolvedAnimation;

use crate::{
    control::Scope,
    envelfo::{self, Body, Clock, Generator, Lfo, PreparationLimits, Rate, Reset},
    envelope::Curve,
    error::Error,
    identifier::Identifier,
    interface::{
        ParameterExport, Part, PartScore, decode_part, parts_to_toml, validate_parameter_exports,
    },
    lights::LightStream,
    modulation::{self, Modulation, Parameter, ParameterValue, SourceScope, SourceValue, Target},
    musical::header,
    number::Rational,
    oscillator::shape_value,
    time::Timebase,
};
use operation::Operation;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct AnimationScore(ScoreWire<Animation>);

impl AnimationScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn title(&self) -> &str {
        &self.0.title
    }
    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }
    pub fn timebase(&self) -> &Timebase {
        &self.0.timebases[0]
    }
    pub fn output(&self) -> &LightOutput {
        &self.0.outputs[0]
    }
    pub fn parameters(&self) -> &[ParameterExport] {
        &self.0.parameters
    }
    pub fn body(&self) -> &Animation {
        &self.0.body
    }

    pub(crate) fn decode_json(text: &str, limits: PreparationLimits) -> Result<Self, Error> {
        let score: ScoreWire<AnimationWire<Box<RawValue>>> =
            serde_json::from_str(text).map_err(serde_error)?;
        score.prepare_with(limits, |part| decode_part(part.get(), limits))
    }

    pub(crate) fn to_toml(&self) -> Result<toml::Value, Error> {
        parts_to_toml(self, &self.body().parts)
    }
}

impl<'de> Deserialize<'de> for AnimationScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Animation {
    pub operation: Operation,
    pub parts: Vec<Part>,
    pub modulation: Modulation,
    pub renderer_parameters: Vec<Parameter>,
    pub controls: Vec<Control>,
}

impl Animation {
    /// Evaluate autonomous controls and apply the resulting values to operation fields.
    pub fn operation_at(
        &self,
        at: Rational,
        parameters: &BTreeMap<Identifier, f64>,
    ) -> Result<Operation, Error> {
        let name = Identifier::new("animation".into())?;
        let base = parameters
            .iter()
            .map(|(parameter, &value)| {
                ParameterValue::new(Target::new(name.clone(), parameter.clone()), value)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let controls = self
            .controls
            .iter()
            .map(|control| Ok((control.name.clone(), control.curve.value_at(at)?)))
            .collect::<Result<BTreeMap<_, _>, Error>>()?;
        let values = modulation::evaluate(&self.modulation, &controls, &base)?;
        self.operation.configured(
            values
                .iter()
                .map(|value| (value.target().parameter().as_str(), value.value())),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Control {
    pub name: Identifier,
    pub curve: ControlCurve,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ControlCurve {
    Envelope(Curve),
    Lfo(Generator),
}

impl ControlCurve {
    pub fn value_at(&self, at: Rational) -> Result<SourceValue, Error> {
        let generator = match self {
            Self::Envelope(curve) => return SourceValue::new(curve.at(at)?, 1.0),
            Self::Lfo(generator) => generator,
        };
        let (lfo, rate) = autonomous_lfo(generator)?;
        if at < 0.into() {
            return Err(invalid("light time must not be negative"));
        }
        let turn = Rational::from(1);
        let mut phase = lfo
            .phase()
            .checked_add(rate.checked_mul(at)?)?
            .checked_rem(turn)?;
        if phase < 0.into() {
            phase = phase.checked_add(turn)?;
        }
        let value = lfo.center() + lfo.depth() * shape_value(lfo.shape(), phase, lfo.duty_cycle())?;
        let weight = if at < lfo.delay() {
            0.0
        } else if lfo.fade_in() == 0.into() {
            1.0
        } else {
            at.checked_sub(lfo.delay())?
                .min(lfo.fade_in())
                .checked_div(lfo.fade_in())?
                .to_f64()
        };
        SourceValue::new(value, weight)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightOutput {
    pub name: Identifier,
    pub stream: LightStream,
    binding: LightBinding,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LightBinding {
    #[serde(default = "yes")]
    light: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire<T = AnimationWire<Value>> {
    #[serde(default = "format")]
    format: String,
    #[serde(default = "version")]
    version: i64,
    #[serde(default = "kind")]
    kind: String,
    name: String,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    timebases: [Timebase; 1],
    #[serde(default)]
    inputs: Vec<Value>,
    outputs: [LightOutput; 1],
    #[serde(default)]
    parameters: Vec<ParameterExport>,
    body: T,
}

impl ScoreWire {
    pub(crate) fn prepare(self, limits: PreparationLimits) -> Result<AnimationScore, Error> {
        self.prepare_with(limits, |part| decode_part(&part.to_string(), limits))
    }
}

impl<T> ScoreWire<AnimationWire<T>> {
    fn prepare_with(
        self,
        limits: PreparationLimits,
        decode: impl Fn(T) -> Result<PartScore, Error>,
    ) -> Result<AnimationScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "animation" {
            return Err(invalid("expected a recs version 4 animation score"));
        }
        let [clock] = &self.timebases;
        let [output] = &self.outputs;
        if !self.inputs.is_empty()
            || !output.binding.light
            || &output.stream.timebase != clock.name()
        {
            return Err(invalid(
                "animation requires one light output on its declared clock and no inputs",
            ));
        }
        output.stream.validate()?;
        self.body
            .operation
            .check_output(&output.stream, clock.rate())?;
        validate_parameter_exports(&self.parameters)?;
        let layout = &output.stream.layout;
        let overhead = 5
            + self.parameters.len()
            + output.stream.components.len()
            + layout.axes.len()
            + layout
                .lights
                .iter()
                .map(|light| 1 + light.position.len())
                .sum::<usize>()
            + layout
                .regions
                .values()
                .map(|region| 1 + region.len())
                .sum::<usize>();
        let body = self.body.prepare(limits, overhead, &decode)?;
        let local: BTreeSet<_> = body
            .modulation
            .parameters()
            .iter()
            .chain(&body.renderer_parameters)
            .map(Parameter::target)
            .collect();
        let parts: BTreeSet<_> = body.parts.iter().map(|part| &part.name).collect();
        if self.parameters.iter().any(|export| {
            !local.contains(export.binding()) && !parts.contains(export.binding().name())
        }) {
            return Err(invalid("export requires a local parameter or named part"));
        }
        Ok(AnimationScore(ScoreWire {
            format: self.format,
            version: self.version,
            kind: self.kind,
            tags: header(&self.name, &self.title, self.tags)?,
            name: self.name,
            title: self.title,
            timebases: self.timebases,
            inputs: self.inputs,
            outputs: self.outputs,
            parameters: self.parameters,
            body,
        }))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub(crate) struct AnimationWire<T> {
    operation: Operation,
    #[serde(default)]
    parts: Vec<Part<T>>,
    #[serde(default = "empty_modulation")]
    modulation: Value,
    #[serde(default)]
    renderer_parameters: Vec<Parameter>,
    #[serde(default)]
    controls: Vec<ControlWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlWire {
    name: Identifier,
    curve: Value,
}

impl<T> AnimationWire<T> {
    fn prepare(
        self,
        limits: PreparationLimits,
        overhead: usize,
        decode: &impl Fn(T) -> Result<PartScore, Error>,
    ) -> Result<Animation, Error> {
        let mut records = overhead
            + self.operation.record_count()
            + self.renderer_parameters.len()
            + self.controls.len()
            + self
                .parts
                .iter()
                .map(|part| 1 + part.parameters.len())
                .sum::<usize>();
        if records > limits.max_records() {
            return Err(Error::Limit("animation records"));
        }
        let part_names: BTreeSet<_> = self.parts.iter().map(|part| &part.name).collect();
        if part_names.len() != self.parts.len() {
            return Err(invalid("duplicate animation part"));
        }
        if part_names
            .iter()
            .any(|name| matches!(name.as_str(), "animation" | "renderer"))
        {
            return Err(invalid(
                "animation and renderer are reserved for local parameter targets",
            ));
        }
        if self
            .operation
            .sources()
            .iter()
            .any(|source| !part_names.contains(&source.part))
        {
            return Err(invalid("operation selects an unknown part"));
        }
        let modulation = Modulation::decode(self.modulation, limits.max_records() - records)
            .map_err(serde_error)?;
        records += modulation.record_count();
        let control_names: BTreeSet<_> =
            self.controls.iter().map(|control| &control.name).collect();
        if control_names.len() != self.controls.len() {
            return Err(invalid("duplicate animation control"));
        }
        if control_names
            != modulation
                .sources()
                .iter()
                .map(|source| source.name())
                .collect()
        {
            return Err(invalid("each modulation source requires one control"));
        }
        if modulation
            .sources()
            .iter()
            .any(|source| source.scope() != SourceScope::Part)
        {
            return Err(invalid("animation control sources require part scope"));
        }
        let mut targets = BTreeSet::new();
        for (group, parameters) in [
            ("animation", modulation.parameters()),
            ("renderer", self.renderer_parameters.as_slice()),
        ] {
            for parameter in parameters {
                if parameter.scope() != Scope::Part || parameter.target().name().as_str() != group {
                    return Err(invalid(format!(
                        "{group} parameters require part scope and target name {group}"
                    )));
                }
                if !targets.insert(parameter.target()) {
                    return Err(invalid("duplicate animation parameter target"));
                }
                if group == "animation" {
                    let field = parameter.target().parameter().as_str();
                    for value in [
                        parameter.minimum(),
                        parameter.default_value(),
                        parameter.maximum(),
                    ] {
                        self.operation.configured([(field, value)])?;
                    }
                }
            }
        }
        let mut controls = Vec::with_capacity(self.controls.len());
        for control in self.controls {
            let remaining = PreparationLimits::new(limits.max_records() - records)?;
            let (curve, length) = if control.curve.get("kind").is_some() {
                let length = envelfo::preparation_records(&control.curve, remaining)?;
                let generator = Generator::decode(control.curve, remaining).map_err(serde_error)?;
                autonomous_lfo(&generator)?;
                (ControlCurve::Lfo(generator), length)
            } else {
                let curve = Curve::deserialize(control.curve).map_err(serde_error)?;
                let length = 1 + curve.segments().len();
                (ControlCurve::Envelope(curve), length)
            };
            if length > remaining.max_records() {
                return Err(Error::Limit("animation control records"));
            }
            records += length;
            controls.push(Control {
                name: control.name,
                curve,
            });
        }
        let parts = self
            .parts
            .into_iter()
            .map(|part| part.prepare(decode))
            .collect::<Result<_, _>>()?;
        Ok(Animation {
            operation: self.operation,
            parts,
            modulation,
            renderer_parameters: self.renderer_parameters,
            controls,
        })
    }
}

fn autonomous_lfo(generator: &Generator) -> Result<(&Lfo, Rational), Error> {
    let Body::Lfo(lfo) = generator.body() else {
        return Err(invalid(
            "animation control requires an envelope curve or LFO",
        ));
    };
    match lfo.rate() {
        Rate::Literal(rate)
            if generator.settings().scope() == Scope::Part
                && generator.settings().clock() == Clock::Seconds
                && lfo.reset() == Reset::Free =>
        {
            Ok((lfo, *rate))
        }
        _ => Err(invalid(
            "light LFO requires seconds, part scope, free reset and a literal rate",
        )),
    }
}

fn empty_modulation() -> Value {
    Value::Object(serde_json::Map::new())
}
fn format() -> String {
    "recs".into()
}
fn version() -> i64 {
    4
}
fn kind() -> String {
    "animation".into()
}
fn yes() -> bool {
    true
}
fn serde_error(error: serde_json::Error) -> Error {
    invalid(error.to_string())
}
fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
