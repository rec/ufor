use super::{ArrangementScore, Body, Ports, ResolvedArrangement, invalid};
use crate::{
    automation::{
        ArrangementGainTarget, AutomationTarget, MixerTarget,
        placement::{ControlClip, Placement},
    },
    error::Error,
    identifier::Identifier,
    interface::{ParameterContract, ParameterExport, ParameterValue, Part},
    light_animation::AnimationScore,
};
use std::collections::{BTreeMap, BTreeSet};

impl ResolvedArrangement<'_> {
    /// Look up a public parameter on the root or a named descendant instance.
    pub fn parameter_contract(
        &self,
        parts: &[Identifier],
        name: &Identifier,
    ) -> Result<&ParameterContract, Error> {
        self.0.parameter_contract(parts, name)
    }

    /// Apply root overrides and authored defaults, yielding values by instance path.
    pub fn configure_parameters(
        &self,
        overrides: &BTreeMap<Identifier, ParameterValue>,
    ) -> Result<BTreeMap<String, BTreeMap<Identifier, f64>>, Error> {
        self.0.configure_parameters(overrides)
    }
}

impl Ports<'_> {
    pub(super) fn parameter_contract(
        &self,
        parts: &[Identifier],
        name: &Identifier,
    ) -> Result<&ParameterContract, Error> {
        let (node, path) = self.descendant(parts)?;
        node.parameters.get(name).ok_or_else(|| {
            invalid(format!(
                "{path}: unknown public parameter {}",
                name.as_str()
            ))
        })
    }

    pub(super) fn configure_parameters(
        &self,
        overrides: &BTreeMap<Identifier, ParameterValue>,
    ) -> Result<BTreeMap<String, BTreeMap<Identifier, f64>>, Error> {
        let mut configured = BTreeMap::new();
        configure(self, "root", overrides, &mut configured)?;
        Ok(configured)
    }
}

pub(super) fn arrangement_contracts<'a>(
    score: &'a ArrangementScore,
    children: &BTreeMap<&Identifier, Ports<'_>>,
) -> Result<BTreeMap<&'a Identifier, ParameterContract>, Error> {
    score
        .parameters()
        .iter()
        .map(|export| {
            Ok((
                export.name(),
                inherited_contract(export, &score.body().parts, children)?,
            ))
        })
        .collect()
}

pub(super) fn animation_contracts<'a>(
    score: &'a AnimationScore,
    children: &BTreeMap<&Identifier, Ports<'_>>,
) -> Result<BTreeMap<&'a Identifier, ParameterContract>, Error> {
    let body = score.body();
    score
        .parameters()
        .iter()
        .map(|export| {
            let contract = if let Some(parameter) = body
                .modulation
                .parameters()
                .iter()
                .chain(&body.renderer_parameters)
                .find(|parameter| parameter.target() == export.binding())
            {
                ParameterContract {
                    unit: parameter.unit(),
                    scope: parameter.scope(),
                    minimum: parameter.minimum(),
                    maximum: parameter.maximum(),
                    default: parameter.default_value(),
                }
                .narrow(export)?
            } else {
                inherited_contract(export, &body.parts, children)?
            };
            Ok((export.name(), contract))
        })
        .collect()
}

fn inherited_contract(
    export: &ParameterExport,
    parts: &[Part],
    children: &BTreeMap<&Identifier, Ports<'_>>,
) -> Result<ParameterContract, Error> {
    let binding = export.binding();
    let part = parts
        .iter()
        .find(|part| &part.name == binding.name())
        .expect("validated parameter export part");
    let mut inherited = children[&part.name]
        .parameters
        .get(binding.parameter())
        .copied()
        .ok_or_else(|| {
            invalid(format!(
                "{}.{}: unknown public parameter",
                part.name.as_str(),
                binding.parameter().as_str()
            ))
        })?;
    if let Some(value) = part.parameters.get(binding.parameter()) {
        inherited.default = value.resolve(inherited.unit)?;
    }
    inherited.narrow(export)
}

