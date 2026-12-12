# Modular instruments

Put a `modular` patch in a synth voice to play a separate copy on each
note. The patch has a list of `modules` and an `outputs` map with one
entry, `mono`. The usual amplitude envelope and channel routes follow
this output. A release lets the envelope finish. A stop or stolen voice
discards the patch immediately.

For example, set the voice's `modular` field to this patch.

```json
{
  "modules": [
    {"name":"key","kind":"note_pitch"},
    {"name":"tone","kind":"saw","frequency_hz":"key"},
    {"name":"sweep","kind":"sine","frequency_hz":5},
    {"name":"cut","kind":"affine","input":"sweep","scale":800,"offset":2000,"unit":"hz"},
    {"name":"filter","kind":"lowpass","input":"tone","cutoff_hz":"cut"}
  ],
  "outputs":{"mono":"filter"}
}
```

The cutoff moves between 1200 and 2800 Hz. A number supplies a constant
in the jack's unit. A name reads the single output of another module.
Use a sum to combine signals. Each module runs once per frame, even when
several inputs read it.

See the [shared examples](../conformance/modular.json) for a complete
synth score in `voice` and an independent processor in `stream`. Replace
the voice's `modular` value with `feedback` to hear a decaying impulse.
The first four mixer samples are 1, 0.5, 0.25 and 0.125.

## Continuous playback

A version 4 score of kind `modular` puts the same patch in `body`.
Declare mono input names in `inputs`, use one `audio_input` module per
desired `port`, and map output names to signal modules in `outputs`.
Both inputs and `controls` may be empty. Frame zero starts one instance.
Notes do not affect it. A host stop or the exclusive positive `end_frame`
ends it without a tail. Offline playback requires an end frame. Use the
host's sample rate for every jack.

## Sources and units

- `note_pitch` gives the voice's tuned pitch in Hz. `note_gate` stays
  high until the voice enters release, including through sustain.
  `note_on` is high only on the start frame. A new voice starts afresh.
- `control` reads a declared `control` by name, after current-frame
  events, with no added smoothing. Use `scope` of `part` (default) or
  `trigger`. Trigger values override part values, then the declaration
  default applies. `generator` reads the current scalar sample of a
  voice's existing enveLFO `binding`, including its selected Patch output,
  before route mapping. Controls and generators give dimensionless signals.
  Streams accept only part controls and have no voice sources.
- `noise` emits uFor `white_sample(envelfo_key XOR module_index, age)`.
  Use zero for the stream key. Age and declaration index start at zero.
- `sine` and `saw` read `frequency_hz` in [0, Nyquist). Sample phase
  before advancing it by frequency divided by sample rate, wrapping at
  one turn. Start at zero. The rising saw ranges from -1 to 1.
- `affine` maps a signal or gate to `offset + scale * input` with defaults
  zero and one. Choose output `unit` of `signal` (default), `gain`, `hz`
  or `cents`. Use `pitch` to multiply positive `base_hz` by
  `2 ** (cents / 1200)`, with zero cents by default.
- `sum` adds signals `a` and `b`. `product` multiplies signal `input`
  by signed `gain`. `lowpass` filters signal `input` at `cutoff_hz`
  strictly between zero and Nyquist, with Q equal to the square root
  of 0.5. Filter history starts at zero.

## Playing a resonator

Replace the voice's patch with this plucked string. The first frame
supplies the impulse. Moving the pick toward one end changes the balance
of harmonics. Try `position` at 0.5 and 0.1.

```json
{
  "modules": [
    {"name":"key","kind":"note_pitch"},
    {"name":"attack","kind":"note_on"},
    {"name":"string","kind":"waveguide","model":"pluck","frequency_hz":"key","drive":"attack","position":0.5}
  ],
  "outputs":{"mono":"string"}
}
```

All the following modules produce a signal. A `frequency_hz` jack
expects Hz above zero and below Nyquist unless specified otherwise.
Numbers in parentheses are defaults. Connect a signal to vary any
dimensionless jack. A field described as fixed stays constant throughout
playback. The [synthesis patch](../conformance/modular.json) shows how
to connect these sources to a voice's tuned pitch.

- `waveguide` sets the fixed `model` to `pluck`, `bow`, `reed`, `flute` or
  `brass`. Supply `frequency_hz` between 20 and one eighth of the output
  rate, inclusive. The output rate may be at most 768000 Hz. Use a gate
  or signal from −1 to 1 for `drive`. It supplies the pluck, bow velocity
  or breath. Set `pressure` (0.5), `position` (0.25), `damping` (0.5)
  and `stiffness` (0) between 0 and 1. Set `decay_seconds` (3) between
  0.01 and 60. For two coupled strings, pass their return through a
  one-frame delay before adding it to each drive.
- `modal_resonator` excites one damped mode with a gate or signal at
  `input`. Its positive `decay_seconds` gives the time to fall by 60 dB
  without further excitation. At or above Nyquist, clear the mode and
  emit silence. Combine modes with sums and scale them independently.
