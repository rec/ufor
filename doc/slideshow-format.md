# Slideshow scores

A slideshow score is an editable image or video performance. It has named finite
assets, ordered items, normalized crop/rotation/fit values, required `alt` text,
and optional longer descriptions. Each item has a positive native-tick duration
and automatic, manual, or named-cue advance. A video also has a finite source
range; its embedded audio is not accompaniment.

`DirectorySelection` is an import recipe. Hosts enumerate candidate relative
paths, then `resolve_selection` applies the declared recursion, include/exclude
patterns, and Unicode code-point path ordering without filesystem access. Hosts
turn the result into named sealed assets and ordinary slides. Later directory
changes cannot alter that result.

Transitions join adjacent items only and cannot exceed either visible duration.
An accompaniment independently selects a sealed audio asset, slideshow start, and
finite source range. Its manual policy is explicit: continue, pause, or seek.
Audible accompaniment requires caption tracks. A caption track contains ordered,
non-overlapping timed captions in one language or names a sealed caption asset;
its offset makes synchronization inspectable.

A run record stores ordered entered, advanced, backed-up, held, cue, transition,
caption, and failure observations. It is not yet a complete replay contract:
pause/resume, media position, and interrupted playback need the decisions in
the [player plan](https://github.com/rec/ufor/blob/main/plan/slyde.md). Image/video decoding, display output, audio
playback, caption rendering, and cue delivery are host work. Finite asset
declarations may omit measured hashes and lengths; a host must establish any
integrity guarantees required by its package policy.

An omitted slide `advance` inherits `default_advance`; explicit `automatic`
overrides even a manual or cue default. Hosts resolve each slide with
`slide.advance or slideshow.default_advance`. The effective mode requires a cue
name exactly when it is `cue`. Serialization preserves omission separately from
an explicit mode. Each adjacent slide pair may have only one transition, cuts
have zero duration, and every embedded caption must use its track's language.

## Media timing

The score's timebase applies to slideshow duration, video and accompaniment
source ranges, and the accompaniment's start in the show. A source range is
half-open. At normal speed, a video's source range must span the slide's full
authored duration, including any visible transition. A host rejects a source
range that the available media cannot supply. Decoder end before the declared
range is a playback failure. A manual or cue slide may wait after that range
ends, with its last frame remaining visible.

An automatic outgoing slide can overlap its next slide by the declared
transition duration.
The incoming slide starts at the beginning of the overlap. Both slides use
their normal local positions until the outgoing slide ends. Crossfade opacity
and wipe progress are linear over the overlap, with a wipe revealing the
incoming image from left to right. A cut has no overlap. Operator navigation
cuts to the destination and starts its local time from zero.

The visual playback profile supports at most two simultaneous visuals. It
rejects consecutive automatic overlaps whose combined duration exceeds the
middle slide's duration. Consecutive overlaps may meet at a boundary. A
zero-duration transition is an instantaneous cut. During an overlap, the
incoming item is current for navigation and cue matching. Hold freezes both
visual positions and resumes the same overlap. Matching cues advance once;
unrelated cues leave the current item and deadline unchanged.

Accompaniment is a separate finite source. Explicit Pause freezes the show
clock and all media. During manual waits, the continue policy follows elapsed
playback and the pause policy freezes accompaniment. The seek policy aligns
accompaniment with the authored show position on slide entry. The accompaniment
time and the elapsed performance time are distinct.

## Still-image playback

The still-image profile follows the authored item order. The first item enters
at run tick zero. An automatic item is eligible to advance at its exact entry
tick plus its duration. A manual item stays current when its duration elapses.
Back on the first item leaves it current. These coordinates use the score's
native timebase.

Next enters the following item and Back enters the preceding item. A new
entry starts the destination item's full duration. If the player clock wakes
after an automatic deadline, the logical advance retains the deadline tick.
An adjacent move records `advance` or `back` for the destination item,
followed by `enter` for that item at the same tick with the next ordinal.
Hold keeps the current item visible and suppresses automatic advance while
the item is held. The run records `hold` for that item at the command tick.

Commands at an automatic deadline run first, in their submitted order. If
the current timer is still due after those commands, it fires at that tick.
Hold toggles. It freezes the remaining automatic duration, including zero
when Hold wins a deadline tie. Toggling off starts a timer for that remaining
duration. A manual item never acquires an automatic timer. Successful
navigation clears Hold and gives the destination its full duration.

`advance` has detail `automatic` for a timer or `next` for Next. `hold` has
detail `on` or `off`. On the last item, an automatic deadline or Next
records a final `advance` for that last item and ends the run without
another entry. Later commands have no effect. `back` and `enter` omit detail.
All observations have contiguous ordinals starting at zero.

The Python `ufor.slideshow_playback.evaluate_still_run` and Rust
`ufor::slideshow::playback::evaluate_still_run` accept a validated slideshow,
ordered commands with absolute elapsed ticks, and an inclusive observation
tick. They return the current item, whether it is held, the next automatic
deadline, and a new `SlideshowRun`. Completion has no current item or
deadline. Commands outside the evaluation interval and timers that overflow
signed 64-bit ticks raise an error. Each call evaluates from tick zero.
An authored run record has no effect on a fresh evaluation.

The evaluator supports still images with cuts and automatic or manual
advance. Video, timed transitions, cue advance, accompaniment, and captions
are outside this profile. [Shared still-image cases](../conformance/slideshow-stills.json)

The player owns image decoding, asset verification, and presentation. A
logical entry identifies when the item becomes current on the run timeline.
An observation of when the image actually appeared requires evidence from the
display host.

## Visual playback evaluator

The Python `ufor.slideshow_playback.evaluate_slideshow` and Rust
`ufor::slideshow::playback::evaluate_slideshow` add cue commands and return the
current local tick, the authored score tick, whether a manual or cue slide has reached the end of its
duration, and the next automatic, transition-end, or wait boundary. During an
overlap the result also gives the outgoing item, its local tick, and the
overlap's elapsed and total ticks. Positions stay at the authored duration
during a manual or cue wait. A decoder uses that boundary to retain the last
frame strictly inside a half-open source range.

The authored score tick is the current item's authored start plus its local
tick. Authored starts follow item order and subtract automatic overlap
durations. Waiting and Hold stop this position. An operator cut moves it
to the destination's authored start. The elapsed run tick continues to
identify when a command was received.

A matching cue records the cue name on the outgoing item, then advances with
detail `cue`. An automatic overlap records a `transition` observation after
the incoming `enter` event at the same tick, with its kind as detail. As in the
still evaluator, commands at a deadline run before the automatic boundary.
These results describe logical visual playback. The host owns media decoding,
audio, captions, and observed presentation. [Shared visual playback cases](../conformance/slideshow-playback.json)

## Codecs and conformance

The Rust codec reads and writes version 4 slideshow scores as JSON and TOML.
It uses signed 64-bit native ticks and validates asset references and timeline
declarations during decoding. Both languages use the
[shared slideshow case](../conformance/slideshow.json), which includes video,
captions, inherited cue advance, and operator observations.
`slideshow::resolve_selection` filters host-supplied path lists using the
declared case-sensitive include and exclude patterns.
