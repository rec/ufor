//! Ordered retirement actions for a selected batch of instrument voices.

use crate::{error::Error, identifier::Identifier, instrument_trace::ActiveVoice};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    tick: i64,
    ordinal: u64,
    part: Identifier,
    key: Option<i64>,
    voices: Vec<ActiveVoice>,
    chokes: Vec<Choke>,
    count: u64,
    policy: Option<VoicePolicy>,
    #[serde(default)]
    pool_counts: BTreeMap<Identifier, u64>,
    #[serde(default)]
    pools: BTreeMap<Identifier, VoicePolicy>,
    #[serde(default)]
    pool_by_template: BTreeMap<Identifier, Option<Identifier>>,
    note_admission: Option<NoteAdmission>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NoteAdmission {
    pub velocity: f64,
    pub velocities: BTreeMap<Identifier, f64>,
    pub incoming: Vec<Identifier>,
    pub pools: Vec<NoteVoicePool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NoteVoicePool {
    pub name: Identifier,
    pub templates: Vec<Identifier>,
    pub maximum_voices: NonZeroU64,
    #[serde(default)]
    pub victim: NoteVoiceVictim,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoteVoiceVictim {
    #[default]
    Oldest,
    QuietestEligible,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "ChokeDefinition")]
pub struct Choke {
    group: Identifier,
    mode: ChokeMode,
    fade_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_time_constant_seconds: Option<f64>,
}

impl Choke {
    pub fn new(
        group: Identifier,
        mode: ChokeMode,
        fade_seconds: Option<f64>,
    ) -> Result<Self, Error> {
        match (mode, fade_seconds) {
            (ChokeMode::Fade, Some(seconds)) if seconds.is_finite() && seconds > 0.0 => {}
            (ChokeMode::Immediate | ChokeMode::Release, None) => {}
            _ => return Err(Error::Invalid("invalid choke fade duration".into())),
        }
        Ok(Self {
            group,
            mode,
            fade_seconds,
            release_time_constant_seconds: None,
        })
    }

    pub fn with_release_time_constant(mut self, seconds: f64) -> Result<Self, Error> {
        if self.mode != ChokeMode::Release || !seconds.is_finite() || seconds < 0.0 {
            return Err(Error::Invalid("invalid choke release time constant".into()));
        }
        self.release_time_constant_seconds = Some(seconds);
        Ok(self)
    }

    pub fn group(&self) -> &Identifier {
        &self.group
    }

    pub fn mode(&self) -> ChokeMode {
        self.mode
    }

    pub fn fade_seconds(&self) -> Option<f64> {
        self.fade_seconds
    }

    pub fn release_time_constant_seconds(&self) -> Option<f64> {
        self.release_time_constant_seconds
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChokeDefinition {
    group: Identifier,
    mode: ChokeMode,
    #[serde(
        default,
        deserialize_with = "crate::quantity::deserialize_optional_seconds"
    )]
    fade_seconds: Option<f64>,
    #[serde(
        default,
        deserialize_with = "crate::quantity::deserialize_optional_seconds"
    )]
    release_time_constant_seconds: Option<f64>,
}

impl TryFrom<ChokeDefinition> for Choke {
    type Error = Error;

