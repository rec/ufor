# Audio arrangement scores

The native audio-edit score uses the common version 4 header with an arrangement body.
Old flat edit scores are no longer accepted. Session inputs use
`recording.toml`; successful renders finalize a new recording score beside
the generated media and operational journal.

```toml
format = "recs"
version = 4
kind = "arrangement"
name = "speech-edit"
title = "Speech edit"
inputs = []

[[timebases]]
name = "audio"

[timebases.rate]
numerator = 48000
denominator = 1

[body]
timebase = "audio"

[[body.tracks]]
name = "speech"

[body.tracks.stream]
timebase = "audio"
channels = ["channel-0"]

[[body.clips]]
name = "opening"
track = "speech"
source_start = 0
source_end = 48000
timeline_start = 0

[body.clips.source]
part = "take"
output = "audio"

[[body.parts]]
name = "take"

[body.parts.score]
path = "take.recording.toml"

[[destinations]]
output = "main"
path = "audio/speech.wav"
format = "wav"

[[outputs]]
name = "main"

[outputs.stream]
timebase = "audio"
channels = ["channel-0"]

[outputs.binding]
track = "speech"
```

The first audio profile has one physical timebase with an integer sample rate.
Tracks and buses expose a sampled audio type, full-scale amplitude units, and
ordered channel names. File paths and encodings live in `destinations`, outside
the arrangement body. A render requires exactly one destination per exported
output; an intermediate arrangement can have none.
Clip ranges remain native half-open sample-frame intervals. Audio clips,
control clips, and mix output bounds accept integers or exact tick quantities
such as `"48000 ticks"`. Writers emit integer coordinates. Mismatched source
rates require explicit conversion and are currently rejected by preparation.
The pure `convert_tick` operation converts exact positions and never resamples
audio. Musical time and generalized DSP remain later capabilities.

Each part contains either a `ScoreReference` with exactly one `path` or `selector`
and an optional `sha256`, or a
complete inline score. Referenced definitions resolve relative to the containing
score; inline definitions are private to that part and have no separate path or
hash. Each clip selects its public output with `{ part, output }`. Public `inputs`,
`outputs` bind internal tracks, buses or child ports.
See the [composition design](composition-design.md) for connections and parameters.

Recording exports use stable stream IDs and optional zero-based consecutive
`channels`. Recs' CLI retains human-facing session selectors while authoring:
it writes a recording definition exposing the chosen stream/channel selection.
Raw audio files likewise receive recording metadata rather than a special source
variant. The resolver follows recording continuations, verifies selected assets,
and retains native gaps and offsets. Open recordings and unresolved historical
placement are rejected. Nested arrangement outputs retain their native frame
coordinates. Unsupported instrument realization fails during preparation.

Asset locations are resolved by the host before arrangement output begins. A
clip with a nonzero source start requires finite seekable media, as do reverse,
mirror, and looping playback. A forward-only live source may feed a live input
from its opening point, but unresolved URL and Python streams are rejected for
offline rendering. Reusing one live asset requires independent sessions or an
explicit host fan-out; two parts do not implicitly share one advancing stream.

`control_clips` place reusable automation-score outputs. Each has a name, source
`{ part, output }`, native source interval, and timeline start. The source score
names a local part parameter, clip gain, bus gain, route gain, pan or effect
parameter. Ufor resolves the target's unit, scope and exact clock
conversion before a host begins work. A control clip has speed one in this
profile. Audio gain remains a linear amplitude multiplier; a direct gain curve
may use the explicit equal-power law for a crossfade.

The Pydantic definition is `ufor.arrangement.ArrangementScore`; its
`model_json_schema()` describes this implemented profile. The parser and TOML
writer are in `ufor.codec`; Recs adds host editing and rendering. Authoring recipes still describe operations
and defaults; generated arrangements use the new native score. Resolved
composition stages retain their recipe provenance and store the new scores.

## Inserts, sends and cues

The [sidechain example](../conformance/composition/sidechain.toml) routes a
bass track through a compressor. Its detector reads the kick before the
kick's effects. Selecting the bass still requires both instruments.

Tracks and buses accept an `effects` graph with one main input. Use
instrument scope and the track or bus name as owner. Only the optional
`body.master` bus uses master scope with no owner. Its input is the sum of
the incoming routes. A shared return is a bus with `is_return = true`.
Each post-fader send is a route to that bus. Process its combined input once.

For a mix output select a track or bus. Choose `tap = "pre_effect"` to hear
its input before processing and fader changes, excluding sampler returns
on a track. The default `post_effect` includes the insert, pan and gain.
To print an individual contribution, give the route a unique name and
bind the output to its destination bus and `route` name. This captures
the route gain before any processing on the destination bus.

Use quantity `pan`, unit `normalized` and target
`{ kind = "pan", name = "bass" }` to automate a track or bus from −1 to 1.
Stereo balance attenuates only the opposite channel, linearly to silence.
Zero preserves both channels. A mono source panned to stereo uses cosine
and sine gains over zero to a quarter turn. Routes require matching
layouts, so convert mono to stereo before routing.

Use quantity `effect` and the processor's unit for a numeric parameter,
for example `db` with target
`{ kind = "effect", name = "bass", processor = "duck", parameter = "threshold_db" }`.
Use part scope for both kinds. The renderer checks the processor's range.

Each entry in `body.cues` gives a unique name and a frame interval
including `start` and excluding `end`. Cues can overlap. Use `mix_order`
for processing dependencies including sidechains.

## Validation ownership

Ufor validates identifier uniqueness, clip, control-clip and routing references,
matching route channel layouts and timebases, acyclic bus routing, output
references, and destination ports. Frame positions require integers and gains
must be finite. `Arrangement.bus_order` supplies dependency order to consumers.

Applications still inspect media to check source channel counts and available
frames, determine rendered extents, and validate output encodings.
Resolved control clips validate their reusable curve against the target parameter.
They do not execute it or generate a second audio stream.
