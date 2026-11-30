//! Portable sample traversal declarations in native asset frames.
use super::crossfade::Crossfade;
use crate::modulation::Parameter;
use crate::time::deserialize_frame;
use crate::{error::Error, identifier::Identifier, number::Rational, quantity};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeStruct};
use serde_json::value::RawValue;

/// Combine latched onset crossfades with instrument, slot and variation volume.
/// The three decibel values are added in that order before conversion.
pub fn onset_gain(
    fades: &[Crossfade],
    key: Option<i64>,
    velocity: f64,
    volume_db: [f64; 3],
) -> Result<f64, Error> {
    let mut gain = 1.0;
    for fade in fades {
        if let Some(weight) = fade.onset_weight(key, velocity)? {
            gain *= weight;
        }
    }
    let [instrument, slot, variation] = volume_db;
    let db = quantity::finite(instrument + slot + variation)?;
    quantity::finite(gain * 10_f64.powf(db / 20.0))
}

/// Apply two layers of cents to the base pitch ratio or an already scaled step.
pub fn tuned_pitch_ratio(base: f64, tuning_cents: f64, layer_cents: f64) -> Result<f64, Error> {
    let cents = quantity::finite(tuning_cents + layer_cents)?;
    let result = quantity::finite(base * (cents / 1200.0).exp2())?;
    if result <= 0.0 {
        return Err(Error::NonpositiveResult);
    }
    Ok(result)
}

/// Convert a pitch ratio into cursor units using the decoded asset rate.
pub fn sample_step(pitch_ratio: f64, native_rate: f64) -> Result<f64, Error> {
    let step = quantity::finite(pitch_ratio * native_rate)?;
    if step <= 0.0 || native_rate <= 0.0 {
        return Err(Error::NonpositiveResult);
    }
    Ok(step)
}

/// Return the declared upper bound for a layer's playback tuning in cents.
pub fn maximum_tuning_cents(static_cents: f64, parameters: &[Parameter]) -> f64 {
    parameters
        .iter()
        .find(|parameter| {
            let target = parameter.target();
            target.name().as_str() == "processing" && target.parameter().as_str() == "tuning_cents"
        })
        .map_or(static_cents, Parameter::maximum)
}

/// Bound the cursor advance for a control batch.
///
/// Infinity requests one-frame batches for finite traversal when the bound
/// cannot be represented. The renderer still validates the actual pitch.
pub fn maximum_sample_step(base: f64, native_rate: f64, common_cents: f64, slot_cents: f64) -> f64 {
    tuned_pitch_ratio(base, common_cents, slot_cents)
        .and_then(|ratio| sample_step(ratio, native_rate))
        .unwrap_or(f64::INFINITY)
}

/// Authored note and velocity ranges with an optional sample pitch reference.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "MappingDefinition", into = "MappingDefinition")]
pub struct Mapping(MappingDefinition);

impl Mapping {
    pub(crate) fn note_range(&self) -> std::ops::RangeInclusive<i64> {
        self.0.lowest_key..=self.0.highest_key
    }

    pub fn pitch_tracking(&self) -> bool {
        self.0.pitch_tracking
    }

    pub fn reference_pitch_hz(&self) -> Option<f64> {
        self.0.reference_pitch_hz
    }

    pub(crate) fn accepts_note(&self, key: i64, velocity: f64) -> bool {
        self.note_range().contains(&key)
            && (self.0.minimum_velocity..=self.0.maximum_velocity).contains(&velocity)
    }

    pub(crate) fn event_key(&self) -> Option<i64> {
        self.0.event_key
    }

    pub(super) fn has_sustain_mapping(&self) -> bool {
        !self.0.pitch_tracking
            && self
                .0
                .event_key
                .is_some_and(|key| (self.0.lowest_key..=self.0.highest_key).contains(&key))
    }

