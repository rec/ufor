//! Authored asset identities and source declarations.

use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

mod unicode;
mod validation;
use validation::UrlKind;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "AssetWire")]
pub struct Asset {
    name: Identifier,
    location: Location,
    encoding: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<ContentIdentity>,
}

impl Asset {
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn location(&self) -> &Location {
        &self.location
    }

    pub fn encoding(&self) -> &str {
        &self.encoding
    }

    pub fn content(&self) -> Option<&ContentIdentity> {
        self.content.as_ref()
    }

    pub(crate) fn check_toml(&self) -> Result<(), Error> {
        if let Location::PythonProvider { arguments, .. } = &self.location {
            if arguments.values().any(contains_null) {
                return Err(invalid(
                    "TOML cannot represent null provider arguments; use JSON",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Location {
    RelativeFile {
        path: String,
    },
    VolumeFile {
        volume_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        volume_name: Option<String>,
        path: String,
    },
    Download {
        url: String,
    },
    GitFile {
        repository: String,
        commit: String,
        path: String,
    },
    Stream {
        url: String,
        transport: Identifier,
    },
    PythonProvider {
        module: String,
        function: String,
        delivery: Delivery,
        #[serde(default)]
        arguments: Map<String, Value>,
    },
}

impl Location {
    pub fn is_finite_audio_source(&self) -> bool {
        !matches!(
            self,
            Self::Stream { .. }
                | Self::PythonProvider {
                    delivery: Delivery::Callback | Delivery::ClientBuffer,
                    ..
                }
        )
    }

    fn is_encoded(&self) -> bool {
        !matches!(self, Self::Stream { .. } | Self::PythonProvider { .. })
    }

    fn validate(&self) -> Result<(), Error> {
        match self {
            Self::RelativeFile { path } => portable_path(path),
            Self::VolumeFile {
                volume_id,
                volume_name,
                path,
            } => {
                if volume_id.is_empty() || volume_name.as_ref().is_some_and(String::is_empty) {
                    return Err(invalid("volume identity and display name must be nonempty"));
                }
                portable_path(path)
            }
            Self::GitFile {
                repository,
                commit,
                path,
            } => {
                validation::url(repository, UrlKind::Git)?;
                if !matches!(commit.len(), 40 | 64) || !lower_hex(commit) {
                    return Err(invalid("Git file requires a full lowercase commit ID"));
                }
                portable_path(path)
            }
            Self::Download { url } => validation::url(url, UrlKind::Download),
            Self::Stream { url, .. } => validation::url(url, UrlKind::Stream),
            Self::PythonProvider {
                module,
                function,
                arguments,
                ..
            } => validation::provider(module, function, arguments),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Buffer,
    Callback,
    ClientBuffer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentIdentity {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "byte_length"
    )]
    pub byte_length: Option<u64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "sha256",
        default
    )]
    pub sha256: Option<String>,
}

fn byte_length<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ByteLength {
        Count(u64),
        Quantity(String),
    }
    match Option::<ByteLength>::deserialize(d)? {
        None => Ok(None),
        Some(ByteLength::Count(count)) => Ok(Some(count)),
        Some(ByteLength::Quantity(text)) => {
            let count = crate::quantity::exact(&text, "bytes").map_err(serde::de::Error::custom)?;
            if count.denominator() != 1 || count.numerator() < 0 {
                return Err(serde::de::Error::custom(
                    "byte length must be a nonnegative integer",
                ));
            }
            Ok(Some(count.numerator() as u64))
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetWire {
    name: Identifier,
    location: Location,
    encoding: String,
    content: Option<ContentIdentity>,
}

impl TryFrom<AssetWire> for Asset {
    type Error = Error;

    fn try_from(wire: AssetWire) -> Result<Self, Error> {
        nonempty(&wire.encoding, "asset encoding")?;
        wire.location.validate()?;
        if wire.location.is_encoded() != wire.content.is_some() {
            return Err(invalid(if wire.location.is_encoded() {
                "encoded asset requires a content identity"
            } else {
                "stream or provider must not declare a content identity"
            }));
        }
        Ok(Self {
            name: wire.name,
            location: wire.location,
            encoding: wire.encoding,
            content: wire.content,
        })
    }
}

fn portable_path(path: &str) -> Result<(), Error> {
    let has_scheme = path
        .trim_start_matches(|character| character <= '\u{20}')
        .split_once(':')
        .is_some_and(|(prefix, _)| {
            let mut bytes = prefix
                .bytes()
                .filter(|c| !matches!(c, b'\t' | b'\r' | b'\n'));
            bytes.next().is_some_and(|c| c.is_ascii_alphabetic())
                && bytes.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
        });
    if has_scheme
        || path.contains('\\')
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(invalid("asset path must remain inside its declared root"));
    }
    Ok(())
}

fn sha256<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(d)?;
    if value
        .as_ref()
        .is_some_and(|value| value.len() != 64 || !lower_hex(value))
    {
        return Err(serde::de::Error::custom(
            "expected a lowercase SHA-256 digest",
        ));
    }
    Ok(value)
}

fn lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn nonempty(value: &str, field: &str) -> Result<(), Error> {
    if value.is_empty() {
        return Err(invalid(format!("{field} must be nonempty")));
    }
    Ok(())
}

fn contains_null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.iter().any(contains_null),
        Value::Object(fields) => fields.values().any(contains_null),
        _ => false,
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
