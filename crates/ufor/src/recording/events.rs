use super::invalid;
use crate::{error::Error, events::EventKind, identifier::Identifier};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EventTrack {
    pub name: Identifier,
    pub source_id: String,
    pub event_schema: EventSchema,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_kind: Option<EventKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timebase: Option<Identifier>,
    #[serde(default)]
    pub fragments: Vec<EventFragment>,
}

impl EventTrack {
    pub(super) fn exported_event(&self) -> Option<(&Identifier, EventKind)> {
        if self.event_schema != EventSchema::RecsEvents {
            return None;
        }
        Some((self.timebase.as_ref()?, self.event_kind?))
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.source_id.is_empty() {
            return Err(invalid("event source ID must be nonempty"));
        }
        if (self.event_schema == EventSchema::RecsEvents) != self.timebase.is_some() {
            return Err(invalid(
                "only native event streams declare a document timebase",
            ));
        }
        let timing = match self.event_schema {
            EventSchema::Midi => (EventTiming::Smf, Some(EventKind::Midi)),
            EventSchema::Osc => (EventTiming::OscJsonl, Some(EventKind::Osc)),
            EventSchema::RecsEvents => (EventTiming::RecsEvents, None),
        };
        if let (Some(expected), Some(kind)) = (timing.1, self.event_kind) {
            if expected != kind {
                return Err(invalid("event kind disagrees with its stream schema"));
            }
        }
        for fragment in &self.fragments {
            if fragment.timing != timing.0 {
                return Err(invalid(
                    "event fragment timing disagrees with its stream schema",
                ));
            }
            match (fragment.timing, fragment.start, fragment.end) {
                (EventTiming::RecsEvents, Some(start), Some(end)) if start <= end => {
                    if fragment.event_count != 0 && start == end {
                        return Err(invalid(
                            "nonempty event fragments require a nonempty extent",
                        ));
                    }
                }
                (EventTiming::RecsEvents, _, _) => {
                    return Err(invalid(
                        "native event fragments require an ordered temporal extent",
                    ));
                }
                (_, None, None) => (),
                _ => return Err(invalid("external event timing has no native extent")),
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventSchema {
    Midi,
    Osc,
    RecsEvents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventTiming {
    Smf,
    OscJsonl,
    RecsEvents,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EventFragment {
    pub asset: Identifier,
    pub event_count: u64,
    pub timing: EventTiming,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::time::deserialize_optional_signed_tick"
    )]
    pub start: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::time::deserialize_optional_signed_tick"
    )]
    pub end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_opened_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing_source: Option<String>,
}
