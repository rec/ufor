use crate::{error::Error, number::Rational, quantity};
use serde::{Deserialize, Deserializer, de};

#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Number(f64),
    Text(String),
}

impl Scalar {
    fn resolve(self, parse: impl FnOnce(&str) -> Result<f64, Error>) -> Result<f64, Error> {
        match self {
            Self::Number(value) => quantity::finite(value),
            Self::Text(text) => parse(&text),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Integer {
    Number(i64),
    Text(String),
}

impl Integer {
    fn resolve(self, parse: impl FnOnce(&str) -> Result<Rational, Error>) -> Result<i64, Error> {
        match self {
            Self::Number(value) => Ok(value),
            Self::Text(text) => {
                let value = parse(&text)?;
                if value.denominator() != 1 {
                    return Err(Error::Invalid(
                        "light count must be an exact integer".into(),
                    ));
                }
                Ok(value.numerator())
            }
        }
    }
}

macro_rules! scalar {
    ($name:ident, $parse:expr) => {
        pub(super) fn $name<'de, D: Deserializer<'de>>(decoder: D) -> Result<f64, D::Error> {
            Scalar::deserialize(decoder)?
                .resolve($parse)
                .map_err(de::Error::custom)
        }
    };
}

scalar!(finite, |text| quantity::scalar(text, "ratio"));
scalar!(frequency, |text| quantity::scalar(text, "hz"));
scalar!(seconds, |text| quantity::scalar(text, "seconds"));
scalar!(pixels, |text| quantity::scalar(text, "pixels"));
scalar!(per_second, quantity::rate);
scalar!(pixels_per_second, |text| {
    quantity::scalar(composite(text, PIXELS, SECONDS), "ratio")
});

pub(super) fn pixel_count<'de, D: Deserializer<'de>>(decoder: D) -> Result<i64, D::Error> {
    Integer::deserialize(decoder)?
        .resolve(|text| quantity::exact(text, "pixels"))
        .map_err(de::Error::custom)
}

pub(super) fn optional_pixel_count<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<Option<i64>, D::Error> {
    Option::<Integer>::deserialize(decoder)?
        .map(|value| value.resolve(|text| quantity::exact(text, "pixels")))
        .transpose()
        .map_err(de::Error::custom)
}

pub(super) fn frame_count<'de, D: Deserializer<'de>>(decoder: D) -> Result<i64, D::Error> {
    Integer::deserialize(decoder)?
        .resolve(|text| quantity::exact(text, "frames"))
        .map_err(de::Error::custom)
}

pub(super) fn pixels_per_frame<'de, D: Deserializer<'de>>(decoder: D) -> Result<i64, D::Error> {
    Integer::deserialize(decoder)?
        .resolve(|text| quantity::exact(composite(text, PIXELS, FRAMES), "ratio"))
        .map_err(de::Error::custom)
}

pub(super) fn finite_list<'de, D: Deserializer<'de>>(decoder: D) -> Result<Vec<f64>, D::Error> {
    read_list(decoder, |text| quantity::scalar(text, "ratio"))
}

pub(super) fn pixel_list<'de, D: Deserializer<'de>>(decoder: D) -> Result<Vec<f64>, D::Error> {
    read_list(decoder, |text| quantity::scalar(text, "pixels"))
}

pub(super) fn radian_list<'de, D: Deserializer<'de>>(decoder: D) -> Result<Vec<f64>, D::Error> {
    read_list(decoder, |text| quantity::scalar(text, "radians"))
}

pub(super) fn angular_rate_list<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<Vec<f64>, D::Error> {
    read_list(decoder, |text| {
        quantity::scalar(composite(text, RADIANS, SECONDS), "ratio")
    })
}

pub(super) fn finite_array<'de, D: Deserializer<'de>, const N: usize>(
    decoder: D,
) -> Result<[f64; N], D::Error> {
    to_array(finite_list(decoder)?)
}

pub(super) fn optional_finite_array<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<Option<[f64; 3]>, D::Error> {
    #[derive(Deserialize)]
    struct Array(#[serde(deserialize_with = "finite_array")] [f64; 3]);
    Ok(Option::<Array>::deserialize(decoder)?.map(|value| value.0))
}

pub(super) fn frame_rate_array<'de, D: Deserializer<'de>>(
    decoder: D,
) -> Result<[f64; 3], D::Error> {
    to_array(read_list(decoder, |text| {
        quantity::scalar(composite(text, &[], FRAMES), "ratio")
    })?)
}

fn read_list<'de, D: Deserializer<'de>>(
    decoder: D,
    parse: impl Fn(&str) -> Result<f64, Error>,
) -> Result<Vec<f64>, D::Error> {
    Vec::<Scalar>::deserialize(decoder)?
        .into_iter()
        .map(|value| value.resolve(&parse).map_err(de::Error::custom))
        .collect()
}

fn to_array<const N: usize, E: de::Error>(values: Vec<f64>) -> Result<[f64; N], E> {
    values
        .try_into()
        .map_err(|_: Vec<_>| E::custom(format!("expected {N} light components")))
}

fn composite<'a>(text: &'a str, numerator: &[&str], denominator: &[&str]) -> &'a str {
    let Some((left, right)) = text.rsplit_once('/') else {
        return text;
    };
    if !denominator.contains(&right.trim()) {
        return text;
    }
    if numerator.is_empty() {
        return left.trim_end();
    }
    numerator
        .iter()
        .find_map(|unit| left.trim_end().strip_suffix(unit))
        .unwrap_or(text)
}

const PIXELS: &[&str] = &["pixel", "pixels", "px"];
const FRAMES: &[&str] = &["frame", "frames"];
const SECONDS: &[&str] = &["second", "seconds", "s"];
const RADIANS: &[&str] = &["radian", "radians", "rad"];
