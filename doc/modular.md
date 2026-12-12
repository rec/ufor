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
