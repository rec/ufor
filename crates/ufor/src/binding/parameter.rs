//! Validated canonical-to-native parameter mappings.

use super::invalid;
use crate::{
    error::Error, identifier::Identifier, interface::ParameterValue, modulation::Unit, quantity,
    time::deserialize_tick,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "Definition<ParameterValue>")]
pub struct ParameterMapping(Definition<f64>);

impl ParameterMapping {
    pub fn parameter(&self) -> &Identifier {
        &self.0.parameter
    }
    pub fn native_id(&self) -> &str {
        &self.0.native_id
    }
    pub fn unit(&self) -> Unit {
        self.0.unit
    }
    pub fn conversion(&self) -> Conversion {
        self.0.conversion
    }
    pub fn update_ticks(&self) -> i64 {
        self.0.update_ticks
    }

    /// Convert a canonical numeric value. Zero ratio in dB returns a native mute.
    pub fn map_parameter(&self, mut value: f64) -> Result<Option<f64>, Error> {
        let mapping = &self.0;
        if mapping.conversion == Conversion::EnumTable {
            return Err(invalid("enum-table mappings require map_enum_parameter"));
        }
        let (minimum, maximum) = (
            mapping.input_min.expect("validated input minimum"),
            mapping.input_max.expect("validated input maximum"),
        );
        let (output_min, output_max) = (
            mapping.output_min.expect("validated output minimum"),
            mapping.output_max.expect("validated output maximum"),
        );
        if !(minimum..=maximum).contains(&value) {
            if mapping.out_of_range == RangePolicy::Reject || value.is_nan() {
                return Err(Error::Invalid(format!(
                    "{}: value is outside the binding range",
                    self.parameter().as_str()
                )));
            }
            value = value.clamp(minimum, maximum);
        }
        let result = match mapping.conversion {
            Conversion::Identity => value,
            Conversion::Affine => {
                output_min + (value - minimum) * (output_max - output_min) / (maximum - minimum)
            }
            Conversion::LogNormalize => {
                output_min
                    + (value / minimum).log10() * (output_max - output_min)
                        / (maximum / minimum).log10()
            }
            Conversion::GainDb => {
                if value == 0.0 {
                    return Ok(None);
                }
                20.0 * value.log10()
            }
            Conversion::Piecewise => {
                let index = mapping
                    .points
                    .partition_point(|point| point.input < value)
                    .max(1);
                let a = mapping.points[index - 1];
                let b = mapping.points[index];
                a.output + (value - a.input) * (b.output - a.output) / (b.input - a.input)
            }
            Conversion::EnumTable => unreachable!("numeric mapping excludes enum tables"),
        };
        if !(output_min..=output_max).contains(&result) {
            return Err(Error::Invalid(format!(
                "{}: mapped value is outside native range",
                self.parameter().as_str()
            )));
        }
        Ok(Some(result))
    }

