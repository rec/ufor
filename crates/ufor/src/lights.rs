//! Logical light stream contracts and geometry.

use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

pub fn strip(count: usize, name: &str) -> Result<Layout, Error> {
    let mut layout = grid_layout(name, &["x"], count)?;
    for index in 0..count {
        layout.lights.push(Light {
            name: light_name(index),
            position: vec![index as f64],
        });
    }
    Ok(layout)
}

pub fn matrix(width: usize, height: usize, name: &str) -> Result<Layout, Error> {
    let count = grid_size(width, height)?;
    let mut layout = grid_layout(name, &["x", "y"], count)?;
    for index in 0..count {
        layout.lights.push(Light {
            name: light_name(index),
            position: vec![(index % width) as f64, (index / width) as f64],
        });
    }
    Ok(layout)
}

pub fn serpentine(width: usize, height: usize) -> Result<Wiring, Error> {
    let count = grid_size(width, height)?;
    let mut order = Vec::new();
    order.try_reserve_exact(count).map_err(|_| size_error())?;
    for row in 0..height {
        let start = row * width;
        let indexes = start..start + width;
        if row % 2 == 0 {
            order.extend(indexes.map(light_name));
        } else {
            order.extend(indexes.rev().map(light_name));
        }
    }
    Ok(Wiring { order })
}

pub fn rings(counts: &[usize], radii: &[f64], name: &str) -> Result<Layout, Error> {
    if counts.is_empty() || counts.len() != radii.len() {
        return Err(invalid("each ring requires a count and radius"));
    }
    if counts.contains(&0)
        || radii
            .iter()
            .any(|radius| !radius.is_finite() || *radius <= 0.0)
    {
        return Err(invalid("ring counts and radii must be positive and finite"));
    }
    let count = counts.iter().try_fold(0usize, |total, count| {
        total.checked_add(*count).ok_or_else(size_error)
    })?;
    let mut layout = grid_layout(name, &["x", "y"], count)?;
    for (ring, (&count, &radius)) in counts.iter().zip(radii).enumerate() {
        let mut region = Vec::new();
        region.try_reserve_exact(count).map_err(|_| size_error())?;
        for index in 0..count {
            let name = Identifier::new(format!("ring_{ring}_{index}"))
                .expect("valid generated ring light name");
            let angle = TAU * index as f64 / count as f64;
            region.push(name.clone());
            layout.lights.push(Light {
                name,
                position: vec![radius * angle.cos(), radius * angle.sin()],
            });
        }
        let name = Identifier::new(format!("ring_{ring}")).expect("valid generated region name");
        layout.regions.insert(name, region);
    }
    Ok(layout)
}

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
        self.layout.validate()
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

impl Layout {
    pub fn validate(&self) -> Result<(), Error> {
        let axes: BTreeSet<_> = self.axes.iter().collect();
        if !(1..=3).contains(&axes.len()) || self.axes.len() != axes.len() {
            return Err(invalid("light layout requires one to three distinct axes"));
        }
        let mut lights = BTreeSet::new();
        for light in &self.lights {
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
        for region in self.regions.values() {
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

fn grid_layout(name: &str, axes: &[&str], count: usize) -> Result<Layout, Error> {
    if count == 0 {
        return Err(invalid("light layout requires lights"));
    }
    let name = Identifier::new(name.into())?;
    let mut lights = Vec::new();
    lights.try_reserve_exact(count).map_err(|_| size_error())?;
    Ok(Layout {
        name,
        axes: axes
            .iter()
            .map(|axis| Identifier::new((*axis).into()).expect("valid generated axis"))
            .collect(),
        unit: LayoutUnit::Unitless,
        frame: local_frame(),
        lights,
        regions: BTreeMap::new(),
    })
}

fn grid_size(width: usize, height: usize) -> Result<usize, Error> {
    if width == 0 || height == 0 {
        return Err(invalid("matrix dimensions must be positive"));
    }
    width.checked_mul(height).ok_or_else(size_error)
}

fn size_error() -> Error {
    invalid("light layout size is too large")
}

fn light_name(index: usize) -> Identifier {
    Identifier::new(format!("light_{index}")).expect("valid generated light name")
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