    /// Resolve pitch without the asset or output sample-rate conversion.
    pub fn pitch_ratio(
        &self,
        pitch_hz: Option<f64>,
        tuning_cents: f64,
        variation_cents: f64,
    ) -> Result<f64, Error> {
        let ratio = if self.0.pitch_tracking {
            let pitch = pitch_hz
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or_else(|| {
                    invalid("Pitch-tracked sample requires positive resolved pitch_hz")
                })?;
            pitch
                / self
                    .0
                    .reference_pitch_hz
                    .expect("validated pitch reference")
        } else {
            1.0
        };
        tuned_pitch_ratio(ratio, tuning_cents, variation_cents)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MappingDefinition {
    lowest_key: i64,
    highest_key: i64,
    #[serde(
        default,
        deserialize_with = "quantity::deserialize_optional_hertz",
        skip_serializing_if = "Option::is_none"
    )]
    reference_pitch_hz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_key: Option<i64>,
    #[serde(default)]
    minimum_velocity: f64,
    #[serde(default = "one")]
    maximum_velocity: f64,
    #[serde(default = "enabled")]
    pitch_tracking: bool,
}

impl TryFrom<MappingDefinition> for Mapping {
    type Error = Error;

    fn try_from(value: MappingDefinition) -> Result<Self, Error> {
        if value.lowest_key > value.highest_key {
            return Err(invalid("lowest_key must not exceed highest_key"));
        }
        if !(0.0..=1.0).contains(&value.minimum_velocity)
            || !(value.minimum_velocity..=1.0).contains(&value.maximum_velocity)
        {
            return Err(invalid("Mapping velocity bounds must be ordered in [0, 1]"));
        }
        if value.pitch_tracking && value.reference_pitch_hz.is_none() {
            return Err(invalid("pitch_tracking requires reference_pitch_hz"));
        }
        if value.reference_pitch_hz.is_some_and(|value| value <= 0.0) {
            return Err(invalid("reference_pitch_hz must be positive"));
        }
        Ok(Self(value))
    }
}

