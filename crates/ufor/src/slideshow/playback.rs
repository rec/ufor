//! Evaluate the logical timeline of a still-image slideshow.

use super::{Advance, RunAction, RunEvent, Slideshow, SlideshowRun, TransitionKind, VisualKind};
use crate::{error::Error, identifier::Identifier};
use serde::{Deserialize, Serialize};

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

/// Evaluate from tick zero through an inclusive run tick.
pub fn evaluate_still_run(
    show: &Slideshow,
    commands: &[StillCommand],
    through: i64,
) -> Result<StillPlayback, Error> {
    if through < 0 {
        return Err(Error::Invalid("run tick must be nonnegative".into()));
    }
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
    let mut timeline = Timeline {
        show,
        index: None,
        held: false,
        deadline: None,
        remaining: None,
        events: Vec::new(),
    };
    timeline.enter(0, 0)?;
    let mut previous = 0;
    for group in commands.chunk_by(|a, b| a.tick == b.tick) {
        let tick = group[0].tick;
        if tick < previous || tick > through {
            return Err(Error::Invalid(
                "commands must be ordered within the run interval".into(),
            ));
        }
        timeline.expire(tick - 1)?;
        for command in group {
            timeline.apply(*command)?;
        }
        previous = tick;
    }
    timeline.expire(through)?;
    Ok(StillPlayback {
        item: timeline.index.map(|index| show.items[index].name.clone()),
        held: timeline.held,
        deadline: timeline.deadline,
        run: SlideshowRun {
            events: timeline.events,
        },
    })
}

struct Timeline<'a> {
    show: &'a Slideshow,
    index: Option<usize>,
    held: bool,
    deadline: Option<i64>,
    remaining: Option<i64>,
    events: Vec<RunEvent>,
}

impl Timeline<'_> {
    fn enter(&mut self, index: usize, tick: i64) -> Result<(), Error> {
        self.index = Some(index);
        self.held = false;
        self.remaining = None;
        let item = &self.show.items[index];
        self.deadline = if item.advance.unwrap_or(self.show.default_advance) == Advance::Automatic {
            Some(
                tick.checked_add(item.duration)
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
            self.held = false;
            self.remaining = None;
        } else {
            self.observe(tick, RunAction::Advance, target, Some(reason));
            self.enter(target, tick)?;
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

    fn apply(&mut self, command: StillCommand) -> Result<(), Error> {
        let Some(index) = self.index else {
            return Ok(());
        };
        let tick = command.tick;
        match command.action {
            StillAction::Next => self.advance(index, tick, "next")?,
            StillAction::Back => {
                if let Some(target) = index.checked_sub(1) {
                    self.observe(tick, RunAction::Back, target, None);
                    self.enter(target, tick)?;
                }
            }
            StillAction::Hold => {
                if self.held {
                    self.deadline = self
                        .remaining
                        .take()
                        .map(|remaining| tick.checked_add(remaining).ok_or(Error::ArithmeticRange))
                        .transpose()?;
                } else {
                    self.remaining = self.deadline.take().map(|deadline| deadline - tick);
                }
                self.held = !self.held;
                let detail = if self.held { "on" } else { "off" };
                self.observe(tick, RunAction::Hold, index, Some(detail));
            }
        }
        Ok(())
    }
}