pub(super) fn prepare_controls<'a>(
    score: &'a ArrangementScore,
    children: &BTreeMap<&Identifier, Ports<'_>>,
    path: &str,
) -> Result<Vec<(&'a ControlClip, Placement)>, Error> {
    let body = score.body();
    let mut targets = BTreeSet::new();
    body.control_clips
        .iter()
        .map(|clip| {
            let source = clip.source();
            let clip_path = format!("{path}/{}", clip.name().as_str());
            let Body::Automation(automation) = children[&source.part].body else {
                return Err(invalid(format!("{clip_path}: source is not automation")));
            };
            let placement = clip.prepare(automation, score.timebase())?;
            let automation = automation.body();
            let unknown_target = || invalid(format!("{clip_path}: unknown automation target"));
            let bounds = match automation.target() {
                AutomationTarget::Mixer(target) => {
                    let (MixerTarget::Pan { name } | MixerTarget::Effect { name, .. }) = target;
                    let graph = body
                        .tracks
                        .iter()
                        .map(|t| (&t.name, &t.effects))
                        .chain(body.buses.iter().map(|b| (&b.name, &b.effects)))
                        .find(|(n, _)| *n == name)
                        .ok_or_else(unknown_target)?
                        .1;
                    if let MixerTarget::Effect {
                        processor,
                        parameter,
                        ..
                    } = target
                    {
                        let processors = graph
                            .as_ref()
                            .and_then(|g| g["processors"].as_array())
                            .ok_or_else(unknown_target)?;
                        let definition = processors
                            .iter()
                            .find(|p| p["name"] == processor.as_str())
                            .ok_or_else(unknown_target)?;
                        let node: crate::effects::Processor =
                            serde_json::from_value(definition.clone())
                                .map_err(|e| invalid(e.to_string()))?;
                        let facts = node
                            .resolve_target(parameter.as_str())
                            .ok_or_else(unknown_target)?;
                        if facts.unit != automation.unit() {
                            return Err(invalid("incompatible effect unit"));
                        }
                    }
                    None
                }
                AutomationTarget::Arrangement(target) => {
                    let exists = match target {
                        ArrangementGainTarget::Clip { name } => {
                            body.clips.iter().any(|clip| &clip.name == name)
                        }
                        ArrangementGainTarget::Bus { name } => {
                            body.buses.iter().any(|bus| &bus.name == name)
                        }
                        ArrangementGainTarget::Route { name, destination } => {
                            body.routes.iter().any(|route| {
                                &route.source == name && &route.destination == destination
                            })
                        }
                    };
                    if !exists {
                        return Err(unknown_target());
                    }
                    // The automation definition already requires ratio gain for mixer targets.
                    None
                }
                AutomationTarget::Parameter(target) => {
                    let contract = children
                        .get(target.name())
                        .and_then(|child| child.parameters.get(target.parameter()))
                        .ok_or_else(unknown_target)?;
                    if contract.unit != automation.unit() || contract.scope != automation.scope() {
                        return Err(invalid(format!(
                            "{clip_path}: incompatible automation target"
                        )));
                    }
                    Some(contract.minimum..=contract.maximum)
                }
            };
            if !targets.insert(automation.target()) {
                return Err(invalid(format!("{clip_path}: competing automation target")));
            }
            automation.validate_boundaries(bounds)?;
            Ok((clip, placement))
        })
        .collect()
}

fn configure(
    node: &Ports<'_>,
    path: &str,
    overrides: &BTreeMap<Identifier, ParameterValue>,
    output: &mut BTreeMap<String, BTreeMap<Identifier, f64>>,
) -> Result<(), Error> {
    for name in overrides.keys() {
        if !node.parameters.contains_key(name) {
            return Err(invalid(format!(
                "{path}: unknown public parameter {}",
                name.as_str()
            )));
        }
    }
    let mut values = BTreeMap::new();
    for (&name, contract) in &node.parameters {
        let value = overrides
            .get(name)
            .map(|value| value.resolve(contract.unit))
            .transpose()?
            .unwrap_or(contract.default);
        if !(contract.minimum..=contract.maximum).contains(&value) {
            return Err(invalid(format!(
                "{path}/{}: parameter outside public range",
                name.as_str()
            )));
        }
        values.insert(name.clone(), value);
    }
    let body = match &node.body {
        Body::Arrangement {
            score, children, ..
        } => Some((&score.body().parts, score.parameters(), children)),
        Body::Animation {
            score, children, ..
        } => Some((&score.body().parts, score.parameters(), children)),
        Body::Leaf | Body::Automation(_) => None,
    };
    if let Some((parts, exports, children)) = body {
        for part in parts {
            let mut child_values = part.parameters.clone();
            for export in exports
                .iter()
                .filter(|export| export.binding().name() == &part.name)
            {
                child_values.insert(
                    export.binding().parameter().clone(),
                    ParameterValue::Number(values[export.name()]),
                );
            }
            let child_path = format!("{path}/{}", part.name.as_str());
            configure(&children[&part.name], &child_path, &child_values, output)?;
        }
    }
    output.insert(path.into(), values);
    Ok(())
}