impl From<Mapping> for MappingDefinition {
    fn from(value: Mapping) -> Self {
        value.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Forward,
    Backward,
    Mirror,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    #[default]
    WhileHeld,
    OneShot,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    #[default]
    UntilRelease,
    ThroughRelease,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopCrossfadeMode {
    #[default]
    Overlap,
    PreEntry,
}

impl LoopCrossfadeMode {
    fn is_overlap(&self) -> bool {
        *self == Self::Overlap
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Playback {
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub mode: PlaybackMode,
}

/// Slot overrides with exact start timing and an optional additional-play budget.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "SlotDefinition<'_>")]
pub struct SlotPlayback {
    direction: Option<Direction>,
    mode: Option<PlaybackMode>,
    additional_plays: Option<u64>,
    repeat_span_frames: Option<i64>,
    pub(super) start_delay: Rational,
    end_fade_seconds: f64,
    end_hold_release_time_constant_seconds: Option<f64>,
}

impl Default for SlotPlayback {
    fn default() -> Self {
        Self {
            direction: None,
            mode: None,
            additional_plays: None,
            repeat_span_frames: None,
            start_delay: 0.into(),
            end_fade_seconds: 0.0,
            end_hold_release_time_constant_seconds: None,
        }
    }
}

impl Serialize for SlotPlayback {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct(
            "SlotPlayback",
            2 + usize::from(self.direction.is_some())
                + usize::from(self.mode.is_some())
                + usize::from(self.additional_plays.is_some())
                + usize::from(self.repeat_span_frames.is_some())
                + usize::from(self.end_hold_release_time_constant_seconds.is_some()),
        )?;
        if let Some(direction) = self.direction {
            fields.serialize_field("direction", &direction)?;
        }
        if let Some(mode) = self.mode {
            fields.serialize_field("mode", &mode)?;
        }
        if let Some(additional) = self.additional_plays {
            match additional.checked_add(1) {
                Some(total) => fields.serialize_field("play_count", &total)?,
                None => fields.serialize_field("play_count", &(u128::from(additional) + 1))?,
            }
        }
        fields.serialize_field("start_delay_seconds", &format!("{} s", self.start_delay))?;
        if let Some(span) = self.repeat_span_frames {
            fields.serialize_field("repeat_span_frames", &span)?;
        }
        fields.serialize_field("end_fade_seconds", &self.end_fade_seconds)?;
        if let Some(time_constant) = self.end_hold_release_time_constant_seconds {
            fields.serialize_field("end_hold_release_time_constant_seconds", &time_constant)?;
        }
        fields.end()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedSlotPlayback {
    pub playback: Playback,
    pub additional_plays: u64,
    pub repeat_span_frames: Option<i64>,
    start_delay: Rational,
    pub end_fade_seconds: f64,
    pub end_hold_release_time_constant_seconds: Option<f64>,
}

impl SlotPlayback {
    pub(super) fn resolve_generated(&self) -> Result<ResolvedSlotPlayback, Error> {
        if self.direction.is_some()
            || self.mode.is_some()
            || self.additional_plays.is_some()
            || self.repeat_span_frames.is_some()
            || self.end_fade_seconds != 0.0
            || self.end_hold_release_time_constant_seconds.is_some()
        {
            return Err(invalid(
                "Generated sources do not use file traversal or offsets",
            ));
        }
        self.resolve(Playback::default())
    }

    pub(crate) fn check_toml(&self) -> Result<(), Error> {
        if self
            .additional_plays
            .is_some_and(|count| count >= i64::MAX as u64)
        {
            return Err(invalid(
                "TOML cannot represent play_count above 2^63 - 1; use JSON",
            ));
        }
        Ok(())
    }

    pub fn resolve(&self, defaults: Playback) -> Result<ResolvedSlotPlayback, Error> {
        let playback = Playback {
            direction: self.direction.unwrap_or(defaults.direction),
            mode: self.mode.unwrap_or(defaults.mode),
        };
        if self.additional_plays.is_some()
            && playback.mode != PlaybackMode::OneShot
            && self.repeat_span_frames.is_none()
        {
            return Err(invalid("play_count requires one_shot"));
        }
        if self.repeat_span_frames.is_some() && playback.direction == Direction::Mirror {
            return Err(invalid(
                "An explicit repeat span requires directional playback",
            ));
        }
        if self.repeat_span_frames.is_none()
            && self.end_hold_release_time_constant_seconds.is_some()
            && (playback.mode != PlaybackMode::OneShot || playback.direction == Direction::Mirror)
        {
            return Err(invalid(
                "Held sample end requires non-mirrored one_shot playback",
            ));
        }
        Ok(ResolvedSlotPlayback {
            playback,
            additional_plays: self.additional_plays.unwrap_or(0),
            repeat_span_frames: self.repeat_span_frames,
            start_delay: self.start_delay,
            end_fade_seconds: self.end_fade_seconds,
            end_hold_release_time_constant_seconds: self.end_hold_release_time_constant_seconds,
        })
    }
}

impl ResolvedSlotPlayback {
    /// Round the combined slot and variation delay up to an output frame.
    pub fn delay_frames(&self, variation: Rational, sample_rate: i64) -> Result<i64, Error> {
        if variation < 0.into() || sample_rate <= 0 {
            return Err(invalid(
                "sample delay requires a nonnegative variation and positive sample rate",
            ));
        }
        Ok(self
            .start_delay
            .checked_add(variation)?
            .checked_mul(sample_rate.into())?
            .ceil())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlotDefinition<'a> {
    #[serde(default)]
    direction: Option<Direction>,
    #[serde(default)]
    mode: Option<PlaybackMode>,
    #[serde(default, borrow)]
    play_count: Option<&'a RawValue>,
    #[serde(default)]
    repeat_span_frames: Option<i64>,
    #[serde(default, borrow)]
    start_delay_seconds: Option<&'a RawValue>,
    #[serde(default, deserialize_with = "seconds")]
    end_fade_seconds: f64,
    #[serde(default, deserialize_with = "quantity::deserialize_optional_seconds")]
    end_hold_release_time_constant_seconds: Option<f64>,
}

impl TryFrom<SlotDefinition<'_>> for SlotPlayback {
    type Error = Error;

    fn try_from(value: SlotDefinition<'_>) -> Result<Self, Error> {
        let additional_plays = value
            .play_count
            .map(|count| {
                let text = count.get();
                if text == "18446744073709551616" {
                    return Ok(u64::MAX);
                }
                text.parse::<u64>()
                    .ok()
                    .and_then(|plays| plays.checked_sub(1))
                    .ok_or_else(|| {
                        invalid("play_count must be a positive integer no greater than 2^64")
                    })
            })
            .transpose()?;
        let start_delay = match value.start_delay_seconds {
            None => 0.into(),
            Some(raw) => {
                let text = raw.get();
                if text.starts_with('"') {
                    let value: String =
                        serde_json::from_str(text).map_err(|error| invalid(error.to_string()))?;
                    quantity::exact(&value, "seconds")?
                } else {
                    quantity::exact(text, "seconds")?
                }
            }
        };
        if start_delay < 0.into() || value.end_fade_seconds < 0.0 {
            return Err(invalid(
                "sample start delay and end fade must be nonnegative",
            ));
        }
        if value
            .end_hold_release_time_constant_seconds
            .is_some_and(|time_constant| !time_constant.is_finite() || time_constant <= 0.0)
        {
            return Err(invalid(
                "Held sample end requires a finite positive release time constant",
            ));
        }
        if let Some(span) = value.repeat_span_frames {
            if span <= 0
                || additional_plays.is_none_or(|plays| plays == 0)
                || value.direction == Some(Direction::Mirror)
                || value.end_fade_seconds > 0.0
            {
                return Err(invalid(
                    "An explicit repeat span requires multiple directional plays without end fade",
                ));
            }
        } else if value.end_hold_release_time_constant_seconds.is_some()
            && (value.end_fade_seconds > 0.0
                || additional_plays.is_some_and(|plays| plays > 0)
                || value.mode == Some(PlaybackMode::WhileHeld)
                || value.direction == Some(Direction::Mirror))
        {
            return Err(invalid(
                "Held sample end requires a single non-mirrored one_shot without end fade",
            ));
        }
        Ok(Self {
            direction: value.direction,
            mode: value.mode,
            additional_plays,
            repeat_span_frames: value.repeat_span_frames,
            start_delay,
            end_fade_seconds: value.end_fade_seconds,
            end_hold_release_time_constant_seconds: value.end_hold_release_time_constant_seconds,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "SliceDefinition", into = "SliceDefinition")]
pub struct Slice(SliceDefinition);

impl Slice {
    pub(super) fn validate_repeat_span(&self, playback: Playback, span: i64) -> Result<(), Error> {
        if span <= 0
            || span >= self.end_frame() - self.start_frame()
            || playback.direction == Direction::Mirror
            || self.loop_settings().is_some()
        {
            return Err(invalid(
                "An explicit repeat span requires a shorter directional slice span without loops",
            ));
        }
        Ok(())
    }
    pub(super) fn validate_end_hold(&self, playback: Playback) -> Result<(), Error> {
        if playback.mode != PlaybackMode::OneShot
            || playback.direction == Direction::Mirror
            || self.loop_settings().is_some()
            || self.end_frame() - self.start_frame() < 2
        {
            return Err(invalid(
                "Held sample end requires a non-mirrored one_shot with at least two frames and no loop",
            ));
        }
        Ok(())
    }
    pub fn name(&self) -> &Identifier {
        &self.0.name
    }

    pub fn asset(&self) -> &Identifier {
        &self.0.asset
    }

    pub fn start_frame(&self) -> i64 {
        self.0.start_frame
    }

    pub fn end_frame(&self) -> i64 {
        self.0.end_frame
    }

    pub fn loop_settings(&self) -> Option<&Loop> {
        self.0.loop_settings.as_ref()
    }

    /// Validate a resolved playback against the available decoded frames.
    /// The repeat budget counts additional plays after the first.
    pub fn validate_playback(
        &self,
        playback: Playback,
        available_frames: i64,
        additional_plays: u64,
    ) -> Result<(), Error> {
        if self.end_frame() > available_frames {
            return Err(invalid("Sample slice exceeds decoded audio"));
        }
        if additional_plays > 0 && playback.mode != PlaybackMode::OneShot {
            return Err(invalid("Repeated sample playback requires one_shot mode"));
        }
        if let Some(loop_settings) = self.loop_settings() {
            if playback.mode != PlaybackMode::WhileHeld {
                return Err(invalid("Sample loops require while_held playback"));
            }
            if playback.direction == Direction::Mirror && loop_settings.crossfade_frames() > 0 {
                return Err(invalid("Mirror loops cannot crossfade"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "LoopDefinition", into = "LoopDefinition")]
pub struct Loop(LoopDefinition);

impl Loop {
    pub fn start_frame(&self) -> i64 {
        self.0.start_frame
    }

    pub fn end_frame(&self) -> i64 {
        self.0.end_frame
    }

    pub fn mode(&self) -> LoopMode {
        self.0.mode
    }

    pub fn direction(&self) -> Direction {
        self.0.direction
    }

    pub fn crossfade_frames(&self) -> i64 {
        self.0.crossfade_frames
    }

    pub fn crossfade_mode(&self) -> LoopCrossfadeMode {
        self.0.crossfade_mode
    }

    pub fn repeat_count(&self) -> Option<u64> {
        self.0.repeat_count
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SliceDefinition {
    name: Identifier,
    asset: Identifier,
    #[serde(default, deserialize_with = "deserialize_frame")]
    start_frame: i64,
    #[serde(deserialize_with = "deserialize_frame")]
    end_frame: i64,
    #[serde(rename = "loop", default, skip_serializing_if = "Option::is_none")]
    loop_settings: Option<Loop>,
}

impl TryFrom<SliceDefinition> for Slice {
    type Error = Error;

    fn try_from(value: SliceDefinition) -> Result<Self, Error> {
        if value.start_frame < 0 || value.end_frame <= value.start_frame {
            return Err(invalid("end_frame must exceed the nonnegative start_frame"));
        }
        if value.loop_settings.as_ref().is_some_and(|settings| {
            settings.start_frame() < value.start_frame || settings.end_frame() > value.end_frame
        }) {
            return Err(invalid("Loop must be contained in the slice interval"));
        }
        Ok(Self(value))
    }
}

impl From<Slice> for SliceDefinition {
    fn from(value: Slice) -> Self {
        value.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LoopDefinition {
    #[serde(deserialize_with = "deserialize_frame")]
    start_frame: i64,
    #[serde(deserialize_with = "deserialize_frame")]
    end_frame: i64,
    #[serde(default)]
    mode: LoopMode,
    #[serde(default)]
    direction: Direction,
    #[serde(default, deserialize_with = "deserialize_frame")]
    crossfade_frames: i64,
    #[serde(default, skip_serializing_if = "LoopCrossfadeMode::is_overlap")]
    crossfade_mode: LoopCrossfadeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeat_count: Option<u64>,
}

impl TryFrom<LoopDefinition> for Loop {
    type Error = Error;

    fn try_from(value: LoopDefinition) -> Result<Self, Error> {
        if value.start_frame < 0 || value.end_frame <= value.start_frame {
            return Err(invalid("A loop requires ordered nonnegative frames"));
        }
        let length = value.end_frame - value.start_frame;
        if length < 2 {
            return Err(invalid("A loop must contain at least two frames"));
        }
        if value.direction == Direction::Mirror && value.crossfade_frames != 0 {
            return Err(invalid("Mirror loops cannot crossfade"));
        }
        if value.crossfade_frames < 0 {
            return Err(invalid("Loop crossfade frames must be nonnegative"));
        }
        if value.crossfade_mode == LoopCrossfadeMode::Overlap
            && value.crossfade_frames != 0
            && !(2..=(length - 1) / 2).contains(&value.crossfade_frames)
        {
            return Err(invalid(
                "Loop crossfade must occupy less than half the loop and contain at least two frames",
            ));
        }
        Ok(Self(value))
    }
}

impl From<Loop> for LoopDefinition {
    fn from(value: Loop) -> Self {
        value.0
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn seconds<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    quantity::deserialize_scalar(d, "seconds")
}

fn one() -> f64 {
    1.0
}

fn enabled() -> bool {
    true
}
