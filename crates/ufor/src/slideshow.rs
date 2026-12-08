//! Editable presentation declarations and recorded operator decisions.

pub mod playback;
mod selection;
pub use selection::resolve_selection;

use crate::{
    assets::Asset,
    envelfo::PreparationLimits,
    error::Error,
    identifier::Identifier,
    musical::header,
    quantity,
    time::{Timebase, deserialize_optional_tick, deserialize_tick},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SlideshowScore(ScoreWire);

impl SlideshowScore {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn tags(&self) -> &[String] {
        &self.0.tags
    }

    pub fn timebase(&self) -> &Timebase {
        &self.0.timebase
    }

    pub fn body(&self) -> &Slideshow {
        &self.0.body
    }
}

impl<'de> Deserialize<'de> for SlideshowScore {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        ScoreWire::deserialize(decoder)?
            .prepare(PreparationLimits::default())
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slideshow {
    pub assets: Vec<Asset>,
    #[serde(default)]
    pub selections: Vec<DirectorySelection>,
    pub items: Vec<Slide>,
    #[serde(default)]
    pub transitions: Vec<Transition>,
    #[serde(default)]
    pub default_advance: Advance,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accompaniment: Option<Accompaniment>,
    #[serde(default)]
    pub manual_audio: ManualAudioPolicy,
    #[serde(default)]
    pub captions: Vec<CaptionTrack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<SlideshowRun>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorySelection {
    pub name: Identifier,
    pub directory: String,
    #[serde(default)]
    pub recursive: bool,
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slide {
    pub name: Identifier,
    pub asset: Identifier,
    #[serde(deserialize_with = "deserialize_tick")]
    pub duration: i64,
    pub alt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub crop: Crop,
    #[serde(default, deserialize_with = "deserialize_rotation")]
    pub rotation: u16,
    #[serde(default)]
    pub fit: Fit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<Advance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue: Option<Identifier>,
    #[serde(default)]
    pub visual_kind: VisualKind,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_start: Option<i64>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_end: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Contain,
    Cover,
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Advance {
    #[default]
    Automatic,
    Manual,
    Cue,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualKind {
    #[default]
    Image,
    Video,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualAudioPolicy {
    #[default]
    Continue,
    Pause,
    Seek,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub outgoing: Identifier,
    pub incoming: Identifier,
    #[serde(default)]
    pub kind: TransitionKind,
    #[serde(default, deserialize_with = "deserialize_tick")]
    pub duration: i64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    #[default]
    Cut,
    Crossfade,
    Wipe,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Accompaniment {
    pub asset: Identifier,
    #[serde(deserialize_with = "deserialize_tick")]
    pub start: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub source_start: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub source_end: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Caption {
    #[serde(deserialize_with = "deserialize_tick")]
    pub start: i64,
    #[serde(deserialize_with = "deserialize_tick")]
    pub end: i64,
    pub language: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionTrack {
    pub language: String,
    #[serde(default)]
    pub captions: Vec<Caption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<Identifier>,
    #[serde(default, deserialize_with = "deserialize_tick")]
    pub offset: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SlideshowRun {
    #[serde(default)]
    pub events: Vec<RunEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunEvent {
    #[serde(deserialize_with = "deserialize_tick")]
    pub tick: i64,
    pub ordinal: u64,
    pub action: RunAction,
    pub item: Identifier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunAction {
    Enter,
    Advance,
    Back,
    Hold,
    Cue,
    Transition,
    Caption,
    Failure,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScoreWire {
    #[serde(default = "format")]
    format: String,
    #[serde(default = "version")]
    version: i64,
    #[serde(default = "kind")]
    kind: String,
    name: String,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    timebase: Timebase,
    body: Slideshow,
}

impl ScoreWire {
    pub(crate) fn prepare(mut self, limits: PreparationLimits) -> Result<SlideshowScore, Error> {
        if self.format != "recs" || self.version != 4 || self.kind != "slideshow" {
            return Err(invalid("expected a recs version 4 slideshow score"));
        }
        self.body.validate(limits)?;
        self.tags = header(&self.name, &self.title, std::mem::take(&mut self.tags))?;
        Ok(SlideshowScore(self))
    }
}

impl Slideshow {
    fn validate(&self, limits: PreparationLimits) -> Result<(), Error> {
        let records = 3
            + self.assets.len()
            + self.items.len()
            + self.transitions.len()
            + usize::from(self.accompaniment.is_some())
            + self
                .selections
                .iter()
                .map(|s| 1 + s.include.len() + s.exclude.len())
                .sum::<usize>()
            + self
                .captions
                .iter()
                .map(|t| 1 + t.captions.len())
                .sum::<usize>()
            + self.run.as_ref().map_or(0, |run| 1 + run.events.len());
        if records > limits.max_records() {
            return Err(Error::Limit("slideshow score records"));
        }
        let assets: BTreeSet<_> = self.assets.iter().map(Asset::name).collect();
        if assets.len() != self.assets.len() {
            return Err(invalid("duplicate slideshow asset"));
        }
        if self.assets.iter().any(|asset| asset.content().is_none()) {
            return Err(invalid("slideshows require finite assets"));
        }
        let mut selections = BTreeSet::new();
        for selection in &self.selections {
            if !selections.insert(&selection.name) {
                return Err(invalid("duplicate directory selection"));
            }
            if selection.directory.is_empty() || selection.include.is_empty() {
                return Err(invalid(
                    "directory selection requires a directory and include patterns",
                ));
            }
        }
        if self.items.is_empty() {
            return Err(invalid("slideshow requires a slide"));
        }
        let mut items = BTreeMap::new();
        for (index, item) in self.items.iter().enumerate() {
            if items.insert(&item.name, index).is_some() {
                return Err(invalid("duplicate slide"));
            }
            if !assets.contains(&item.asset) {
                return Err(invalid("slide references an unknown asset"));
            }
            item.validate(self.default_advance)?;
        }
        let mut transitions = BTreeSet::new();
        for transition in &self.transitions {
            if !transitions.insert((&transition.outgoing, &transition.incoming)) {
                return Err(invalid("duplicate transition pair"));
            }
            let (Some(&outgoing), Some(&incoming)) = (
                items.get(&transition.outgoing),
                items.get(&transition.incoming),
            ) else {
                return Err(invalid("transition references an unknown slide"));
            };
            if outgoing + 1 != incoming {
                return Err(invalid("transition must join adjacent slides"));
            }
            if transition.kind == TransitionKind::Cut && transition.duration != 0 {
                return Err(invalid("a cut has no duration"));
            }
            if transition.duration
                > self.items[outgoing]
                    .duration
                    .min(self.items[incoming].duration)
            {
                return Err(invalid("transition exceeds a visible item duration"));
            }
        }
        if let Some(audio) = &self.accompaniment {
            if !assets.contains(&audio.asset) {
                return Err(invalid("accompaniment references an unknown asset"));
            }
            if audio.source_end <= audio.source_start {
                return Err(invalid("accompaniment source end must exceed start"));
            }
            if self.captions.is_empty() {
                return Err(invalid("audible accompaniment requires captions"));
            }
        }
        for track in &self.captions {
            track.validate(&assets)?;
        }
        if let Some(run) = &self.run {
            let mut ordinals = BTreeSet::new();
            let mut previous = None;
            for event in &run.events {
                let key = (event.tick, event.ordinal);
                if previous.is_some_and(|last| last > key) || !ordinals.insert(event.ordinal) {
                    return Err(invalid("run events require ordered unique ordinals"));
                }
                if !items.contains_key(&event.item) {
                    return Err(invalid("run event references an unknown slide"));
                }
                previous = Some(key);
            }
        }
        Ok(())
    }
}

impl Slide {
    fn validate(&self, default_advance: Advance) -> Result<(), Error> {
        if self.alt.is_empty() || self.duration == 0 {
            return Err(invalid("slide requires alt text and a positive duration"));
        }
        let Crop {
            x,
            y,
            width,
            height,
        } = self.crop;
        if !((0.0..=1.0).contains(&x)
            && (0.0..=1.0).contains(&y)
            && width > 0.0
            && x + width <= 1.0
            && height > 0.0
            && y + height <= 1.0)
        {
            return Err(invalid("crop must remain inside the asset"));
        }
        if (self.advance.unwrap_or(default_advance) == Advance::Cue) != self.cue.is_some() {
            return Err(invalid(
                "effective cue advance requires exactly one cue name",
            ));
        }
        match (self.visual_kind, self.source_start, self.source_end) {
            (VisualKind::Image, None, None) => Ok(()),
            (VisualKind::Video, Some(start), Some(end)) if start < end => Ok(()),
            (VisualKind::Image, _, _) => Err(invalid("only video declares a source range")),
            _ => Err(invalid("video requires a finite source range")),
        }
    }
}

impl CaptionTrack {
    fn validate(&self, assets: &BTreeSet<&Identifier>) -> Result<(), Error> {
        if self.language.chars().take(2).count() < 2 {
            return Err(invalid(
                "caption track language requires at least two characters",
            ));
        }
        if self.captions.is_empty() != self.asset.is_some() {
            return Err(invalid(
                "caption track requires captions or one caption asset",
            ));
        }
        if self
            .asset
            .as_ref()
            .is_some_and(|asset| !assets.contains(asset))
        {
            return Err(invalid("caption track references an unknown asset"));
        }
        let mut previous_end = 0;
        for caption in &self.captions {
            if caption.language != self.language {
                return Err(invalid("caption language must match its track"));
            }
            if caption.text.is_empty() || caption.end <= caption.start {
                return Err(invalid("caption requires text and a nonempty interval"));
            }
            if caption.start < previous_end {
                return Err(invalid("captions must not overlap"));
            }
            previous_end = caption.end;
        }
        Ok(())
    }
}

fn deserialize_rotation<'de, D: Deserializer<'de>>(decoder: D) -> Result<u16, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Rotation {
        Integer(i64),
        Text(String),
    }
    let angle = match Rotation::deserialize(decoder)? {
        Rotation::Integer(value) => value.into(),
        Rotation::Text(text) => quantity::exact(&text, "ratio")
            .or_else(|_| quantity::exact(&text, "phase")?.checked_mul(360.into()))
            .map_err(serde::de::Error::custom)?,
    };
    if angle.denominator() == 1 && matches!(angle.numerator(), 0 | 90 | 180 | 270) {
        Ok(angle.numerator() as u16)
    } else {
        Err(serde::de::Error::custom(
            "rotation must be 0, 90, 180 or 270 degrees",
        ))
    }
}

fn format() -> String {
    "recs".into()
}

fn version() -> i64 {
    4
}

fn kind() -> String {
    "slideshow".into()
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