- `formant` passes the band of the `input` signal centred at
  `frequency_hz`. Set positive `bandwidth_hz` in Hz. The filter's Q is
  centre frequency divided by bandwidth.

## Oscillators

- `harmonic` reads `frequency_hz`, multiplies by a positive `ratio` (1)
  and applies `detune_cents` (0, ±12700) and random `drift_cents`
  (0, 0 to 12700). Both pitch offsets take cents. The fixed starting
  `phase` (0) is in turns from 0 to 1. Interpolate successive white noise
  values one second apart for drift. Fade the sine linearly from 90% of
  Nyquist to silence at Nyquist and keep advancing phase.
- `phase_distortion` maps the `breakpoint` (0.5, strictly between 0 and
  1) to half a turn. Join that point to the ends of the cycle with
  straight lines. Set `depth` (1) from 0 for unchanged phase to 1 for
  the full mapping. The `resonance` jack (1, range 1 to 16) blends
  adjacent integer harmonics of the resulting sine.
- `stochastic` starts with a triangle sampled at 2 to 64 equally spaced
  `points` (2). Set `amplitude_drift` and `time_drift` (both 0) between
  0 and 1 to vary heights and intervals at cycle boundaries. Keep the
  first height fixed. Limit heights to ±1 and intervals to 0.5 to 2
  times their original length. Rescale intervals to one period unless
  `free` is true. Set `gaussian` for Gaussian steps in place of uniform
  steps. Both flags default to false and are fixed along with `points`.
- `scanned` reads a vibrating ring at `frequency_hz`, allowing zero.
  Supply a fixed `shape` of 3 to 256 initial displacements from −1 to 1.
  A fixed `path` of 2 to 256 zero-based indices selects the circular
  reading order, otherwise visit every mass in order. Interpolate between
  positions. Update the ring at 200 Hz or the output rate if lower.
  Set `mass` (1) from 0.25 to 4, and `tension` and `damping` (both 0.1)
  from 0 to 1. Apply `input` (0, gate or signal) to the first mass.

## Embedded sounds

Store these fixed arrays in the patch. Each note has its own playback
position. Supply `frequency_hz` for the played pitch. For granular and
spectral playback also give the original pitch as a positive fixed
`reference_hz`.

- `wavetable` stores 1 to 256 equal-length `cycles` of 2 to 2048 samples
  each. Sweep `position` (0) from 0 to 1 to interpolate from the first
  cycle through the last.
- `granular` stores nonempty mono `samples` at the output rate. Set
  `position` and `freeze` (0) from 0 to 1. Set `duration_seconds` (0.1)
  from 0.001 to 2 and `density_hz` (20) from 0.1 to 1000 Hz, up to the
  output rate.
- `spectral` stores a positive integer `source_rate` in Hz and one or
  more `frames`. Use a 1024-sample sine window with a 256-sample hop.
  Each frame is a flat list of 513 triples in bin order from DC to
  Nyquist. Each triple contains nonnegative magnitude, nonnegative
  frequency in Hz measured from adjacent phases, and phase in radians.
  Sweep `position` (0) from 0 to 1 through the frames. A second nonempty
  bank `morph_frames` can have a different length. Use `morph` (0)
  from 0 to 1 to move from the first bank to the second. Set `tilt`
  (0) from −1 to 1 to scale bin k by `1 + tilt * (2*k/512 - 1)`.
  Set `phase_speed` (1) from 0 to 2 to scale the phase advance per hop.

## Timing

Apply events first. Read all `delay` outputs from the previous frame
(initially zero), then run ready modules in lowest declaration index
order. Commit all delay `input` signals together after evaluation.
Every feedback path must pass through a delay. A latch, filter or slew
does not break a cycle.

- `threshold` starts low. At or above `upper` it goes high, at or below
  `lower` it goes low, and between them it retains the previous gate.
  Gates are exactly zero or one. `and` and `or` read gates `a` and `b`.
  `not` inverts `gate`.
- `pulse` goes high on a rising `gate` for exactly `frames` frames,
  counting the edge frame. A new edge restarts it. `latch` initially
  samples its `input`, then captures the current input one frame after
  each rising `gate`. Start edge detection with a low previous gate.
- `clock` emits one-frame gates at frame floor(k × period_frames /
  subdivisions) for integers k starting at zero. The default is one
  subdivision. Leave at least one low frame between edges.
- `slew` starts at the first `input`, limiting subsequent increases to
  `rise` and decreases to `fall` signal units per second. `quantize`
  rounds `input` to the nearest positive `step` grid about `origin`
  (default zero), choosing the higher point at ties.

Require finite calculations throughout. For an invalid dynamic jack,
silence and report the affected instance before mixing. Do not clip a
cable or interrupt other voices. Preserve pending edges, phase, age,
history and delay samples across blocks and restores.
