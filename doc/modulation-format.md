# Envelfo modulation

This profile defines portable envelopes and LFO controls. It includes frozen
definitions, exact clock coordinates, event/state transitions, and scalar
reference mathematics. Stateful generator evaluation lives in the separate
enveLFO runtime; Ufor owns its definitions and state records. Ufor does not
render audio, schedule devices, or implement a sampler.

`envelfo` is the common score kind, using `format =
"recs"`, `version = 4`, `name`, `title`, and `body` fields. Its body is tagged
`envelope`, `lfo`, `stages`, `sample_hold`, or `patch`. These round-trip through
the common TOML codec. The generated schema and
[scalar conformance fixtures](https://github.com/rec/envelfo/blob/main/conformance/modulation.json)
accompany the Python runtime in enveLFO and the shared curve mathematics in uFor.

Autonomous light controls also use `envelope.Curve`: an initial value and shared
segments, with final-value holding or whole-curve repetition. Curve values may
exceed the normalized domain, for example a gain above one. Trigger/release
`Envelope` retains its normalized bounds. The light profile adds `part` scope
and uses the same modulation evaluation; see [light-format.md](light-format.md).

## Clock, scope, and observation

Each definition chooses one clock: `seconds` or `beats`, where one beat is a
quarter note. Durations, positions, cycles, duty fractions, and rates use exact
rationals. Wire values are strings such as `"1/3"`; integers are also accepted
on input. Decimal strings such as `"0.1"` mean exactly 1/10. Floating-point
numbers and booleans are rejected in these fields. Canonical output is a
reduced fraction string, or an integer string when the denominator is one.
Envelope segment duration strings additionally require an explicit `s` or `beat`
unit, such as `"1/3 s"`; they serialize with that unit. An indefinite segment is
`{}` in TOML or `{"duration": null}` in JSON and holds until `advance`.
Finite segments can declare `progress_table` with 2 to 128 evenly spaced
normalized samples. Values must be finite and nondecreasing, with exact 0
and 1 endpoints. Between knots, progress is linearly interpolated. The
result scales the difference between the stage's entry level and target.
Release stages can use the same table with the level captured at the event.
An omitted table retains the numeric exponential `curve`. Sampled progress
requires `curve = 0`. The preparation budget counts each knot.
Bare rational text is distinct from the frequency-expression language; it does
not accept exponentiation. Unit-bearing authoring values additionally support
the quantity expressions described in [units](units.md).

The host supplies monotonically increasing coordinates in the chosen clock.
For a beat envelope, a tempo change alters elapsed seconds but does not restart
or rescale the segment's beat progress. At 120 BPM until second 1 and 60 BPM
afterward, beat positions at seconds 0, 0.5, 1, and 2 are 0, 1, 2, and 3. A
four-beat linear attack is respectively 0, 0.25, 0.5, and 0.75 complete. An LFO
at 1/4 cycles per beat has those same phases. Neither generator owns the tempo
map; the current recording `Timebase` remains physical. A beat-clock host must
supply the integrated musical position, not pass seconds to a beat definition.

No segment is rounded separately to an audio or control frame. Boundaries are
exact sums of durations. A host observes the value at its actual rational
sample position. An event between observations affects the next observation,
using its original time to compute interrupted values and subsequent progress.
Evaluation frequency and host block size cannot move an event or boundary.

`scope` is `voice` by default, or `part` or `instrument`. Generator-specific
restrictions still apply, including voice-only sample-and-hold. The owner allocates state for
each instance, separately from the validated definition. A shared instrument
LFO has one state per instrument instance; all joining voices observe that
state. A voice source has state per voice, including separately layered voices.
Two uses of a score never share state merely because their definition IDs
match. Gate routing to an instrument envelope must be explicit; it is not
implicitly the OR of every key in the instrument.

## Embedded envelope semantics and reusable envelope scores

### Captured exponential approach

One-shot, seconds-clock Envelope lists may also contain an
`exponential_approach` stage. Its fields are `asymptote`, `threshold`,
`time_constant` (seconds), `transition_to`, `transition_seconds` (seconds) and
`minimum_transition_distance` (default zero). `minimum_time_constant` defaults
to zero and floors positive time constants only; zero still skips the approach.
The time constant can be latched through an envelope `PHASE-INDEX-time_constant`
parameter in seconds, using the existing key/velocity parameter rules.
Threshold must differ from the
asymptote. All declared levels obey the enclosing envelope's polarity bounds.
Captured envelopes reject markers, looping, indefinite holds and nesting in
Stages; these have no specified captured-duration traversal contract yet.

At phase entry, capture the incoming level. For a reachable crossing, resolve
an ordinary Segment with `curve=log((threshold-asymptote)/(initial-asymptote))`
and `duration=-max(time_constant,minimum_time_constant)*curve`, followed by a linear terminal transition.
Starting at or beyond the threshold skips the approach. Zero time likewise
starts the terminal transition directly from the captured value.

Terminal speed is `max(abs(start-transition_to), minimum_transition_distance)`
divided by `transition_seconds`. Zero distance completes immediately; zero
transition time jumps to the final value. Derived durations round once to the
nearest nanosecond, with ties to even. The resolved segments are continuation
state and survive snapshots; render partitions must not resolve them again.
Note-off captures the current value at its event time before starting release.
The original authored phase remains in the definition, while the state stores
its resolved sequence separately. Existing authored Segment timing is unchanged.

After model changes regenerate the published schema with
`uv run --no-editable python schema/generate.py`.

### Sampler envelope stage controls

A sampler envelope with `stage_controls` normally samples its duration and
target depths from normalized part controls at stage entry.
`dynamic_stage_controls = true` additionally refreshes the active stage
at 16-frame intervals from voice onset, continuing across release. The
option requires stage control depths and inherits their existing envelope
and sampler constraints. Omission selects stage-entry sampling.

On each refresh, keep the stage's elapsed frames and entry level. A timed
stage shortened to a positive duration at or below elapsed time advances
from the last emitted level. A duration of zero applies the refreshed target
immediately. A sustained stage uses its refreshed target after its duration
has elapsed and uses its original entry level if the duration is extended
beyond the elapsed time. Release takes precedence over refreshing the
stage it leaves and starts from the last emitted level, or the initial level
if no frame has been emitted. The release stage reads controls at entry.
Render blocks and snapshot restore preserve the voice-relative refresh grid.

`stage_control_timing = "callback"` selects host callback timing. The
default is `"portable"`. Callback timing requires a zero initial level and
linear or 128-knot stage shapes. Stage entrance samples the callback's
offset zero. When `dynamic_stage_controls = true`, refresh occurs every
16 frames from each callback start, including while the first stage waits
to emit. A refresh observes the first input event at or after its offset
in the callback, or the final event if there is no later one. At offset
zero, the carried value is available unless an event replaces it there.
Same-offset events keep their final submitted value. Hosts supply the
complete callback event list before rendering and retain it across snapshot
replay. For MIDI, the binding determines the ascending controller order
for summing depths. Elapsed stage time accumulates in binary32 before
each emitted sample. Release begins from the last emitted level.

### Sampler callback key pressure

A trigger-scoped control binding may use `callback.key_pressure_group` on
ordinary note-on sampler slots. Its control must be the instrument's
`key_pressure_control`. Bindings with the same group, points, step, initial
value, and smoothing share the callback signal within a part, including
across slots.

For each group, the first requesting voice in render order supplies its
key for the whole callback. A voice can request the source through its
release. Read the last queued pressure for that key within the callback,
or its carried value. When no voice requests the source, use zero raw
pressure. Map through the evenly spaced points, truncate to a multiple of
the step if positive, then apply the existing callback smoother. The
shared smoother retains its state across changes of requesting voice and
through snapshot restore.

A trigger-scoped callback binding with no group reads the raw pressure
of the voice's own key. It uses points `[0, 1]`, zero step and smoothing,
and no initial override. The route can target an LFO parameter or a
sampler route depth. For each part and key, interpolate from the carried
value at the start of the callback through its queued pressure changes.
Keep the last value through silent callbacks and snapshot restore. A
voice starting partway through a callback reads its rate input from the
start of that first buffer. Depth uses the actual output frame. Both
use the output-frame offset in subsequent callbacks.

Part-scoped bindings without a group use the normal callback response
for their declared part controls.

`Envelope` and `LFO` inherit clock, scope, and position policy from `EnveLFO`.
Their generator-specific fields are flat, without a `body` wrapper. Patch and
Stage children inherit clock and scope; child overrides are rejected and inherited
settings are omitted from nested serialization. `EnveLFOReference` carries a
library score reference and parameter overrides. A reusable score is an `EnvelfoScore` with
`kind = "envelope"` in its body. Its LFO counterpart uses `kind = "lfo"`.
Only the score document has a `body` field. Concrete generators have their clock,
scope, and playback configuration directly on the definition.

Public score parameters currently bind only a root LFO rate, with Hz units and a
positive minimum. Hz parameters require a seconds clock in the score and when
instantiated; literal beat-clock LFOs remain supported. Portable materialization
normalizes overrides to finite f64 within the declared domain, then converts the
shortest decimal spelling to a checked i64 rational. Unknown overrides and exact
storage overflow fail explicitly. The [native/Python guide](rust-envelfo.md)
documents score interchange and generator-aware partial binding validation.

`Envelope` has an `initial` level, nonempty `segments` and an optional `release` list,
`hold`, `retrigger`, clock, scope, and polarity. Every segment has a
nonnegative `duration`, `to`, and finite `curve` (default zero). Targets
and the initial value lie in [0,1] for `unipolar`, the default, or [-1,1] for
`bipolar`. These are dimensionless control levels; a route assigns their
meaning as gain, cents, a frequency ratio, light intensity, or another quantity.

On a trigger, traverse `segments`. On release, abandon that traversal and
traverse `release` from the current level. Each list has its own local segment
indices starting at zero. The last on-segment target is held when `hold = true`
(the default). With `hold = false`, finishing the on-list completes a one-shot
envelope. Finishing the release-list always completes the envelope. Completion
holds its terminal value, which need not be zero. A host chooses whether a
particular amplitude envelope's completion retires a voice; a modulation
envelope's completion alone does not.

ADSR is an authoring preset that expands into this representation. There is
no second ADSR evaluator. Delay and hold are ordinary segments whose target
equals their entry level. For example, delay 1/10 second, attack 1/2 second,
hold 1/10 second, decay 1/4 second to 0.6, then sustain and release:

```toml
format = "recs"
version = 4
name = "soft-amplitude"
title = "Soft amplitude"
kind = "envelfo"

[body]
kind = "envelope"
initial = 0.0

[[body.segments]]
duration = "1/10 s"
to = 0.0

[[body.segments]]
duration = "1/2 s"
to = 1.0
curve = 5.0

[[body.segments]]
duration = "1/10 s"
to = 1.0

[[body.segments]]
duration = "1/4 s"
to = 0.6
curve = -5.0

[[body.release]]
duration = "1/2 s"
to = 0.0
curve = -5.0
```

For entry value a, target b, duration d > 0, and elapsed time t in [0,d],
let u = t/d. The value is `a + (b-a)*F(u,k)`, where k is `curve`:

```text
F(u,0) = u
F(u,k) = (exp(k*u)-1)/(exp(k)-1), when k != 0
F(0,k) = 0 and F(1,k) = 1 exactly
```

Positive k makes progress slow initially and fast near the end; negative k
does the reverse. The rule is independent of whether b is above or below a.
There is no asymptotic tail or logarithm of the target, so decay to zero and
crossing zero are well defined. Implementations should use `expm1` and the
algebraically equivalent negative-exponent form for positive k to avoid
overflow. Curve zero is the exact linear branch.

Segments occupy half-open intervals. At an endpoint, consume the segment and
any following zero-duration segments in order before observing or applying
an event. A zero-duration segment immediately sets its target. This also
applies at trigger and release time, and finite lists cannot create an
infinite zero-time transition loop.

## Envelope events and state

Events contain rational `at`, nonnegative integer `ordinal`, and `action`:
`note_on` or `note_off` for an activation-start envelope. Process them in strictly increasing `(at, ordinal)`
order within a source instance. Ordinals break equal-time ties; they may start
again at a later time. The host merges inputs and assigns these ordinals before
delivery. The reference rejects backward events and duplicate equal-time
ordinals. It does not silently sort or impose an action-type priority.

At a timestamp, advance the envelope through completed/zero-time segments,
apply each event in ordinal order, then observe. Consequently trigger followed
by release at the same timestamp differs from release followed by trigger.

| Input/state | Result |
| --- | --- |
| Initial state | Idle at `initial` when a release list or event-start policy is declared; otherwise the activation-start on-list begins immediately |
| First trigger | Begin on-list at `initial` |
| Active trigger with `current` (default) | Restart the complete on-list from the observed level |
| Active trigger with `reset` | Restart the complete on-list from `initial`, allowing a jump |
| Active trigger with `ignore` | Continue the current traversal or held level |
| Trigger after completion | Start again; `current` uses the terminal value, other policies use `initial` |
| Release during any on-segment or held state | Begin a declared release-list from the exact current value; without a release-list, keep running |
| Release while idle, completed, or already releasing | No change to the envelope |

Restarting the complete on-list includes any authored delay. `current` promises
no jump at its entry, but an authored zero-duration segment can still jump.
Release durations are measured anew and in full from the release event; they
are not shortened in proportion to the current level. Definition edits and
changes to segment durations require a new prepared instance in profile 1.

`EnvelfoEvent` supplies `note_on`/`note_off` events and playback commands.
`EnvelfoState.runtime` holds `EnvelopeState`: event ordering, phase, captured
start value, exact playback position and traversal count. enveLFO's `envelfo_at`
returns `EnvelfoValue`: value, weight and status (`idle`, `running`, `held`,
or `complete`). Observations do not mutate state. Audio voice retirement belongs
to enge, not the envelope model or standalone runtime.

Physical key release and logical gate release are distinct. Sustain-pedal and
legato policy belongs to the instrument/host: it may defer a gate
release or omit a retrigger. Once a logical release is delivered, the envelope
does not reinterpret it. Choke, voice stealing, release samples, and transport
stop are also instrument/host decisions, not alternate spellings of release.

## LFO phase, resets, and activation

`LFO.rate` is nonnegative cycles per clock unit. Zero freezes phase. `phase`
is the reset phase in [0,1), default zero; `duty_cycle` lies in [0,1], default
1/2. Both are rational, so transition comparisons are exact. Shape names reuse
`ufor.oscillator.Waveform`: sine, square, triangle, parabolic. For phase p and duty d:

```text
sine:     sin(2*pi*p), ignoring d
square:   +1 when p < d, otherwise -1
triangle: 2*p/d-1 when p < d, otherwise (1+d-2*p)/(1-d)
parabolic: -4*x*(1-abs(x)) for x = 2*p-1, ignoring d
```

At d=0, only the falling triangle branch is used; at d=1, only the rising
branch is used. The triangle peak is +1 at p=d for 0<d<1. A square is -1
exactly at its falling transition. The parabolic waveform starts at zero
with positive slope and reaches +1 and -1 at the first and third quarter
cycles. These equations describe single control observations, not
band-limited audio generation.

The state stores an anchor position a, its phase p, current rate r, activation
start, and last event ordinal. At x >= a, phase is exactly
`(p + r*(x-a)) modulo 1`. A `rate` event first advances to its position using
the previous rate, then installs the new rate without changing phase or the
activation start. Profile 1 rate automation is piecewise constant; continuous
rate ramps need a separately specified integration contract.

`ufor.envelfo.LFO` is the canonical model, with `shape` selecting the waveform.
Initialization and timestamped playback use `envelfo.runtime`, not an evaluator
inside uFor. A trigger is delivered as an `EnvelfoEvent(action="note_on")`.

`reset` selects which host events reset phase and activation age:

| Policy | Trigger event | Transport event | Explicit reset event |
| --- | --- | --- | --- |
| `free` | Ignore | Ignore | Reset |
| `trigger` (default) | Reset | Ignore | Reset |
| `transport` | Ignore | Reset | Reset |

A reset uses the definition's phase but retains the current rate. Transport
events denote explicit starts/discontinuities; they are not ordinary host block
boundaries. Stopping the transport stops advancement of its clock. A free
source that should keep running needs a continuously advancing host clock.
`control.TempoMap` supplies exact beat integration, pause and relocation
coordinates, and beat-quantization queries. This does not add musical-time
placement to `Composition`. A `position_driver = "transport"` LFO requires a
beat clock, transport reset, and no onset delay or fade.
With no `stopped_rate_hz`, a transport-position LFO continues to observe song
phase while stopped. The optional exact nonnegative rate selects a separate
voice-local phase while stopped. It applies to voice LFOs with a
fixed positive beat rate, transport reset, and no markers, delay, or fade.
The waveform uses the authored center and depth in both transport states.
While playing, phase is the authored phase plus the song beat multiplied by
the beat rate. While stopped, phase is the authored phase plus
`stopped_rate_hz` multiplied by the duration spent stopped since that voice
began. Both phases wrap modulo one. Seeks change the next running phase and
leave the stopped duration intact. An explicit zero stopped rate holds the
authored phase during stopped intervals. Hosts need the immutable tempo map
and the voice's absolute activation time to evaluate or restore this profile.
The ordinary scalar and block interfaces that take a single clock coordinate
must reject the stopped-rate profile.

Absolute song-grid alignment is obtained by starting at the designated origin
and replaying its rate/reset events, not by resetting at the requested seek
position. Scope and reset policy are independent: joining a shared instrument
source is not itself a trigger event to that source.

`delay` and `fade_in` are nonnegative durations, default zero, measured from
activation or the latest applicable reset. Phase advances during both. The
observation is an `EnvelfoValue(value, weight, status)`; exact phase remains in
the playback position. With the default center zero and depth one, value is bipolar;
weight is zero before delay, ramps linearly from zero to one during fade-in,
then is one. A zero fade makes activation immediate at the delay endpoint.
Rate changes do not restart delay or fade. A separate envelope can describe
fade-out when an instrument route combines their controls; this LFO model
does not add a second LFO stop/tail state machine.

## Mapping and combination contract

The native [Rust modulation library](rust-modulation.md) implements the shared
route definitions and scalar mapping/combination contract. Python portable
validation uses `context={'portable': True}` for the same unit subset, identifier
repertoire, finite scalar rules and preparation limits. Ordinary Python
authoring keeps broader Pint facilities. Binding validation reports unresolved
generator/processor references explicitly; this is not a new generator runtime
or an enge integration.

The generators output dimensionless values. Instrument/processor routes must
name their source instance, structured target `{name, parameter}`, mapping,
operation, and target domain. The embedded `ufor.modulation.Modulation`
collection now implements [typed routes](instrument-format.md#modulation-routes)
for the later instrument/processor bodies. Reusable timeline automation reaches
an arrangement through its own typed control clip. The composition contract is:

1. Resolve one base value, including authored replacement automation.
2. Map each source value to an additive amount in the target's units or a
   dimensionless multiplier. No implicit cents/Hz/dB conversion is allowed.
3. Apply source activation weight w **after** mapping: an additive amount a
   becomes `w*a`; a multiplier m becomes `1+w*(m-1)`.
4. Compute `(base + sum(additive amounts)) * product(multipliers)`.
5. Check the target's declared domain. Reject an out-of-domain result; clipping
   requires a separately explicit operation, not a hidden host default.

Thus an inactive LFO contributes zero to addition and one to multiplication,
even if its mapping assigns a non-neutral amount to waveform value zero.
For example, a multiplier mapped to 0.2 at weight 0.5 contributes 0.6, not 0.1.
With base 10, additive amounts 2 and -1, and multipliers 0.5 and 2, the result
is 11. Hosts reduce routes in stable source/route-ID order for predictable
floating-point behavior. List ordering never selects a winning modulation.
Only one replacement-automation producer is allowed per parameter; mixing
several requires an explicit upstream operation. Feedback and live modulation
of envelope segment definitions are outside this profile.

## Seeking and conformance

Seek by replaying events from the instance origin, optionally starting with
a saved state bound to that exact definition and input history. Querying before
the state's last event is an error; the reference does not guess the previous
rate, gate, or phase. An observation in the future does not advance the stored
state. Calls inserted at different block boundaries therefore cannot alter
later observations. Independent instances and state JSON round trips are
covered by the tests.

The portable cases give complete definitions, ordered events, and named
post-event observations. Rational positions/phases, event
ordering, and status compare exactly. Floating control values use absolute
tolerance 1e-12, including transcendental curves and sine. No WAV data or
48 kHz audio buffers are generated. Valid cases round-trip through TOML; invalid
scores include negative durations/rates, invalid polarity/phase/duty, and
invalid loops and random ranges.

## Runtime boundary

Envelope playback also supports loops, ping-pong traversal, named boundaries,
finite repeats, and indefinite segments advanced explicitly. Stages define
event-driven transitions between child generators. Patch composes signal nodes
and bounded event connections; see [control choices](control-guide.md).

These definitions do not imply that every host supports every generator or
assigns it an amplitude-lifetime role. Hosts validate their supported subset
before output. The [instrument format](instrument-format.md) uses the same
definitions and route evaluator, and pure lifecycle preparation remains separate
from audio rendering. See [capabilities](capabilities.md).
