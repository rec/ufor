# Musical definitions

Ufor owns pitch and scale semantics and oscillator parameters. Tuney owns its
editable configuration, Scala collection browser, units/UI annotations, broader
expression authoring, and existing NumPy audio implementation. reccy supplies
Python's Pint-backed [unit parsing](units.md); the native Rust tuning library
implements the approved shared subset. Ufor has no NumPy, device, GUI, or plugin dependency.

## Pitch expressions

Frequency and ratio values are strings, preserving human notation such as
`5/4`, `2/3`, `440/3`, and `2^(1/12)` through JSON and TOML round trips.
The portable grammar is:

```text
expression = division
 division  = signed { "/" signed }
 signed    = ( "+" | "-" ) signed | power
 power     = atom [ "^" signed ]
 atom      = number | "(" expression ")"
```

Numbers are decimal integers, decimals, or scientific notation. Whitespace is
allowed between tokens. Division associates left; exponentiation associates
right and binds more tightly than a leading sign. Thus `8/4/2 = 1`,
`2^3^2 = 512`, and `-2^2 = -4`. Integer powers and division preserve rational
values; nonintegral powers may require floating-point evaluation. Stored pitch
values must evaluate to positive finite real numbers. No function calls,
names, addition, multiplication, modulo, or Python `**` operator are accepted.
Tuney's broader authoring evaluator compiles its results into portable values.
Both implementations limit expressions to 4096 characters and 64 syntax levels,
scientific exponent magnitude to 4096, and power magnitude to 1024. The Rust
portable contract uses checked signed 64-bit rational components and finite
64-bit floats, rejecting overflow in literals and intermediate calculations.
Python implements the same grammar and checked numeric rules, without Python AST
lexical restrictions. Leading zeroes and token whitespace, including newlines,
are accepted. See [Rust coverage and usage](rust.md) for preparation limits and
unit syntax, and [validation boundaries](validation.md) for portable Python input.

In Ufor expressions `100.0` means one hundred. Only the Scala importer
interprets a decimal-point pitch entry as cents.

## Tuning sources

The fields in `body.source` select the source. Omit `kind` inside that table.
For an absolute pitch at note 69 use this score.

```toml
format = "recs"
version = 4
kind = "tuning"
name = "absolute"
title = "Concert A"
[body.source]
first_note = 69
frequencies = ["440"]
```

For two degrees relative to the root use this score.

```toml
format = "recs"
version = 4
kind = "tuning"
name = "relative"
title = "Unison and fifth"
[body.source]
ratios = ["1", "3/2"]
```

| Source field | Meaning | Domain |
| --- | --- | --- |
| `frequencies` | Entries are absolute Hz, starting at `first_note` | Finite; both ends reject out-of-range access |
| `ratios` | Entries are ratios relative to the reference pitch | Finite unless `repeat_ratio` is specified |
| `intervals` | Each entry is an adjacent frequency ratio | Finite or repeating, controlled by `repeat` |
| `notes_per_octave` (or an empty table) | Equal divisions of `octave_ratio` | All integer degrees |

For repeating reference ratios, with N values, write degree = qN + r using
floor division and 0 <= r < N. The ratio is `repeat_ratio^q * ratios[r]`.
The entries include the reference degree; the repeat multiplier is separate.
There is no requirement for ratios to ascend.

For adjacent intervals, degree zero is unison. Degree d accumulates the first
d intervals. A repeating pattern's multiplier is the product of its entries.
One `2^(1/12)` interval represents twelve-tone equal temperament with a step
period of one; twelve steps multiply frequency by two. A finite list of N
intervals describes N+1 degrees. Negative degrees require repetition.

`Tuning.root_note` anchors relative degrees; `root_frequency` is Hz and may be a
fractional expression or unit string such as `440Hz`. Unit strings normalize
to canonical Hz expressions. `detune_cents` is cents, multiplying by `2^(detune_cents/1200)`.
Absolute frequency tables use their own note indexes and ignore the root
anchor; detune_cents still applies. Instrument range wrapping is host policy and is
never a property of the portable frequency table.

`Computed.denominator_limit` is a maximum rational denominator, matching Tuney's actual
`Fraction.limit_denominator` behavior. It is not a prime-limit JI selector.

## Scales and interchange

`Scale` preserves Tuney's alphabet, root/begin/end, interval selection, note
filter, accidentals, and offset. Its intervals are counts of tuning degrees,
not frequency ratios. Naming a note and determining its frequency are separate
operations. The shared implementation covers negative notes and half accidentals.

Scala imports insert degree-zero unison, retain integer ratios, convert cents
to `2^(cents/1200)`, and put the final Scala pitch in `repeat_ratio`. Export
requires a repeating table beginning at unison. Keep the name and description
on single lines. The description defaults to `Untitled` when empty. Otherwise
omit surrounding whitespace and avoid an initial `!`, which starts a comment. Fractions remain fractions;
non-rational powers are written as cents with twelve decimal places. Text
encoding and file access belong to the host. Scala keyboard mapping (.kbm)
is not implemented in this extraction.

MTS per-key mappings correspond to finite frequency tables, usually indexed
0..127. No implicit period is inferred. MTS no-change sentinels are protocol
operations, not zero-Hz pitches; a host applies updates before constructing the
resolved table. Tuney retains its existing MIDI byte encoding and delivery.
Ufor does not yet provide an MTS byte decoder or sparse update score.

