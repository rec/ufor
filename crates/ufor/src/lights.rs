//! Logical light stream contracts and geometry.

use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightStream {
    #[serde(default)]
    family: Sampled,
    quantity: LightQuantity,
    pub timebase: Identifier,
    pub components: Vec<Identifier>,
    #[serde(default)]
    pub interpretation: Interpretation,
    pub layout: Layout,
}

impl LightStream {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let distinct: BTreeSet<_> = self.components.iter().collect();
        if distinct.is_empty() || distinct.len() != self.components.len() {
            return Err(invalid("light port requires distinct components"));
        }
        if self.interpretation == Interpretation::LinearSrgb
            && !self
                .components
                .iter()
                .map(Identifier::as_str)
                .eq(["red", "green", "blue"])
        {
            return Err(invalid(
                "linear_srgb requires red, green, blue in that order",
            ));
        }
        let axes: BTreeSet<_> = self.layout.axes.iter().collect();
        if !(1..=3).contains(&axes.len()) || self.layout.axes.len() != axes.len() {
            return Err(invalid("light layout requires one to three distinct axes"));
        }
        let mut lights = BTreeSet::new();
        for light in &self.layout.lights {
            if !lights.insert(&light.name)
                || light.position.len() != axes.len()
                || light
                    .position
                    .iter()
                    .any(|coordinate| !coordinate.is_finite())
            {
                return Err(invalid("invalid light name or position"));
            }
        }
        if lights.is_empty() {
            return Err(invalid("light layout requires lights"));
        }
        for region in self.layout.regions.values() {
            let unique: BTreeSet<_> = region.iter().collect();
            if unique.is_empty() || unique.len() != region.len() || !unique.is_subset(&lights) {
                return Err(invalid("regions require distinct known light names"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Sampled {
    #[default]
    Sampled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum LightQuantity {
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpretation {
    #[default]
    Drive,
    LinearSrgb,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub name: Identifier,
    pub axes: Vec<Identifier>,
    #[serde(default)]
    pub unit: LayoutUnit,
    #[serde(default = "local_frame")]
    pub frame: Identifier,
    pub lights: Vec<Light>,
    #[serde(default)]
    pub regions: BTreeMap<Identifier, Vec<Identifier>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutUnit {
    #[default]
    Unitless,
    Metres,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Light {
    pub name: Identifier,
    pub position: Vec<f64>,
}

/// For each physical output slot, select a logical light by name.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Wiring {
    pub order: Vec<Identifier>,
}

impl Wiring {
    pub fn indexes(&self, layout: &Layout) -> Result<Vec<usize>, Error> {
        let indexes: BTreeMap<_, _> = layout
            .lights
            .iter()
            .enumerate()
            .map(|(index, light)| (&light.name, index))
            .collect();
        let error = || invalid("wiring must be a permutation of layout light names");
        if self.order.is_empty()
            || self.order.len() != layout.lights.len()
            || self.order.len() != indexes.len()
            || self.order.iter().collect::<BTreeSet<_>>().len() != indexes.len()
        {
            return Err(error());
        }
        self.order
            .iter()
            .map(|name| indexes.get(name).copied().ok_or_else(error))
            .collect()
    }
}

fn local_frame() -> Identifier {
    Identifier::new("local".into()).expect("valid default frame")
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
