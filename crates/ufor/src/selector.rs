//! Literal score selection by library, name, tags, and address.

use crate::error::Error;
use std::{collections::BTreeSet, fmt, str::FromStr};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScoreSelector {
    library: Option<String>,
    name: Option<String>,
    tags: Vec<String>,
    address: Option<String>,
}

impl ScoreSelector {
    pub fn library(&self) -> Option<&str> {
        self.library.as_deref()
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    pub fn address(&self) -> Option<&str> {
        self.address.as_deref()
    }

    /// Match every supplied field. A suffixless address can name either a
    /// TOML score or a Python-authored score registered by the host.
    pub fn matches(
        &self,
        library: &str,
        name: Option<&str>,
        tags: &[String],
        address: &str,
    ) -> bool {
        self.library().is_none_or(|expected| expected == library)
            && self.name().is_none_or(|expected| Some(expected) == name)
            && self.tags.iter().all(|tag| tags.contains(tag))
            && self.address().is_none_or(|expected| {
                if expected.ends_with(".toml") || expected.ends_with(".py") {
                    expected == address
                } else {
                    address
                        .strip_suffix(".toml")
                        .or_else(|| address.strip_suffix(".py"))
                        == Some(expected)
                }
            })
    }
}

impl FromStr for ScoreSelector {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.chars().take(4097).count() > 4096 {
            return Err(Error::Limit("selector characters"));
        }
        let mut rest = text.trim_matches(whitespace);
        let library = if let Some((prefix, tail)) = rest.split_once(':') {
            let prefix = prefix.trim_matches(whitespace);
            validate_name(prefix, false)?;
            rest = tail;
            Some(prefix.into())
        } else {
            None
        };
        let address = if let Some((head, path)) = rest.split_once('/') {
            let address = format!("/{}", path.trim_matches(whitespace));
            validate_address(&address)?;
            rest = head;
            Some(address)
        } else {
            None
        };
        let mut words = rest.split('#');
        let first = words.next().unwrap_or("").trim_matches(whitespace);
        let name = if first.is_empty() {
            None
        } else {
            validate_name(first, true)?;
            Some(first.into())
        };
        let mut tags = Vec::new();
        let mut seen = BTreeSet::new();
        for word in words {
            let tag = word.trim_matches(whitespace);
            if tag.is_empty()
                || tag
                    .chars()
                    .any(|c| whitespace(c) || matches!(c, ':' | '#' | '/'))
            {
                return Err(invalid("invalid selector tag"));
            }
            if seen.insert(tag) {
                tags.push(format!("#{tag}"));
            }
        }
        Ok(Self {
            library,
            name,
            tags,
            address,
        })
    }
}

impl fmt::Display for ScoreSelector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(library) = self.library() {
            write!(formatter, "{library}:")?;
        }
        if let Some(name) = self.name() {
            formatter.write_str(name)?;
        }
        for tag in &self.tags {
            formatter.write_str(tag)?;
        }
        if let Some(address) = self.address() {
            formatter.write_str(address)?;
        }
        Ok(())
    }
}

fn whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn validate_name(value: &str, score: bool) -> Result<(), Error> {
    if value.is_empty()
        || value.trim_matches(whitespace) != value
        || value.contains([':', '#', '/'])
        || (score && value.contains(".*"))
    {
        return Err(invalid("invalid selector name"));
    }
    Ok(())
}

fn validate_address(address: &str) -> Result<(), Error> {
    let path = address
        .strip_prefix('/')
        .ok_or_else(|| invalid("invalid selector address"))?;
    if path.contains([':', '#', '\\'])
        || path.split('/').any(|part| {
            part.is_empty() || matches!(part, "." | "..") || part.trim_matches(whitespace) != part
        })
    {
        return Err(invalid("invalid selector address"));
    }
    Ok(())
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