## Oscillator contract

`Oscillator` carries `waveform` (sine, square, triangle, parabolic), `duty_cycle` in [0,1],
`key_scale_note`, and `key_scale_db_per_12_steps` in dB per twelve note steps. Gain is
`10^(key_scale_db_per_12_steps*(note-key_scale_note)/240)`. The twelve-step gain unit is an
existing Tuney convention, independent of tuning period.

For phase p in [0,1), the portable waveform equations are:

- sine: sin(2*pi*p), independent of duty cycle;
- square: +1 when p < duty, otherwise -1;
- triangle: 2*p/duty-1 when p < duty, otherwise
  (1+duty-2*p)/(1-duty). At duty=0 only the falling branch applies; at duty=1
  only the rising branch applies. Duty=0.5 is a symmetric triangle.
- parabolic: -4*x*(1-abs(x)) for x = 2*p-1, independent of duty cycle.

Tuney samples positions start through start+length, excluding the endpoint,
with phase position/period. Its implementation is not band-limited. These are
recorded existing equations, not a mandate to freeze this implementation for
future engines. Ufor contains no waveform buffer generation, sampler engine,
or new audio renderer. Tuney's existing implementation remains in Tuney.
The [modulation profile](modulation-format.md) now defines exact control-phase
accumulation, reset/rate events, and scalar shape observations using these
equations. Synth lifecycle preparation is implemented in `ufor.synth_trace`;
audio generation remains an engine responsibility.

## Synth instruments

`SynthInstrumentScore` is the definition-only sibling of the sample instrument
score. Its body has declared controls, sustain, articulations, voice policy, and
one or more mapped voice templates. A `SynthVoice` template has an `Oscillator`, a
complete voice envelope and other shared sound settings, explicit mono-to-output
channel routes, and the same trigger/choke/articulation eligibility vocabulary as
sample slots. `FMVoice` instead carries a graph of operators, and `NoiseVoice`
carries a white, pink or brown noise source. See [FM](fm-synthesis.md) and
[noise](noise-synthesis.md).
`YamahaDX7Voice`, `YamahaTX81ZVoice` and `YamahaWT11Voice` retain dedicated Yamaha patch data and
envelope semantics; see [Yamaha templates](sample-performance.md#yamaha-synth-voice-templates).
The synth score has no assets, slices, sample loops, sample traversal,
processor graph, buffer API, or host MIDI binding.

The score has exactly one native performance input and one audio output. It
validates definitions and scalar control domains only; it does not render audio.
Composition can connect native event sequences to this performance input and
produce deliveries in its native clock. Public synth parameter exports are
currently rejected: the format has no defined address for selecting a parameter
from one of several voice templates.
`conformance/synth-instrument.json` is the portable oscillator-profile score.
Both instrument kinds have pure lifecycle preparers; neither provides a
resumable audio-engine snapshot or an offline audio renderer in Ufor.
`ufor.instrument_trace` defines that common action, retirement, trigger, active
voice, and snapshot vocabulary; the sample and synth trace modules add only their
resolved source details.

[Instrument control evolution](control-evolution.md) specifies trigger-context
initialization, scalar smoothing, and pitch composition for both engines. Synth
prepared pitch includes the template Hz offset but not processing tuning; apply
the final routed cents value once through `ufor.synth.frequency`.

## Portable scores and conformance

The common codec accepts `tuning`, `scale`, `oscillator`, `envelfo`, and
`synth_instrument` score kinds in addition to recording, sequence, arrangement,
and sample instruments. Each has a `body` containing its definition. An Envelfo
body is tagged `lfo`, `envelope`, `stages`, `sample_hold`, or `patch`; `envelope`
and `lfo` are not root score kinds. The common header remains
`format = "recs"` and `version = 4`.

`schema/scores.json` is generated by `ufor.codec.score_schema`.
`conformance/pitch.json` supplies exact rational and approximate numeric cases
for implementations in other languages. The Python tests consume those cases.
Definitions alone do not guarantee audio identity between implementations.

## Editing and validation

Collection fields remain editable lists. Derived tuning ratios, frequencies and
scale spellings are calculated from the current values rather than cached.
`score_toml` validates the complete current definition before serialization;
loading a score also validates it. A Python frequency or ratio table lookup
evaluates only the selected entry and any repeat multiplier. After editing a
list, validate the table to catch errors in entries you haven't played.

Scale intervals must be non-negative integers, integer text, or exact whole
semitone quantities such as `100 cents`. Booleans and
floating-point values, including integral floats, are rejected. The interval pattern cycles over the
selected note names; the period is the sum of those expanded intervals. Unknown
fields are rejected. Unrecognized text in the note filter is ignored during
selection. Expansion allows 10,000 positions and 16,777,216 spelling characters.
A scale with no playable positions can be edited but cannot resolve a note.

Oscillators and LFOs share `Waveform` and `oscillator.shape_value` for scalar
waveform observations. Oscillators use `waveform`; LFOs use `shape`. Duty cycle
is stored as an exact fraction, including strings such as `"1/3"`. Oscillator
numeric input is interpreted by its decimal spelling; LFO rational fields reject
floating-point input. Their default waveforms remain distinct.