    fn try_from(value: ChokeDefinition) -> Result<Self, Error> {
        let choke = Self::new(value.group, value.mode, value.fade_seconds)?;
        match value.release_time_constant_seconds {
            Some(seconds) => choke.with_release_time_constant(seconds),
            None => Ok(choke),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChokeMode {
    Immediate,
    Release,
    Fade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VoicePolicy {
    pub maximum_voices: NonZeroU64,
    #[serde(default)]
    pub same_key: SameKey,
    #[serde(default)]
    pub overflow: Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VoicePool {
    pub name: Identifier,
    pub policy: VoicePolicy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SameKey {
    #[default]
    Stack,
    Release,
    Replace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    #[default]
    ReleaseOldest,
    ReplaceOldest,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    LogicalRelease,
    Choke,
    SameKey,
    VoiceLimit,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Release,
    Stop,
    Fade,
}

#[derive(Debug, Serialize)]
pub struct Retirement {
    kind: &'static str,
    pub tick: i64,
    pub ordinal: u64,
    pub voice_id: Identifier,
    pub cause: Cause,
    pub action: Action,
    pub fade_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_time_constant_seconds: Option<f64>,
}

impl Admission {
    /// Resolve chokes, note pools, per-part pools, then the global voice policy.
    pub fn retirements(&self) -> Result<Vec<Retirement>, Error> {
        self.retirements_for(&self.voices)
    }

    pub(crate) fn trace_batch(
        tick: i64,
        ordinal: u64,
        part: Identifier,
        key: Option<i64>,
        chokes: Vec<Choke>,
        count: u64,
        policy: Option<VoicePolicy>,
    ) -> Self {
        Self {
            tick,
            ordinal,
            part,
            key,
            voices: Vec::new(),
            chokes,
            count,
            policy,
            pool_counts: BTreeMap::new(),
            pools: BTreeMap::new(),
            pool_by_template: BTreeMap::new(),
            note_admission: None,
        }
    }

    pub(crate) fn with_pools(
        mut self,
        counts: BTreeMap<Identifier, u64>,
        policies: &BTreeMap<Identifier, VoicePolicy>,
        by_template: &BTreeMap<Identifier, Option<Identifier>>,
    ) -> Self {
        self.pool_counts = counts;
        self.pools.clone_from(policies);
        self.pool_by_template.clone_from(by_template);
        self
    }

    pub(crate) fn with_note_admission(mut self, notes: NoteAdmission) -> Self {
        self.note_admission = Some(notes);
        self
    }

    pub(crate) fn retirements_for(&self, voices: &[ActiveVoice]) -> Result<Vec<Retirement>, Error> {
        let mut ids = BTreeSet::new();
        if voices.iter().any(|voice| !ids.insert(&voice.voice_id)) {
            return Err(Error::Invalid("duplicate active voice ID".into()));
        }
        let mut plan = Plan {
            batch: self,
            remaining: voices.iter().collect(),
            actions: Vec::new(),
        };
        for voice in voices.iter().filter(|voice| voice.part == self.part) {
            let mut release = false;
            let mut immediate = false;
            let mut fade: Option<f64> = None;
            let mut release_time_constant: Option<f64> = None;
            for rule in self
                .chokes
                .iter()
                .filter(|rule| Some(&rule.group) == voice.choke_group.as_ref())
            {
                match rule.mode {
                    ChokeMode::Immediate => immediate = true,
                    ChokeMode::Release => {
                        release = true;
                        if let Some(seconds) = rule.release_time_constant_seconds {
                            release_time_constant = Some(
                                release_time_constant
                                    .map_or(seconds, |minimum| minimum.min(seconds)),
                            );
                        }
                    }
                    ChokeMode::Fade => {
                        let seconds = rule.fade_seconds.expect("validated fade duration");
                        fade = Some(fade.map_or(seconds, |minimum| minimum.min(seconds)));
                    }
                }
            }
            match (immediate, release, fade) {
                (true, _, _) => plan.retire(voice, Cause::Choke, Action::Stop, None, None),
                (false, true, None) => plan.retire(
                    voice,
                    Cause::Choke,
                    Action::Release,
                    None,
                    release_time_constant,
                ),
                (false, false, Some(seconds)) => {
                    plan.retire(voice, Cause::Choke, Action::Fade, Some(seconds), None);
                }
                (false, true, Some(_)) => {
                    return Err(Error::Invalid(
                        "combined fade and envelope-release chokes are unsupported".into(),
                    ));
                }
                (false, false, None) => {}
            }
        }
        if let (Some(notes), Some(key)) = (&self.note_admission, self.key) {
            plan.apply_note_pools(notes, key)?;
        }
        for (pool, count) in &self.pool_counts {
            let policy = self
                .pools
                .get(pool)
                .ok_or_else(|| Error::Invalid(format!("unknown voice pool {}", pool.as_str())))?;
            plan.apply_policy(policy, *count, Some(pool))?;
        }
        if let Some(policy) = &self.policy {
            plan.apply_policy(policy, self.count, None)?;
        }
        Ok(plan.actions)
    }
}

struct Plan<'a> {
    batch: &'a Admission,
    remaining: Vec<&'a ActiveVoice>,
    actions: Vec<Retirement>,
}

impl Plan<'_> {
    fn apply_note_pools(&mut self, notes: &NoteAdmission, key: i64) -> Result<(), Error> {
        use crate::samples::eligibility::Trigger;

        if !(0.0..=1.0).contains(&notes.velocity)
            || notes.velocities.values().any(|v| !(0.0..=1.0).contains(v))
        {
            return Err(Error::Invalid("invalid note onset velocity".into()));
        }
        for pool in &notes.pools {
            if pool.templates.is_empty() {
                return Err(Error::Invalid("empty note voice pool".into()));
            }
            let members: BTreeSet<_> = pool.templates.iter().collect();
            let incoming = notes
                .incoming
                .iter()
                .filter(|n| members.contains(n))
                .count() as u64;
            if incoming == 0 {
                continue;
            }
            let capacity = pool.maximum_voices.get().saturating_sub(incoming);
            let mut scoped: Vec<_> = self
                .remaining
                .iter()
                .copied()
                .filter(|voice| {
                    voice.part == self.batch.part
                        && voice.key == Some(key)
                        && members.contains(&voice.template)
                        && voice.template_trigger == Trigger::Start
                        && voice.trigger_id.is_some()
                })
                .collect();
            let mut eligible = Vec::new();
            for &voice in &scoped {
                let id = voice
                    .trigger_id
                    .as_ref()
                    .expect("scoped voice has a trigger");
                let priority = match pool.victim {
                    NoteVoiceVictim::Oldest => 0.0,
                    NoteVoiceVictim::QuietestEligible => *notes
                        .velocities
                        .get(id)
                        .ok_or_else(|| Error::Invalid("Missing note onset velocity".into()))?,
                };
                if priority <= notes.velocity {
                    eligible.push((priority, voice));
                }
            }
            eligible.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("finite velocities"));
            for (_, victim) in eligible {
                if scoped.len() as u64 <= capacity {
                    break;
                }
                if !scoped.iter().any(|v| v.voice_id == victim.voice_id) {
                    continue;
                }
                let siblings: Vec<_> = self
                    .remaining
                    .iter()
                    .copied()
                    .filter(|v| {
                        v.part == self.batch.part
                            && v.trigger_id == victim.trigger_id
                            && v.template_trigger == Trigger::Start
                    })
                    .collect();
                scoped.retain(|v| !siblings.iter().any(|s| s.voice_id == v.voice_id));
                for voice in siblings {
                    self.retire(voice, Cause::SameKey, Action::Release, None, None);
                }
            }
        }
        Ok(())
    }

    fn apply_policy(
        &mut self,
        policy: &VoicePolicy,
        count: u64,
        pool: Option<&Identifier>,
    ) -> Result<(), Error> {
        let capacity = policy
            .maximum_voices
            .get()
            .checked_sub(count)
            .ok_or_else(|| {
                Error::Invalid(pool.map_or_else(
                    || "trigger batch exceeds maximum_voices".into(),
                    |name| format!("trigger batch exceeds voice pool {} limit", name.as_str()),
                ))
            })?;
        let mut scoped = Vec::new();
        for &voice in &self.remaining {
            if let Some(pool) = pool {
                if voice.part != self.batch.part {
                    continue;
                }
                let voice_pool = self
                    .batch
                    .pool_by_template
                    .get(&voice.template)
                    .ok_or_else(|| {
                        Error::Invalid(format!(
                            "missing voice pool assignment for {}",
                            voice.template.as_str()
                        ))
                    })?;
                if voice_pool.as_ref() != Some(pool) {
                    continue;
                }
            }
            if self.batch.key.is_some()
                && voice.key == self.batch.key
                && voice.part == self.batch.part
                && policy.same_key != SameKey::Stack
            {
                scoped.push((voice, true));
            } else {
                scoped.push((voice, false));
            }
        }
        let same_key_action = match policy.same_key {
            SameKey::Release => Action::Release,
            SameKey::Stack | SameKey::Replace => Action::Stop,
        };
        for &(voice, _) in scoped.iter().filter(|(_, matches)| *matches) {
            self.retire(voice, Cause::SameKey, same_key_action, None, None);
        }
        let survivors = scoped.into_iter().filter(|(_, matches)| !matches);
        let overflow = (survivors.clone().count() as u64).saturating_sub(capacity);
        let overflow_action = match policy.overflow {
            Overflow::ReleaseOldest => Action::Release,
            Overflow::ReplaceOldest => Action::Stop,
        };
        for (voice, _) in survivors.take(overflow as usize) {
            self.retire(voice, Cause::VoiceLimit, overflow_action, None, None);
        }
        Ok(())
    }

    fn retire(
        &mut self,
        voice: &ActiveVoice,
        cause: Cause,
        action: Action,
        fade_seconds: Option<f64>,
        release_time_constant_seconds: Option<f64>,
    ) {
        self.remaining.retain(|v| v.voice_id != voice.voice_id);
        self.actions.push(Retirement {
            kind: "voice_retirement",
            tick: self.batch.tick,
            ordinal: self.batch.ordinal,
            voice_id: voice.voice_id.clone(),
            cause,
            action,
            fade_seconds,
            release_time_constant_seconds,
        });
    }
}