    /// Resolve a declared canonical choice to a native table entry.
    pub fn map_enum_parameter(&self, value: &Identifier) -> Result<&str, Error> {
        if self.0.conversion != Conversion::EnumTable {
            return Err(invalid("mapping is not an enum table"));
        }
        self.0
            .values
            .iter()
            .find(|choice| &choice.input == value)
            .map(|choice| choice.output.as_str())
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "{}: value is outside the binding table",
                    self.parameter().as_str()
                ))
            })
    }

    pub(super) fn records(&self) -> usize {
        1 + self.0.points.len() + self.0.values.len()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Conversion {
    #[default]
    Identity,
    Affine,
    LogNormalize,
    GainDb,
    Piecewise,
    EnumTable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RangePolicy {
    #[default]
    Reject,
    Clamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MappingPoint<T> {
    input: T,
    output: f64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EnumValue {
    input: Identifier,
    output: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
struct Definition<T> {
    parameter: Identifier,
    native_id: String,
    unit: Unit,
    #[serde(default)]
    conversion: Conversion,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_min: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_max: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_max: Option<f64>,
    #[serde(default = "one", deserialize_with = "deserialize_tick")]
    update_ticks: i64,
    #[serde(default)]
    out_of_range: RangePolicy,
    #[serde(default)]
    points: Vec<MappingPoint<T>>,
    #[serde(default)]
    values: Vec<EnumValue>,
}

impl TryFrom<Definition<ParameterValue>> for ParameterMapping {
    type Error = Error;

    fn try_from(definition: Definition<ParameterValue>) -> Result<Self, Error> {
        let unit = definition.unit;
        let resolve = |value: &ParameterValue| value.resolve(unit);
        let input_min = definition.input_min.as_ref().map(resolve).transpose()?;
        let input_max = definition.input_max.as_ref().map(resolve).transpose()?;
        let output_min = definition.output_min.map(quantity::finite).transpose()?;
        let output_max = definition.output_max.map(quantity::finite).transpose()?;
        let points = definition
            .points
            .iter()
            .map(|point| {
                Ok(MappingPoint {
                    input: point.input.resolve(unit)?,
                    output: quantity::finite(point.output)?,
                })
            })
            .collect::<Result<_, Error>>()?;
        let definition = Definition {
            parameter: definition.parameter,
            native_id: definition.native_id,
            unit,
            conversion: definition.conversion,
            input_min,
            input_max,
            output_min,
            output_max,
            update_ticks: definition.update_ticks,
            out_of_range: definition.out_of_range,
            points,
            values: definition.values,
        };
        definition.validate()?;
        Ok(Self(definition))
    }
}

impl Definition<f64> {
    fn validate(&self) -> Result<(), Error> {
        if self.native_id.is_empty() || self.update_ticks < 1 {
            return Err(invalid(
                "parameter mapping requires a native ID and positive update ticks",
            ));
        }
        if self.conversion == Conversion::EnumTable {
            return self.validate_enum();
        }
        let (Some(input_min), Some(input_max), Some(output_min), Some(output_max)) = (
            self.input_min,
            self.input_max,
            self.output_min,
            self.output_max,
        ) else {
            return Err(invalid(
                "numeric conversion requires input and output bounds",
            ));
        };
        if input_max <= input_min || output_max <= output_min {
            return Err(invalid("mapping ranges must increase"));
        }
        if self.conversion == Conversion::LogNormalize && input_min <= 0.0 {
            return Err(invalid("log normalization requires positive input values"));
        }
        if self.conversion == Conversion::GainDb && (self.unit != Unit::Ratio || input_min < 0.0) {
            return Err(invalid("gain dB conversion requires a nonnegative ratio"));
        }
        if self.conversion != Conversion::Piecewise {
            if !self.points.is_empty() || !self.values.is_empty() {
                return Err(invalid(
                    "only table conversions may declare points or values",
                ));
            }
            return Ok(());
        }
        if self.points.len() < 2 || !self.values.is_empty() {
            return Err(invalid("piecewise conversion requires at least two points"));
        }
        if self.points[0].input != input_min || self.points.last().unwrap().input != input_max {
            return Err(invalid("piecewise points must cover the input endpoints"));
        }
        if self
            .points
            .iter()
            .any(|point| !(output_min..=output_max).contains(&point.output))
        {
            return Err(invalid(
                "piecewise points must stay within the output range",
            ));
        }
        if self
            .points
            .windows(2)
            .any(|pair| pair[1].input <= pair[0].input)
        {
            return Err(invalid("piecewise inputs must increase"));
        }
        if self
            .points
            .windows(2)
            .any(|pair| pair[1].output < pair[0].output)
        {
            return Err(invalid("piecewise conversion must be monotone"));
        }
        Ok(())
    }

    fn validate_enum(&self) -> Result<(), Error> {
        if self.values.is_empty() || !self.points.is_empty() {
            return Err(invalid("enum conversion requires one or more values"));
        }
        if [
            self.input_min,
            self.input_max,
            self.output_min,
            self.output_max,
        ]
        .iter()
        .any(Option::is_some)
        {
            return Err(invalid("enum conversion does not declare numeric bounds"));
        }
        let mut inputs = BTreeSet::new();
        let mut outputs = BTreeSet::new();
        for value in &self.values {
            if value.output.is_empty()
                || !inputs.insert(&value.input)
                || !outputs.insert(&value.output)
            {
                return Err(invalid(
                    "enum inputs and nonempty native outputs must be distinct",
                ));
            }
        }
        Ok(())
    }
}

fn one() -> i64 {
    1
}
