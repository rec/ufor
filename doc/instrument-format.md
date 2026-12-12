# Sample instrument format

The native `instrument` score, sample models, and source bindings are
implemented in uFor. `ufor.codec` reads and writes this profile
alongside recordings, sequences, arrangements, tunings, scales, oscillators,
Envelfo controls, and synth instruments. The defining modules are `ufor.samples.*`.
[safaz](https://github.com/rec/safaz) owns SFZ conversion and asset inspection.

This includes format validation, scalar controls, and pure sample/synth lifecycle
preparation. Traces require the original definition; audio generation and host
scheduling remain separate work. See the [capability matrix](capabilities.md).

## Performance input

The defining module is `ufor.events`. `Trigger`, `Release`, `ControlChange`,
`LFOChange`, and `EnvelfoChange`
extend the same native `Event` envelope as captured MIDI, OSC, and keys. They
belong to both `PerformanceEvent` and `StoredEvent`. Common sequence scores
and native JSONL parsing can therefore carry semantic performance events.
Recording event-kind filters also recognize all five kind names. Existing
capture adapters do not infer musical triggers from incoming raw MIDI.
The separate [performance input binding](performance-binding.md) score now
defines MIDI channel and controller mappings without coupling them to a host
adapter or a device port.

Every event has a strict integer `tick` and nonnegative strict integer
`ordinal`. Its containing sequence or event stream names the physical
timebase. A 48 kHz timebase gives audio-frame coordinates, while another
timebase may give nanoseconds. Negative ticks permit preroll within the
declared sequence extent. Preserve native ticks; do not convert each event
through a floating-point number of seconds. Sequence ordinals are unique
throughout the sequence, and events are ordered by `(tick, ordinal)`.
The [portable sequence](../conformance/performance.json) exercises preroll,
same-time onsets, independent pitch, and release by identity through both
the common TOML codec and native event JSON.

| Kind | Payload | Meaning |
| --- | --- | --- |
| `trigger` | `part`, `trigger_id`, integer `key`, `velocity`, optional positive `pitch_hz`, `controls` | Start one independently identified performance onset |
| `release` | `part`, `trigger_id` | Physically release that onset, not whichever voice happens to share its key |
| `control_change` | `control`, normalized `value`, `scope`, optional addressed part/trigger | Change the explicitly addressed control context |
| `lfo_change` | `name`, `action`, action-specific rate/position/offset | Control a named instrument LFO |
| `envelfo_change` | `part`, `trigger_id`, `target`, optional `name` or `op`, `action`, optional quantization | Control a trigger-owned named Envelfo or amplitude envelope |

LFO actions are reset, rate, pause, resume, reverse, seek, and shift. Envelfo
actions are pause, resume, reverse, seek, shift, and advance. Rate, seek, and
shift require their corresponding payload and reject it for other actions.
An Envelfo target requires `name` and forbids `op`; an envelope target forbids
`name` and may select an FM operator with `op`. `quantize_beats` is positive.
These records are stored and traced separately from ordinary controls. Synth
preparation can quantize commands with a supplied tempo map and sample rate;
their presence in `StoredEvent` does not widen instrument public input contracts,
which currently declare trigger, release, and control_change only.

Keys are unrestricted integers and select sample regions independently of
pitch. `pitch_hz` is already resolved Hz, not a MIDI note number. Tunings remain
separate definitions used by the caller to resolve it. Zero velocity remains
a trigger. Velocity lies in [0,1]; event controls lie in [-1,1] and undergo
the instrument's declared polarity/domain check. Trigger IDs cannot be reused
within a part while held or still owning live voices, preserving Recsam's rule.
The sample lifecycle preparer, rather than a generic sequence
parser, enforces that lifetime rule and requires pitch when a selected slot
tracks pitch.

Part, trigger, and control IDs use Ufor's common identifier rule: a lowercase
letter followed by lowercase letters, digits, hyphens, or underscores.
Instrument control declarations must use that same domain so every declared
control can be addressed by an event.

Control scope is `instrument`, `part`, or `trigger`. Instrument controls have
neither part nor trigger ID. Part controls require only part; trigger controls
require both. A trigger's initial control map initializes only its trigger
context. The instrument declares which controls exist and their defaults.
There is no MIDI channel or CC number in these events; those belong to a
transport binding.

An audio or envelope adapter converts a native tick exactly as
`tick * timebase.rate.denominator / timebase.rate.numerator`. It forwards
logical gate events at that rational coordinate while retaining ordering.
Physical release is not automatically logical gate release when sustain is
active. These Ufor event classes replace Recsam's former nonnegative `frame`
field and its implicit list-order tie breaking. The remaining Recsam declarations now use the native score below.

## Modulation routes

`ufor.modulation.Modulation` is an embedded collection of typed `parameters`,
`sources`, and `routes`. It is a fragment for instrument/processor bodies,
not another native score root. Its schema is
[schema/modulation.json](../schema/modulation.json); its numerical cases are
[conformance/routes.json](../conformance/routes.json).

| Model | Fields and ownership |
| --- | --- |
| `Target` | Structured `{name, parameter}` identity; neither field is a dotted path |
| `Parameter` | Target, unit, instrument/part/voice scope, finite minimum/maximum, and in-domain default |
| `Source` | Local source ID, instrument/part/trigger/voice scope, and finite input domain |
| `Route` | Stable ID, source ID, target, add/multiply operation, output unit, ordered mapping points, interpolation |
| `SourceValue` | One instance's observed value and activation weight in [0,1] |
| `ParameterValue` | One addressed parameter and its scalar value |

Supported parameter units are `ratio`, `db`, `cents`, `hz`, `normalized`,
`volts`, `seconds`, `beats`, `radians`, and `logical`. Boolean gate automation
uses the separate typed automation contract; numeric routes do not infer gates.
Hertz domains are strictly positive; duration domains
are nonnegative. Normalized domains are within [-1,1], with a wider domain
allowed for pan, stereo balance, stereo width, and stereo position before applying
the pan law. Other numeric bounds
are explicit declarations. Addition must use the target's unit. Multiplication
must use `ratio`; a cents or dB conversion must already have been made by an
explicit mapping producer. No unit is guessed from a parameter name.

Mapping points have `input` and `amount`; inputs increase strictly and lie
inside the source domain. A single point is constant. Outside the knot range,
mapping holds the first/last amount, but the source value must still be inside
its declared domain. `linear` interpolates between adjacent knots; `step`
changes exactly at the next knot. `exponential` requires strictly positive
amounts and interpolates their natural logarithms: at segment progress `t`,
the amount is `exp((1-t)*log(a) + t*log(b))`. Increasing and decreasing segments
are supported, including a constant single point. Activation weights retain
the same neutral-value semantics after mapping as other interpolation modes.
Unknown IDs, duplicate source/route/target
identities, incompatible units, or ambiguous references are rejected.

Each evaluation handles one resolved instance context. A voice parameter may
consume its own voice source or its parent trigger, part, or instrument source.
An instrument parameter accepts only instrument sources. Aggregating voices
or parts requires a separate explicit operation; a shared parameter never
inherits whichever voice happened to run last. The host binds source IDs to
the correct context before calling the evaluator. Scope metadata cannot prove
that the caller supplied the right physical controller or parent instance.

`evaluate` takes that collection, observations by source ID, and optional
replacement base values. It requires every routed source, rejects unknown
sources, and permits at most one base override for each declared parameter.
An override does not change the definition. Its field-frozen collections remain
editable during authoring; see [validation boundaries](validation.md). The result
contains one value per declared parameter in parameter-declaration order.

For each route, map the source value first. With activation weight w, additive
amount a contributes `w*a`; multiplier m contributes `1+w*(m-1)`. Then compute
`(base + sum(additive contributions)) * product(multiplicative contributions)`.
Routes are reduced in `(source ID, route ID)` order; reordering their declarations
does not alter meaning. The reference uses accurately summed additive terms;
portable numerical comparisons use absolute tolerance 1e-12 for the supplied
cases. Base and final values must remain in the parameter domain. There is
no implicit clipping or missing-source default.

The evaluator does not assume independent sources and reject declarations
using conservative combinations that may never occur. It checks the actual
resolved result. A preparation-time range proof can be added by an instrument
host, but cannot substitute silent clipping for a failed runtime domain check.

Envelope and LFO definitions remain the only definitions of their generated
control behavior. Source observations consume their scalar values; an LFO's
activation weight is forwarded separately. No oscillator or envelope engine
is duplicated in a route. The instrument validator verifies that source scope and domain match the bound
generator/control declaration. The sampler validates conservative combined
spatial bounds according to the selected law. The generic evaluator
still checks actual results against the declared parameter domains.

## Native instrument score

`SampleInstrumentScore` uses the common header and `kind = "instrument"`.
`body.kind = "sample_instrument"` identifies the specialized musical body.
There is one native format; the old `format_version` score is removed.

`body.pan_law` selects per-instrument spatial processing and defaults to
`native`. Add the instrument and effective slot processing positions before
applying the selected law once per voice. For position `p` in `[-1, 1]` and
`a = (p + 1) * pi / 4`, native mono pan has absolute output gains
`[cos(a), sin(a)]`. Its canonical mono channel routes already contain
`1/sqrt(2)`; these gains replace that centered attenuation, rather than
applying it twice. Native stereo balance has gains
`[1 - max(p, 0), 1 + min(p, 0)]` on the original left/right channels, without
crossfeed. Centered stereo is unchanged and hard endpoints mute exactly.

The explicit `sfizz` convention clamps the combined finite position to
`[-1, 1]` before calculating either axis. The normalized pan and balance
parameters can declare wider bounds to represent the contributions before
that clamp. It uses mono gains
`10**(3/20) * [cos(a), sin(a)]` and stereo gains
`10**(6/20) / sqrt(2) * [cos(a), sin(a)]`. The stereo formula includes the
centered position stage at full stereo width.

Stereo stages run in order: input `stereo_balance`, `stereo_width`, then
`stereo_position` on the two outputs. The normalized width defaults to 1.
Compose instrument and slot widths as `instrument_width - 1 + slot_width`.
With `w = (width + 1) * pi / 4`, the width matrix has diagonal
coefficients `sin(w)` and off-diagonal coefficients `cos(w)`. Width 1
preserves channel assignments, 0 sends equal amounts to both outputs, and
−1 swaps assignments. The endpoints have exact zeros. Output position
defaults to 0 and sums across layers. It applies the selected stereo pan law
to the width output, normalized to unity per channel at center.

The native law requires all resolved spatial values in [-1, 1]. The sfizz
law saturates the finite combined values at those endpoints. These
conventions use mathematical coefficients. Active mono pan or stereo
stages require their matching source layout and canonical channel map to
one output pair. The pair may use arbitrary names within a larger stereo
output layout.
Other channel maps without spatial processing retain their explicit route
gains. Spatial modulation uses the same stages when supported by the consumer.
The selection is
serialized in the document so playback does not depend on a host-wide switch.

`body.effect_buses` declares named, instrument-local stereo effect graphs.
Each bus reads its ordered `input_channels` from the routed, post-pan slot
signal and maps the pair by position to the graph input's channels. File and
generated slots can contribute `sends` by bus name. Apply each send's
nonnegative linear `gain` and sum the contributions before
processing a single shared graph. The graph's `owner` is the score name. It
has one stereo main input and a stereo output. `returns` route each named
graph output channel to a declared instrument output with a linear gain.
Each slot's nonnegative linear `direct_gain` scales its dry output separately
from the sends. The default is unity with no sends or buses.

| Owner | Fields |
| --- | --- |
| Root | `name`, `title`, optional `description`, `tags`, native `timebases`, declared `assets`, public `inputs`, `outputs` and `parameters`, `body` |
| Body | `settings` defaults and optional voice policy, named `slices`, optional non-nested slot `groups`, nonempty `slots` |
| Audio asset | Common ID, structured location, encoding, optional content identity, plus `audio` description with native timebase, frames, and channel names |
| Slice | ID, asset ID, nonnegative `start_frame`, required exclusive `end_frame`, optional loop |
| Slot | ID, either a slice ID or a generated source, mapping, explicit channel routes, playback overrides, optional group, sound settings, selection/take/microphone/choke/articulation/crossfade declarations, trigger kind, metadata |

All references are checked without acquiring assets. Slices must be nonempty and
contained in finite, seekable audio; loops remain in absolute native asset-frame
coordinates within the slice. Relative, volume, download, Git, and complete
Python-buffer locations can satisfy that contract. Live URLs and Python callback
or client-buffer streams cannot back sample slices even when they declare a
finite frame count. The host checks policy, containment after symlink resolution,
content hashes, actual decoding, and file availability.

A generated slot declares `source = { kind = "sine", phase_cycles = 0.5 }`
or `source = { kind = "silence" }` in place of `slice`. A band-limited slot
declares `source = { kind = "band_limited", waveform = "triangle", phase_cycles = 0 }`.
Generated sources expose a single input named `mono` by default. Pitched sources start
with the authored phase in cycles in `[0, 1)`. The sine emits
`sin(2π × phase)`. The frequency of a pitched source is
`mapping.reference_pitch_hz` times the same tracked or untracked ratio
used by file sources, including variation and modulation. The reference
pitch is required even when tracking is disabled. Silence supplies zero
to the same per-voice processing and participates in voice admission,
chokes, and note release.

A zero-phase sine, band-limited or wavetable slot can declare `random_phase = true`.
Trace preparation selects one independent phase in `[0, 1)` from the performance
seed and voice identity and records it as `oscillator_phase_cycles` at the
voice start. Hash the ASCII domain `ufor-oscillator-phase-v1`, a zero byte,
the 64-bit big-endian performance seed, and the UTF-8 voice ID with SHA-256.
Take the high 53 digest bits and divide by `2^53`. Playback starts the oscillator
at that phase, including when the start is delayed. Fixed-phase starts omit
this trace field.

Band-limited waveforms use a positive fundamental. The triangle starts at zero
and rises toward its peak at phase 1/4. The square is positive in the first
half-cycle and negative in the second. The centered saw rises through zero
and jumps downward at phase 1/2. These conventions define the phase of the
underlying wave. The renderer limits its harmonics according to the output
sample rate and the resolved pitch, including pitch modulation.

A noise slot declares `source = { kind = "noise", distribution = "uniform", peak = 1 }`.
`peak` is a normalized amplitude in `(0, 1]`. The `uniform` distribution emits
samples uniformly from `-peak` to `peak`. `sum_of_four_uniforms` emits the mean
of four independent draws from that same interval. Both have zero mean, with
standard deviations of `peak / sqrt(3)` and `peak / sqrt(12)` respectively.
Noise generates one sample per output frame independently of the resolved pitch.
Trace preparation derives a separate `noise_key` for each voice using the
[noise-v1 stream contract](noise-synthesis.md#noise-v1-stream-contract).
At elapsed voice frame `n`, the uniform source uses white sample `n`.
The four-uniform source averages white samples `4n` through `4n + 3` with
unsigned 64-bit index wrap. The renderer multiplies the result by `peak`.
Setting `stereo = true` on a noise source exposes ordered `left` and `right`
inputs. At voice frame `n`, the two channels use noise sample indices `2n`
and `2n + 1` with unsigned 64-bit wrap. For a four-uniform source, each of
those indices expands to its own four white draws by the same rule.

A `unison` source exposes ordered `left` and `right` inputs. It declares
one periodic waveform (`sine`, `triangle`, `square` or `saw`), a common
`phase_cycles` and an ordered `voices` list of two through nine components.
Each component has `detune_cents` in `[-12000, 12000]` and `left_gain` and
`right_gain` in `[-1, 1]`. Each oscillator starts at the same resolved phase
and runs at the slot's resolved frequency times `2^(detune_cents/1200)`.
The renderer sums each oscillator into both channels with its respective
gains before applying the slot's per-voice processing. Band limiting uses
each component's own resolved frequency.

An `oscillator_pair` source declares a shared `waveform` and `phase_cycles`,
`modulator_detune_cents` in `[-12000, 12000]`, and a dimensionless `depth`
in `[0, 100]`. The modulator starts at the same resolved phase as the
carrier and advances at the slot's resolved frequency times
`2^(modulator_detune_cents/1200)`. For `mode="ring"`, the frame's output
is the carrier sample multiplied by the current modulator sample and depth.
For `mode="frequency"`, the output is the current carrier sample. Its
phase advances at the resolved frequency times `1 + depth * modulator`
for that frame. Zero instantaneous frequency holds phase and negative
frequency advances in reverse. Band limiting uses the absolute frequency
of each oscillator. Setting `stereo=true` copies the result to ordered
`left` and `right` inputs before the slot's per-voice processing.

An oscillator-pair slot can bind voice-scoped modulation to
`oscillator-pair.detune_cents` or `oscillator-pair.depth_scale`.
The detune adjustment defaults to zero cents, is bounded to
`[-120000, 120000]`, and adds to the modulator's authored detune.
The signed depth scale defaults to one and multiplies the authored depth.
These targets belong to the effective slot settings and can be inherited
from its slot group. Both oscillators keep their phases when controls change.

Generated slots use note-on triggers and their authored envelopes. Slot
delay and variation in delay, pitch, or gain remain available. File
direction, playback mode, repeat and sample-end overrides, alignment,
and variation in source offset apply only to file slots. Instrument file
playback defaults do not apply to generated slots. Declare assets and slices
for every recording used, including references inside a generated source.
Scores without recordings can leave both lists empty.

The [sampler examples](../conformance/sampler-instruments.json) show three
mono note-on sources. Use the slot mapping and tuning for pitch. Reference
mono slices by name, using their half-open bounds without file loop settings.
Voice parameters must match the source kind and its authored defaults.

* `wavetable` takes 1 to 256 ordered `cycles` of equal length, at least two
  frames each. Each slice represents one period. Start at `phase_cycles`
  in [0, 1). Linearly blend adjacent cycles at `wavetable.scan * (count - 1)`
  using the same phase. Scan is a ratio in [0, 1]. Both defaults are zero.
* `granular` reads a finite `slice` with a separate wrapping cursor per note.
  Add `granular.position` as a fraction of the slice length and wrap.
  `granular.freeze` at or above 0.5 holds the cursor while grain launches
  continue. Both are ratios in [0, 1] starting at zero. Use Hann windows,
  `granular.duration_seconds` from 0.001 to 2 seconds (default 0.1) and
  `granular.density_hz` from 0.1 to 1000 Hz (default 20). Set
  `body.maximum_grains` from 1 to 4096 (default 128) across all voices.
  Skip launches at capacity without displacing active grains.
* `partials` takes 1 to 256 sinusoids with positive `frequency_hz`, signed
  `gain` and `phase_cycles` in [0, 1) (default zero). Multiply each gain
  by its `amplitude` track. On the positive integer `frame_rate_hz` clock,
  start at frame zero, interpolate nonnegative values linearly between
  strictly increasing integer frames and hold the final value. Add the
  optional `residual_slice` once from note onset.

For measurement stimuli, layer sine and seeded noise slots, use explicit
channel gains and filters, and sequence the notes by channel. For repeatable
sample identity across renderers, seal the calibrated output as a recording
and play that asset. Calibration and export belong to the renderer.

Sampler `processing.amplitude` accepts signed ratio bounds and multiplying
route amounts. A negative ratio reverses signal polarity. The amplifier
envelope remains unipolar.

A file slot can capture a controller-dependent interval with `source_window`.
The slice sets the maximum allowed extent. `offset_frames` is a nonnegative
distance from the slice's playback head, with zero as the default.
`offset_depths` and `end_depths` map declared control names to signed integer
source-frame depths of magnitude at most 2^53. The current part's retained
values override the instrument defaults. The note's control values override
both for that onset only.

Unipolar values already lie in [0, 1]. A bipolar value `v` contributes at
`(v + 1) / 2`. Multiply each normalized value by its depth in binary64 and
truncate toward zero before summing. Add the offset contributions to
`offset_frames` and floor the result at the slice's playback head. Add the
end contributions to the slice length and cap the result at that length.
Backward traversal measures both distances from the slice's exclusive high
frame. The captured `window` reports the resulting physical half-open interval
in either direction.

This profile requires a directional, unlooped note-on slot without repeats,
sample-end processing, alignment, or randomized offset. The default
`empty_policy = "reject"` checks possible start and end ranges independently
so every supported setting leaves a nonempty interval. With
`empty_policy = "choke_only"`, an onset that resolves to an empty interval
applies the selected slot's choke rules at the note tick. It creates no voice
and uses no voice capacity, even if the slot has an authored start delay.
Later controller changes affect subsequent note onsets.

With `loop_policy = "preserve_continuous"`, the model retains declared
`end_depths` for a directional slot with a matching indefinite
`through_release` loop. The authored end applies throughout playback and
release. The slot captures the onset if it declares an offset or offset
depths. The latest possible onset must be at or before the loop start in
playback order. Without a captured offset the slot starts at the first
frame of the authored slice and requires end depths. This policy
requires the default `empty_policy`. The unlooped policy remains the
default.

With `loop_policy = "capture_containing_loop"`, a directional note-on
slot captures both bounds while retaining its matching authored loop.
In playback order the latest possible start must be at or before the
loop start, and the earliest possible end must be at or after the
exclusive loop end. The captured end limits traversal after a sustain
loop releases or a finite
loop runs out of repetitions. This policy requires the default
`empty_policy` and allows loop repetitions, while still excluding
whole-sample repetitions, sample-end processing and other onset offsets.

`capture_containing_loop` also accepts
`loop_exit_release_time_constant_seconds` on sustain or finite loops.
The onset must stay at or before loop entry and the captured end must
identify a terminal sample in the authored slice. The trace retains the
authored playback end while looping and reports the separate physical
`terminal_frame`. That frame can precede the captured onset in playback
order. After sustain release or the last finite wrap, the portable cursor
holds the terminal sample upon reaching its penultimate frame or if the
cursor is already past it. It reports the hold frame so the consumer can
start the specified fast release. Retirement is evaluated on individual
output frames.

A directional file note-on slot can declare `loop_point_controls` with
independent signed integer `start_depths` and `end_depths`. These maps
refer to declared unipolar part controls. A consumer supplies the final
value of each control for its render callback and uses the resulting
geometry throughout that callback. Each depth is measured in playback-order
source frames. Multiply with binary32 arithmetic and truncate toward zero
before adding the contributions to the authored bounds. Clamp both bounds
to the interval from the beginning of the playback stream to the authored
sample end. Raise the inclusive end to the resolved start if they cross.
The result is a nonempty half-open interval in physical file frames.
Backward playback uses the decoded asset length to reflect the bounds.

`pre_entry_fade_frames` is the maximum fade width in native frames.
The resolver limits that width to the source audio before the resolved
entry, including when the loop collapses to one frame. A callback can move
the loop before the authored onset offset. File slices may use a pre-entry
fade or no authored fade. The format excludes alternating traversal,
overlap fades, and controller-dependent source windows in combination
with callback loop controls.

The shared Rust cursor can install the resolved points before it settles
the first frame of the callback. The update preserves fractional source
position. If a smaller loop leaves the current index beyond its wrap
boundary, the cursor wraps by the new period when it settles the frame.
A release due at that frame can cancel a sustain wrap. Install the same
resolved points before restoring a cursor snapshot.

An optional file slot `onset_grid` sets an exact positive `period_beats`
and an optional nonnegative `offset_beats` (default zero) on the host's
quarter-note clock. It applies to ordinary note-on slots. This profile
requires zero fixed and randomized start delay and excludes
controller-dependent source windows.

For offline playback, set `stretch_beats = "3/2 beats"` on a forward
one-shot note slot to fit its slice into one and a half quarter notes
from the actual onset, independently of pitch. Use the host tempo map.
Optional `preserve_attack_frames` (default zero) counts native source
frames to play at the normal pitched rate within that duration. Stretch
only the remainder. Leave at least one source frame after the attack.
The renderer must reject a target too short to fit the attack and remainder.
Use a fixed slice without loops, repeats, held ends, source windows,
alignment or randomized offsets. An onset grid can still set the start.

This complete example uses synthetic asset metadata for illustration. Its zero
hash is not a claim about an existing file. Real scores require measured
asset facts, as supplied by Recs' importer.

```toml
format = "recs"
version = 4
kind = "instrument"
name = "glass"
title = "Glass"
parameters = []

[[timebases]]
name = "native"

[timebases.rate]
numerator = 44100

[[timebases]]
name = "output"

[timebases.rate]
numerator = 48000

[[assets]]
name = "glass"
encoding = "WAV/PCM_16"
location = { kind = "relative_file", path = "audio/glass.wav" }
content = { byte_length = 88244, sha256 = "0000000000000000000000000000000000000000000000000000000000000000" }

[assets.audio]
timebase = "native"
channels = ["mono"]
frames = 44100

[body]
kind = "sample_instrument"

[body.settings]

[body.settings.voice_policy]
maximum_voices = 16
same_key = "release"
overflow = "release_oldest"

[[body.slices]]
name = "whole"
asset = "glass"
end_frame = 44100

[[body.slots]]
name = "middle"
slice = "whole"

[[body.slots.channels]]
input = "mono"
output = "left"
gain = 0.7071067811865476

[[body.slots.channels]]
input = "mono"
output = "right"
gain = 0.7071067811865476

[body.slots.mapping]
lowest_key = 48
highest_key = 84
reference_pitch_hz = 440.0

[[inputs]]
name = "performance"

[inputs.stream]
family = "event"
timebase = "output"
kinds = ["trigger", "release", "control_change"]

[inputs.binding]
performance = true

[[outputs]]
name = "audio"

[outputs.stream]
timebase = "output"
channels = ["left", "right"]

[outputs.binding]
audio = true
```

The [native example](../conformance/instrument.json) is a portable instrument
case with explicit synthetic metadata. safaz owns the corresponding SFZ
conversion fixture. It covers 44.1/48 kHz
separation, exact envelope times, slice endpoints, and velocity mapping without
loading or generating audio. JSON Schema lives in
[scores.json](../schema/scores.json).

## Musical settings and inheritance

`ufor.samples.playback` owns mappings, traversal, slices, and loops.
`controls`, `selection`, `crossfade`, and `processing` own the other specialized
musical declarations. These use Ufor's common frozen model and identifier rule.
Authoring accepts [unit strings](units.md) through reccy's Pint parser.
Canonical Hz and other scalar magnitudes are numeric; envelope/LFO time and
phase retain exact rational representations. No Pint Quantity objects are stored.
Frequency/ratio expression authoring remains in the musical definitions.

`SlotPlayback.direction` and `.mode` are nullable overrides. Null/omitted values
inherit; an explicit default overrides, even after full JSON/TOML serialization.
A slot's amplitude `envelope` is either absent or one complete shared
`ufor.envelfo.Envelope`; it never merges individual stages. The instrument
supplies a default instantaneous gate. Amplitude envelopes are unipolar and
voice-scoped. Named `envelfos` are keyed by local IDs. Each use owns its scope
and clock, with flat tagged `lfo`, `envelope`, `stages`, `sample_hold`, `patch`,
or `reference` definitions. The old named
`envelopes` and `lfos` fields are rejected.

A slot may name one non-nested group. A group provides an optional selection set
and the five whole sound-setting categories: processing, amplitude envelope,
envelfos, modulation, and bindings. For each category, an explicitly
authored slot value replaces the group's complete value; an omitted slot value
inherits the group value. A group does not affect mappings, slices, channel routes,
playback, choke groups, articulations, crossfades, or microphone synchronization.
Groups are therefore configuration sharing, not alternate selection or voice-state
groups.

Serialization and library normalization preserve omitted slot categories rather
than writing their defaults as explicit overrides. An explicitly authored neutral
category, such as `processing = { volume_db = 0 }`, still replaces the group value.
An omitted or null slot selection inherits the group's selection; `selection =
false` explicitly disables it, and a name selects that set. An explicit null
amplitude envelope overrides the group and falls back to the instrument envelope;
its TOML spelling is `envelope = false`. JSON and Python also accept that spelling.

For a note-on sampler's amplitude envelope or named voice modulation envelope,
`stage_controls` can add to a finite segment's duration and target at entry.
Each record selects the
`on` or `release` phase and a zero-based `segment_index` within that phase.
`duration_depths` maps declared controls to signed exact seconds and
`target_depths` maps them to signed level differences. The host samples the
voice part's retained control values at entry and adds each depth multiplied by
its value to the corresponding authored segment field. These controls are
unipolar and use their declared default before a part change. Values captured
for one segment stay fixed until that segment ends.

The envelope uses finite seconds-clock stages, a held sustain, and an explicit
release ending at zero. Every combination of declared control values must keep
the duration nonnegative and the target within [0, 1]. A controlled envelope
may include sampled progress curves. A stage-controlled envelope's generator
binding can declare a source domain of [-1, 1] to map a signed route-depth
scale. The envelope's captured levels stay in [0, 1].
A named envelope captures once per voice
and stage, and all its modulation routes use the same signal. Release of a
named envelope starts from its own level. Voice lifetime follows the amplitude
envelope. Latched key or velocity duration modulation and looping envelopes
have separate stage semantics.

Linked microphone captures use `selection`, `take`, and `microphone` on each
slot. A selection chooses one take ID, then activates every eligible slot with
that ID, so close, room, and ambient captures remain synchronized. Every linked
take for one selection and trigger kind must declare the same microphone IDs;
ordinary slots and linked takes cannot share that selection/trigger partition.
Each slot retains its own explicit channel routes, gain, and output destination.
Frame coordinates for slices, loops, source windows and variation may be
written as exact frame quantities such as `"240 frames"`.
`alignment_frames` is a signed native-frame offset added to that slot's source
position before traversal; it compensates for capture-start differences without
changing slice or loop coordinates. `take`, `microphone`, and nonzero alignment
are valid only together with a selection.

`variation` declares maximum per-voice delay, native offset, pitch-cents, and
gain-dB variation. For example, these bounds can be written as `"5 ms"`,
`"3 frames"`, `"12 cents"`, and `"1 dB"`. The numeric values resolve during
preparation and are carried by the
voice action, never drawn by an audio callback. Linked microphone slots sharing
a selected take also share the resolved variation. The exact seeded algorithm
and ranges are in [Sample performance](sample-performance.md#parameter-variation).

`random_range` is a portable half-open interval from zero through one. It is an
eligibility condition, not a selection set: overlapping intervals layer and gaps
can select no slot. Every slot considered for one input event shares one seeded
draw, so linked microphone captures and overlapping layers stay coherent. The
exact draw contract is in [Sample performance](sample-performance.md#random-range-conditions).

Key and velocity ranges are inclusive. Keys are unrestricted integers, independent
of pitch. Pitch tracking requires `reference_pitch_hz`; the eventual player also
requires a resolved trigger pitch. Unpitched mappings need no invented pitch.
The pitch ratio is target/reference times `2 ** (combined_cents / 1200)`;
resampling additionally uses native/output rate. It changes traversal speed,
not the asset's native frame coordinates, and is not time stretching.

Forward traversal reads first to last; backward reads last to first; mirror
reads first to last and back once without doubling the turning endpoint.
For A B C D this is A B C D C B A. Loops require at least two frames,
`while_held` playback, and have an independent forward, backward, or alternating
direction. The slot's whole-sample direction does not replace its loop
direction. Loop crossfade is either zero or at least two frames
and shorter than half the loop. Mirror loops cannot crossfade. `until_release`
leaves the loop when the logical gate opens; `through_release` continues it
through the amplitude release. Detailed audio traversal conformance belongs to
the deferred execution work, not to the scalar envelope evaluator.

Selection sets retain cycle/random/shuffle declarations; slots reference them.
Matching ordinary layers coexist with selected alternatives. `random` and
`shuffle` use the `sha256-counter-v1` seeded state contract in
[Sample performance](sample-performance.md#alternate-sample-selection): state is
per part, selection set, trigger kind, key, and sorted eligible-slot IDs. Choke
groups retain immediate/fade/release modes; fade alone requires a positive fade
time. Choking is distinct from physical or logical release.
Release and sustain-transition slots require one-shot playback. Sustain slots
require the declared unipolar sustain control, an untracked mapping containing
`event_key`, and consistent event keys across alternate takes.

An instrument may declare `voice_policy` when it has a fixed capacity.
`maximum_voices` is a positive integer and counts rendered slot voices, so a
layered trigger may consume several voices. `same_key` applies first to voices
with the same logical input key in that part: `stack` keeps them,
`release` sends them through their normal release path, and `replace` ends them
immediately. When capacity is still needed, `overflow` applies to the oldest
remaining active voices: `release_oldest` releases them and `replace_oldest`
ends them. Ties use trigger ordinal. Explicit chokes take precedence over this
general policy. These are player requirements; the format does not provide a
voice engine.

Named `body.voice_pools` provide independent per-part capacities for selected
sample slots. Each slot may reference one pool through `voice_pool`; unpooled
slots do not consume its capacity. A pool uses the same `VoicePolicy` settings,
but applies them only to active voices from its slots in that part. On a trigger,
chokes run first, then pool policies, then the instrument-wide policy. A
simultaneous batch larger than its pool capacity is rejected rather than
silently dropping a new layer.

Articulation IDs and references are unique and checked. Keyswitches are latched
or momentary and may consume their trigger. Control selectors use disjoint
inclusive ranges inside the declared control domain. The intended player keeps
selection per part. The sample preparer
implements latched keyswitches, including consumed switches and clearing a
selection. It rejects momentary and control-driven articulation bindings. Synth
preparation rejects articulation declarations entirely. Matching momentary
release by trigger identity remains a requirement for future support. Release-slot
selection currently reads the part's articulation at release time; the trace does
not retain an independent onset articulation for later release selection.

A sample slot can also use `key_latch` to gate selection with a part-local
boolean. It starts at `initially_enabled`. Selecting any of its
`articulations` enables the latch. Switching from a member of that list to
another articulation outside the list clears it. Instruments with a legacy
single `articulation` still load and serialize using the list.
The `press` and `release` actions assign the latch on physical key edges, including
consumed switches. A key assignment takes precedence over an articulation
change on the same event. Selection observes the new state on that event.
Snapshots preserve the latch and physical keys so a restored release updates
the same part and slot.

Layer crossfades remain separate from modulation routes. Note-only slots keep
key and velocity transitions inside their eligibility ranges. Mixed slots
allow their note fades to extend beyond the accepted notes and can use coincident
incoming velocity bounds for a step that enables gain at the threshold.
Control fades use declared control
domains. Clamp normalized transition position to [0,1]. Linear fade-in/out uses
`t` / `1-t`; equal-power uses `sin(pi*t/2)` / `cos(pi*t/2)`. Multiply weights
within a slot without normalizing across layers. Zero weight does not suppress
selection or voice ownership. Static fades are latched at onset; live fades
smooth position before applying the gain law so complementary pairs remain
complementary. Layer-crossfade audio conformance remains deferred; scalar source
smoothing follows [instrument control evolution](control-evolution.md).

## Resonant filters

`processing.filters` is an ordered list of named voice-scoped resonant filters.
Each filter has a response (`lowpass`, `highpass`, `bandpass`, or `notch`),
`cutoff_hz`, positive `q`, and one or two `stages`. Stages cascade identical
filters, producing a configurable second- or fourth-order response. Filters run
after sample traversal; `filter_order` selects their position relative to
amplitude, and pan, channel routing, and mixing follow. Their
order in the list is their processing order. Each rendered voice owns the state
for every stage.

The exact profile is RBJ Audio EQ Cookbook v1. For output rate `R`, resolved
cutoff `f`, and Q `q`, calculate `w = 2*pi*f/R`, `alpha = sin(w)/(2*q)`, and
`c = cos(w)`. Use numerator coefficients `(1-c)/2, 1-c, (1-c)/2` for lowpass,
`(1+c)/2, -(1+c), (1+c)/2` for highpass, `alpha, 0, -alpha` for bandpass, and
`1, -2*c, 1` for notch. The denominator is `1+alpha, -2*c, 1-alpha`; divide all
coefficients by its first value. These coefficients describe the **static transfer
function**, not the state recurrence for changing parameters. Implementations
compare each coefficient within the filter's
configured `tolerance.coefficient` and frequency-response magnitude within
`tolerance.response_db` dB.

Render with the trapezoidal state-variable recurrence below. This replaces the
previous direct-form II transposed requirement: retaining direct-form delay state
while switching between individually stable coefficient sets can cause growing
zero-input oscillations. The static RBJ responses and authored fields are unchanged.

For each stage and source channel, initialize independent states `s1 = s2 = 0`.
At each output sample, resolve cutoff and Q, apply the boundary policy, and compute:

```text
g = tan(pi * f / R)
k = 1 / q
a1 = 1 / (1 + g * (g + k))
a2 = g * a1
a3 = g * a2
v3 = input - s2
v1 = a1 * s1 + a2 * v3
v2 = s2 + a2 * s1 + a3 * v3
band = k * v1
low = v2
high = input - band - low
notch = input - band
s1 = 2 * v1 - s1
s2 = 2 * v2 - s2
```

Select the named response as the stage output. `band` has constant 0 dB peak
gain, matching the RBJ bandpass above. For small Q, avoid overflowing `1/q` by
using the algebraically equivalent `d = q * (1 + g*g) + g`, `a1 = q/d`,
`a2 = g*a1`, `a3 = g*a2`, and `band = s1/d + (g/d)*v3`, using the old `s1`.
Implementations must reject non-finite numerical results rather than emit them.

Install each sample's coefficients before processing that sample. Changes to
cutoff or Q preserve `s1` and `s2`; do not reset, interpolate coefficients, or add
hidden smoothing. Declared control-source smoothing still applies before mapping.
Filter identity, response, order, and stage count are fixed for a voice. Stages
cascade in order, with all stages of one filter using the same resolved values.
`processing.filter_order` selects `before_amplitude` (the default) or
`after_amplitude` for each voice's complete filter chain. The amplitude stage
includes the amplitude envelope, velocity gain, volume, and changing amplitude
controls. Pan, channel routing, and mixing follow the chain in either order.
The order is fixed for the voice and is not a modulation target.
For samples, apply the effective slot/group filter
list first, then the instrument filter list, both independently per voice.
Active slot/group and instrument filter lists must declare the same order;
conflicting orders are invalid. An empty list imposes no ordering requirement.
The setting inherits with the complete `processing` category.
For example, this processing declaration filters the amplitude-shaped source:

```json
{"filter_order": "after_amplitude", "filters": [
  {"name": "tone", "response": "lowpass", "cutoff_hz": 1000, "q": 1}
]}
```
Identical local filter IDs in those lists retain separate parameter namespaces
and states. Stops and source/envelope completion discard all filter state; no
extra filter tail extends a voice's lifetime.

Snapshots preserve every stage/channel state before the next sample. Arbitrary
block partitions and serialized restores must reproduce the same continuation.
Conformance includes static RBJ responses, rapidly changing cutoff and Q,
zero-input state decay, declared clamp/error boundaries, independent channel and
voice state, and exact lifecycle boundaries. With zero input, the ideal recurrence
does not increase `s1*s1 + s2*s2` for positive Q and cutoff below Nyquist, even
when parameters change each sample. This does not imply bounded output for
arbitrarily large inputs/Q, absence of modulation aliasing, or bitwise identity.

Numerical basis: [Cytomic's trapezoidal state-variable derivation](https://cytomic.com/files/dsp/SvfLinearTrapOptimised2.pdf).

`cutoff_hz` must resolve into `[minimum_hz, nyquist_ratio * R/2]`. The default
`boundary = "error"` rejects an out-of-range resolved value. Configuring
`boundary = "clamp"` clips it to that interval. `minimum_hz` and `nyquist_ratio`
are authored per filter, so an instrument can choose its useful low-frequency
limit and Nyquist margin explicitly. Q must remain positive in either policy.

Routes target `filter-ID.cutoff_hz` in Hz or `filter-ID.q` as a ratio. They use
the common replace, add, and multiply reduction rules. Resolve all routes before
applying the filter boundary policy; a player must report an error or clamp the
effective cutoff according to that policy, never silently substitute a value.

## Source bindings and parameter addresses

Each entry of `modulation.sources` has exactly one `bindings` entry with the
same ID. Bindings have tagged forms:

| Kind | Binding fields | Source contract |
| --- | --- | --- |
| `key` | `name`, `kind` | Voice scope; integer bounds covering selected keys and integer mapping knots |
| `velocity` | `name`, `kind` | Voice scope and [0,1] domain |
| `control` | `name`, `kind`, `control`, exact seconds `smoothing` (default `1/200`) | Declared polarity domain; instrument/part/trigger scope |
| `envelfo` | `name`, `kind`, `reference`, optional `output`, `release_timing` | Existing named generator; scope and output domain checked; Patch bindings select an output |

Control smoothing is an interruptible linear transition in the source domain,
before route mapping. Exact timing, scope lifetime, and trigger initialization
follow [instrument control evolution](control-evolution.md). The scalar reference
is implemented in `ufor.samples.controls`; audio realization remains in engines.

A source ID never resolves into another slot. Instrument-scoped generators may
be shared by voices through explicit bindings; slot generators are voice-only.
LFO activation weight remains separate from its scalar signal. There is no
second sample-specific envelope, LFO, waveform, or route implementation.

Structured target names and parameters are:

| Name | Parameter | Unit |
| --- | --- | --- |
| `processing` | `amplitude` | ratio, base 1 |
| `processing` | `volume_db`, `tuning_cents`, `pan`, `stereo_balance` | db, cents, normalized, normalized |
| `eq-ID` | `frequency_hz`, `gain_db`, `resonance` | hz, db, ratio |
| `filter-ID` | `cutoff_hz`, `q` | hz, ratio |
| `envelope` or `envelfo-ID` | `on-N-duration`, `release-N-duration` | seconds or beats from the envelope clock |
| `envelfo-ID` | `rate`, `depth` | hz, ratio |

N is a zero-based segment index. The declaration's unit and default must match
the actual bound setting. Envelope parameter scope matches its generator;
duration inputs are latched from key or velocity. Arbitrary recursive generator
modulation is not introduced. Generic routes retain explicit finite domains,
add/multiply operations, mapping knots, and runtime result checks.

Rate and depth target named voice LFOs on a seconds clock with elapsed position.
Use the authored rate and depth as the defaults. Rate may be zero, and the depth
domain is `0` through `1 - abs(center)`. Control bindings can update either
parameter during playback. Key and velocity bindings supply values at voice
start. Sources that read generator outputs cannot drive these targets.
An LFO targeted by rate or depth modulation cannot declare markers or receive
authored LFO commands. Other named LFOs may still use markers and commands.

At output frame `n`, apply eligible input actions in the existing event order,
then evaluate the routed depth and rate for that frame. Sample the waveform at
the phase already reached at `n`, scaling its contribution around the authored
center by the new depth. Advance phase using the new rate over the interval from
`n` to `n + 1`. A zero rate holds phase while activation age, delay and fade
continue to follow elapsed time. Use the same control history across render
partitions and snapshot continuation.

## Processing and channels

The sampler's `note_velocity` binding supplies normalized velocity from
`0` to `1` for voices with a note key. It supplies `2` for a keyless start.
Use a voice source with domain `[0,2]` to author separate values for these
starts. The `velocity` binding includes the configured controller-trigger
velocity and retains domain `[0,1]`.

A sample started by a controller has no matching note-off. Its loop follows
the slot's traversal and retirement rules, including release by an admitted
choking voice.
Key and velocity crossfades on mixed note and controller slots apply at
note onset. The `square_root` law takes the square root of the linear onset gain.

Instrument and slot processing both run per voice, before mixing. Instrument
settings affect every voice; they are not a single post-mix effect. Their
volume and tuning add in dB/cents, while polarity inversion composes by XOR.
Slot EQ bands precede instrument EQ bands, with IDs local to each scope.
EQ bands are RBJ biquads with a positive center frequency and width.
Specify the width with `resonance` (Q) or `bandwidth_octaves`. Their
`response` is `peaking` by default, or `low_shelf` or `high_shelf`. The
prepared player checks the frequency against output Nyquist and retains
independent filter state per voice.
A shared post-mix effect belongs to a separate processor graph.

Channel routes explicitly name input/output channels and linear gains. There is
no implicit stereo interpretation or downmix. Standard mono-to-stereo mapping
has `sqrt(1/2)` gain to each side; stereo identity has unity corresponding gains.
Custom matrices are allowed when spatial controls are unused.

`pan` requires a `mono` input and an ordered pair of output channels. In an
even-sized output layout, routes select one pair at zero-based indices
`2*n` and `2*n+1`, in that order, with gain `sqrt(1/2)` on both routes.
`stereo_balance` routes the `left` and `right` inputs to those same pair
positions in order, with unity gain on both routes.
Instrument and slot values, including routes, combine into one spatial
operation. Pan varies the canonical map to `cos(pi*(p+1)/4)` /
`sin(pi*(p+1)/4)`; it does not apply a second
center attenuation. Native balance attenuates the opposite channel linearly by
`1-abs(b)` and leaves the other channel unchanged. The explicit `sfizz` law uses
the gains specified above. Neither law folds channels together. Combined ranges
must stay within [-1,1], including neutral amounts
during delayed/fading LFO activation. No clipping or automatic normalization is
part of the instrument format.

## SFZ conversion

[Safaz](https://github.com/rec/safaz) owns SFZ conversion and sample-file
inspection. It consumes the native instrument models described here.

## Preparation boundary

The pure preparers resolve slot/group settings, enforce logical voice limits and
trigger lifetimes, and produce ordered action traces. Definitions remain required
for final playback and DSP decisions. Linked microphones have take/alignment
metadata and shared selection; media alignment and rendering belong to hosts.
Momentary/control-driven articulation execution and audio exhaustion remain outside
the sample preparer profile. Separate audio effect graphs are defined in
`ufor.audio_effects`; the lifecycle preparer does not execute them.
See [capabilities](capabilities.md).

## Performance and voice state decisions

These state-machine rules retain the useful existing instrument semantics.
The supported lifecycle subset is implemented and regression-tested; the table
also records future player obligations such as articulation and audio completion:

| Input/cause | Required behavior |
| --- | --- |
| Trigger | Resolve articulation/selection once for that trigger, then create all selected layers; overlapping equal-key triggers remain independent |
| Physical release | Mark the identified trigger physically released; fire eligible physical-release samples once |
| Sustain held | Defer ordinary logical gate release while the part's sustain control is above its declared threshold |
| Sustain falling below threshold | Release deferred logical gates in original trigger order and fire eligible logical-release samples once |
| Repeated or unknown release | No extra release samples or restarted envelope |
| Choke/steal/transport stop | Use that distinct retirement cause; do not fabricate a physical release or fire its samples |
| One-shot or release/sustain sample | Ordinary physical release does not truncate it; explicit retirement still applies |
| Envelope completion | Retire only when the voice contract assigns that envelope the amplitude-lifetime role |

Process equal-time inputs in ordinal order, including controls, keyswitches,
trigger creation, and releases. Do not batch by event kind. A pedal change
before release at one tick can change whether that release is deferred.
Sample articulation keyswitches are part-local. A latched switch remains active
after its key is released; a consumed switch produces no sample voice. With no
declared default, articulation-gated slots remain silent until selected. A
switch key with no assigned articulation clears the current selection by
default. Set `preserve_selection=true` to leave the selection and its
articulation-driven latches in place. Physical latch edges still apply. Slot
control conditions are inclusive and read the last part-scoped value, or the
declared control default until a change arrives. Preparation snapshots retain
both the selected articulation and the last part control values.
Legato is a host performance policy that may omit a trigger; it is not inferred
by an envelope from another key's activity. Pitch changes do not mutate a
trigger's selection key or select another sample retrospectively.

The declared voice policy handles capacity pressure deterministically. Current
action traces preserve same-key, choke, oldest-voice, and trigger ordinal rules
without depending on audio block size; oversized trigger batches are rejected.

Selection state belongs to named sets and resets from the explicit performance
seed at performance start. The pure portable selector covers cycle, random, and
shuffle modes, and the sample preparer uses that selector. Linked microphone
take groups share one take-selection identity across microphone slots.
