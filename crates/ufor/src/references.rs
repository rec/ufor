//! Structured recording references, independent of command-line syntax.

use crate::error::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "RecordSelectorDefinition")]
pub struct RecordSelector {
    source: String,
    track: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<u64>,
}

impl RecordSelector {
    pub fn new(source: String, track: String, channel: Option<u64>) -> Result<Self, Error> {
        if source.is_empty() || track.is_empty() {
            return Err(Error::Invalid(
                "record selector source and track must be nonempty".into(),
            ));
        }
        Ok(Self {
            source,
            track,
            channel,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn track(&self) -> &str {
        &self.track
    }

    pub fn channel(&self) -> Option<u64> {
        self.channel
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordSelectorDefinition {
    source: String,
    track: String,
    channel: Option<u64>,
}

impl TryFrom<RecordSelectorDefinition> for RecordSelector {
    type Error = Error;

    fn try_from(value: RecordSelectorDefinition) -> Result<Self, Error> {
        Self::new(value.source, value.track, value.channel)
    }
}
