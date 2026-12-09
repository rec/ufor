//! Evaluate slideshow navigation and the logical presentation timeline.

use super::{
    Advance, RunAction, RunEvent, Slideshow, SlideshowRun, Transition, TransitionKind, VisualKind,
};
use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StillAction {
    Next,
    Back,
    Hold,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StillCommand {
    pub tick: i64,
    pub action: StillAction,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StillPlayback {
    pub item: Option<Identifier>,
    pub held: bool,
    pub deadline: Option<i64>,
    pub run: SlideshowRun,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackAction {
    Next,
    Back,
    Hold,
    Cue,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackCommand {
    pub tick: i64,
    pub action: PlaybackAction,
    #[serde(default)]
    pub cue: Option<Identifier>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TransitionPlayback {
    pub kind: TransitionKind,
    pub outgoing: Identifier,
    pub outgoing_tick: i64,
    pub elapsed: i64,
    pub duration: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SlideshowPlayback {
    pub item: Option<Identifier>,
    pub held: bool,
    pub deadline: Option<i64>,
    pub local_tick: Option<i64>,
    pub score_tick: Option<i64>,
    pub waiting: bool,
    pub next_boundary: Option<i64>,
    pub transition: Option<TransitionPlayback>,
    pub run: SlideshowRun,
}

/// Evaluate from tick zero through an inclusive run tick.
pub fn evaluate_still_run(
    show: &Slideshow,
    commands: &[StillCommand],
    through: i64,
) -> Result<StillPlayback, Error> {
    if show.items.is_empty()
        || show.accompaniment.is_some()
        || !show.captions.is_empty()
        || show
            .transitions
            .iter()
            .any(|t| t.kind != TransitionKind::Cut)
        || show.items.iter().any(|i| {
            i.visual_kind != VisualKind::Image
                || i.duration <= 0
                || i.advance.unwrap_or(show.default_advance) == Advance::Cue
        })
    {
        return Err(Error::Invalid(
            "still playback requires images, cuts, and automatic or manual advance".into(),
        ));
    }
    let result = evaluate(
        show,
        commands.iter().map(|command| {
            let action = match command.action {
                StillAction::Next => PlaybackAction::Next,
                StillAction::Back => PlaybackAction::Back,
                StillAction::Hold => PlaybackAction::Hold,
            };
            (command.tick, action, None)
        }),
        through,
        BTreeMap::new(),
        &[],
    )?;
    Ok(StillPlayback {
        item: result.item,
        held: result.held,
        deadline: result.deadline,
        run: result.run,
    })
}

/// Evaluate visual playback from tick zero through an inclusive run tick.
pub fn evaluate_slideshow(
    show: &Slideshow,
    commands: &[PlaybackCommand],
    through: i64,
) -> Result<SlideshowPlayback, Error> {
    if show.items.is_empty() {
        return Err(Error::Invalid(
            "playback requires at least one slide".into(),
        ));
    }
    let timed: BTreeMap<_, _> = show
        .transitions
        .iter()
        .filter(|t| t.kind != TransitionKind::Cut && t.duration > 0)
        .map(|t| (&t.outgoing, t))
        .collect();
    let mut incoming = 0;
    let mut origin = 0_i64;
    let mut origins = Vec::with_capacity(show.items.len());
    for (index, item) in show.items.iter().enumerate() {
        if item.visual_kind == VisualKind::Video
            && item
                .source_end
                .zip(item.source_start)
                .and_then(|(end, start)| end.checked_sub(start))
                != Some(item.duration)
        {
            return Err(Error::Invalid(format!(
                "{}: video source range must span the slide duration",
                item.name.as_str()
            )));
        }
        let outgoing = timed.get(&item.name).map_or(0, |transition| {
            if item.advance.unwrap_or(show.default_advance) == Advance::Automatic {
                transition.duration
            } else {
                0
            }
        });
        if outgoing > 0
            && show.items.get(index + 1).map(|next| &next.name)
                != timed.get(&item.name).map(|transition| &transition.incoming)
        {
            return Err(Error::Invalid(
                "transition must join adjacent slides".into(),
            ));
        }
        if item.duration <= 0 || outgoing > item.duration || incoming > item.duration - outgoing {
            return Err(Error::Invalid(format!(
                "{}: timed transitions overlap on this slide",
                item.name.as_str()
            )));
        }
        let end = origin
            .checked_add(item.duration)
            .ok_or(Error::ArithmeticRange)?;
        origins.push(origin);
        origin = end - outgoing;
        incoming = outgoing;
    }
    evaluate(
        show,
        commands
            .iter()
            .map(|command| (command.tick, command.action, command.cue.as_ref())),
        through,
        timed,
        &origins,
    )
}

fn evaluate<'a>(
    show: &'a Slideshow,
    commands: impl IntoIterator<Item = (i64, PlaybackAction, Option<&'a Identifier>)>,
    through: i64,
    transitions: BTreeMap<&'a Identifier, &'a Transition>,
    origins: &[i64],
) -> Result<SlideshowPlayback, Error> {
    if through < 0 {
        return Err(Error::Invalid("run tick must be nonnegative".into()));
    }
    let mut timeline = Timeline {
        show,
        transitions,
        index: None,
        started: 0,
        held_at: None,
        deadline: None,
        remaining: None,
        overlap: None,
        events: Vec::new(),
    };
    timeline.enter(0, 0, None)?;
    let mut previous = None;
    for (tick, action, cue) in commands {
        if tick < previous.unwrap_or(0) || tick > through {
            return Err(Error::Invalid(
                "commands must be ordered within the run interval".into(),
            ));
        }
        if (action == PlaybackAction::Cue) != cue.is_some() {
            return Err(Error::Invalid(
                "a cue command requires exactly one cue name".into(),
            ));
        }
        if previous != Some(tick) {
            timeline.expire(tick - 1)?;
        }
        timeline.apply(tick, action, cue)?;
        previous = Some(tick);
    }
    timeline.expire(through)?;
    timeline.snapshot(through, origins)
}

struct Timeline<'a> {
    show: &'a Slideshow,
    transitions: BTreeMap<&'a Identifier, &'a Transition>,
    index: Option<usize>,
    started: i64,
    held_at: Option<i64>,
    deadline: Option<i64>,
    remaining: Option<i64>,
    overlap: Option<&'a Transition>,
    events: Vec<RunEvent>,
}

impl<'a> Timeline<'a> {
    fn enter(
        &mut self,
        index: usize,
        tick: i64,
        overlap: Option<&'a Transition>,
    ) -> Result<(), Error> {
        self.index = Some(index);
        self.started = tick;
        self.held_at = None;
        self.remaining = None;
        self.overlap = overlap;
        let item = &self.show.items[index];
        self.deadline = if item.advance.unwrap_or(self.show.default_advance) == Advance::Automatic {
            let outgoing_duration = self.transitions.get(&item.name).map_or(0, |t| t.duration);
            Some(
                tick.checked_add(item.duration - outgoing_duration)
                    .ok_or(Error::ArithmeticRange)?,
            )
        } else {
            None
        };
        self.observe(tick, RunAction::Enter, index, None);
        Ok(())
    }

    fn observe(&mut self, tick: i64, action: RunAction, index: usize, detail: Option<&str>) {
        self.events.push(RunEvent {
            tick,
            ordinal: self.events.len() as u64,
            action,
            item: self.show.items[index].name.clone(),
            detail: detail.map(str::to_owned),
        });
    }

    fn advance(&mut self, index: usize, tick: i64, reason: &str) -> Result<(), Error> {
        let target = index + 1;
        if target == self.show.items.len() {
            self.observe(tick, RunAction::Advance, index, Some(reason));
            self.index = None;
            self.deadline = None;
            self.held_at = None;
            self.remaining = None;
            self.overlap = None;
        } else {
            self.observe(tick, RunAction::Advance, target, Some(reason));
            let overlap = if reason == "automatic" {
                self.transitions.get(&self.show.items[index].name).copied()
            } else {
                None
            };
            self.enter(target, tick, overlap)?;
            if let Some(transition) = overlap {
                let detail = match transition.kind {
                    TransitionKind::Crossfade => "crossfade",
                    TransitionKind::Wipe => "wipe",
                    TransitionKind::Cut => unreachable!("a cut cannot overlap"),
                };
                self.observe(tick, RunAction::Transition, target, Some(detail));
            }
        }
        Ok(())
    }

    fn expire(&mut self, through: i64) -> Result<(), Error> {
        while let Some(tick) = self.deadline.filter(|tick| *tick <= through) {
            self.advance(
                self.index.expect("a deadline belongs to the current item"),
                tick,
                "automatic",
            )?;
        }
        Ok(())
    }

    fn apply(
        &mut self,
        tick: i64,
        action: PlaybackAction,
        cue: Option<&Identifier>,
    ) -> Result<(), Error> {
        let Some(index) = self.index else {
            return Ok(());
        };
        match action {
            PlaybackAction::Next => self.advance(index, tick, "next")?,
            PlaybackAction::Back => {
                if let Some(target) = index.checked_sub(1) {
                    self.observe(tick, RunAction::Back, target, None);
                    self.enter(target, tick, None)?;
                }
            }
            PlaybackAction::Hold => {
                if let Some(held_at) = self.held_at.take() {
                    self.started += tick - held_at;
                    self.deadline = self
                        .remaining
                        .take()
                        .map(|remaining| tick.checked_add(remaining).ok_or(Error::ArithmeticRange))
                        .transpose()?;
                } else {
                    self.held_at = Some(tick);
                    self.remaining = self.deadline.take().map(|deadline| deadline - tick);
                }
                let detail = if self.held_at.is_some() { "on" } else { "off" };
                self.observe(tick, RunAction::Hold, index, Some(detail));
            }
            PlaybackAction::Cue => {
                if let Some(cue) =
                    cue.filter(|cue| self.show.items[index].cue.as_ref() == Some(*cue))
                {
                    self.observe(tick, RunAction::Cue, index, Some(cue.as_str()));
                    self.advance(index, tick, "cue")?;
                }
            }
        }
        Ok(())
    }

    fn snapshot(self, tick: i64, origins: &[i64]) -> Result<SlideshowPlayback, Error> {
        let mut next_boundary = self.deadline;
        let mut transition = None;
        let mut waiting = false;
        let mut local_tick = None;
        let mut score_tick = None;
        let item = self.index.map(|index| &self.show.items[index]);
        if let (Some(index), Some(item)) = (self.index, item) {
            let position = (self.held_at.unwrap_or(tick) - self.started).min(item.duration);
            local_tick = Some(position);
            score_tick = origins.get(index).map(|origin| origin + position);
            let manual = item.advance.unwrap_or(self.show.default_advance) != Advance::Automatic;
            waiting = manual && position == item.duration;
            let wait_at = if self.held_at.is_none() && manual && !waiting {
                self.started.checked_add(item.duration)
            } else {
                None
            };
            let mut transition_end = None;
            if let Some(overlap) = self.overlap.filter(|overlap| position < overlap.duration) {
                let outgoing = &self.show.items[index - 1];
                transition = Some(TransitionPlayback {
                    kind: overlap.kind,
                    outgoing: outgoing.name.clone(),
                    outgoing_tick: outgoing.duration - overlap.duration + position,
                    elapsed: position,
                    duration: overlap.duration,
                });
                if self.held_at.is_none() {
                    transition_end = Some(
                        self.started
                            .checked_add(overlap.duration)
                            .ok_or(Error::ArithmeticRange)?,
                    );
                }
            }
            next_boundary = [next_boundary, wait_at, transition_end]
                .into_iter()
                .flatten()
                .min();
        }
        Ok(SlideshowPlayback {
            item: item.map(|item| item.name.clone()),
            held: self.held_at.is_some(),
            deadline: self.deadline,
            local_tick,
            score_tick,
            waiting,
            next_boundary,
            transition,
            run: SlideshowRun {
                events: self.events,
            },
        })
    }
}
