//! Active voice and trigger state shared by sampler and synth traces.

use crate::{
    error::Error, identifier::Identifier, quantity, samples::eligibility::Trigger,
    time::deserialize_signed_tick,
};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveVoice {
    pub voice_id: Identifier,
    pub part: Identifier,
    pub trigger_id: Option<Identifier>,
    pub template: Identifier,
    pub key: Option<i64>,
    #[serde(default)]
    pub template_trigger: Trigger,
    pub choke_group: Option<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveTrigger {
    pub part: Identifier,
    pub trigger_id: Identifier,
    pub key: i64,
    pub velocity: f64,
    #[serde(default, deserialize_with = "quantity::deserialize_optional_hertz")]
    pub pitch_hz: Option<f64>,
    #[serde(default)]
    pub templates: Vec<Identifier>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logical_release_templates: Vec<Identifier>,
    #[serde(
        default,
        deserialize_with = "read_release_velocity",
        skip_serializing_if = "Option::is_none"
    )]
    pub release_velocity: Option<f64>,
    #[serde(default)]
    pub physically_released: bool,
    #[serde(default)]
    pub logical_released: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleSnapshot {
    #[serde(deserialize_with = "deserialize_signed_tick")]
    pub tick: i64,
    pub ordinal: u64,
    #[serde(default, deserialize_with = "read_unique_voices")]
    pub voices: Vec<ActiveVoice>,
    #[serde(default)]
    pub triggers: Vec<ActiveTrigger>,
}

/// Locate the prior trigger to remove before reusing its ID in the same part.
pub fn reusable_trigger_index(
    triggers: &[ActiveTrigger],
    voices: &[ActiveVoice],
    part: &Identifier,
    trigger_id: &Identifier,
) -> Result<Option<usize>, Error> {
    let Some((index, previous)) = triggers
        .iter()
        .enumerate()
        .find(|(_, trigger)| &trigger.part == part && &trigger.trigger_id == trigger_id)
    else {
        return Ok(None);
    };
    if !previous.logical_released
        || voices
            .iter()
            .any(|voice| &voice.part == part && voice.trigger_id.as_ref() == Some(trigger_id))
    {
        return Err(Error::Invalid(
            "trigger ID is still active in this part".into(),
        ));
    }
    Ok(Some(index))
}

pub(crate) fn read_unique_voices<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ActiveVoice>, D::Error> {
    let voices = Vec::<ActiveVoice>::deserialize(deserializer)?;
    let mut ids = BTreeSet::new();
    if voices.iter().any(|voice| !ids.insert(&voice.voice_id)) {
        return Err(de::Error::custom("duplicate active voice ID"));
    }
    Ok(voices)
}

fn read_release_velocity<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<f64>, D::Error> {
    let value = Option::<f64>::deserialize(deserializer)?;
    if value.is_some_and(|velocity| !(0.0..=1.0).contains(&velocity)) {
        return Err(de::Error::custom("release velocity must be in [0, 1]"));
    }
    Ok(value)
}
