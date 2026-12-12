# Noise synthesis

`NoiseVoice` shares synth mapping, lifecycle, envelope, processing, and channels.
Its required `noise` field selects a source. Use a string for a fixed source
or an object for one with settings. Set mapping `pitch_tracking: false`.
Reference pitch is optional and unused. Keys still select notes and modulation
sources. Frequency offsets,
processing tuning, and tuning modulation are rejected. Event pitch does not
alter the noise stream. Amplitude and filter cutoff/Q use the existing targets.

The mono source passes through amplitude and ordered filters in the declared
`processing.filter_order`, then channel routes. Minimum hold, sustain, release, stop,
and completion follow oscillator lifecycle semantics; completion discards filter
state. Zero gain does not pause generation.

## noise-v1 stream contract

The sole performance seed is the unsigned 64-bit `synth_trace.prepare` seed.
Each noise `VoiceStart` carries an unsigned 64-bit `noise_key`, required only for
noise starts. Derive it as the first eight SHA-256 digest bytes, interpreted
big-endian, of these concatenated bytes:

1. ASCII `ufor-noise-v1` followed by a zero byte.
2. The seed as exactly eight unsigned big-endian bytes.
3. The canonical voice ID encoded as UTF-8, without a terminator.

`ufor.noise.stream_key` implements this portable derivation. Voice identity is
assigned by the existing ordered lifecycle preparer. Other source actions omit
the noise key. Passing just prepared actions retains all source randomness.
This is reproducible decorrelation, not a guarantee that 64-bit keys never collide.

## White noise

Use the fixed-increment [SplitMix64 algorithm](https://prng.di.unimi.it/splitmix64.c)
with random access by zero-based voice sample index `n` and resolved key `k`.
All arithmetic below is unsigned 64-bit with wrapping multiplication/addition;
shifts are logical:

```text
z = k + (n + 1) * 0x9e3779b97f4a7c15
z = (z XOR (z >> 30)) * 0xbf58476d1ce4e5b9
z = (z XOR (z >> 27)) * 0x94d049bb133111eb
word = z XOR (z >> 31)
x[n] = 2 * (float64(word >> 11) / 2**53) - 1
```

The mapping produces values in `[-1, 1)` exactly representable as float64. For
key zero, the first four words in hexadecimal are `e220a8397b1dcdaf`,
`6e789e6aa1b965f4`, `06c45d188009454f`, and `f88bb8a8724c81ec`.
The language-neutral vectors in `conformance/noise-v1.json` include additional
keys, high indices, stream derivation, and scalar values.

## Pink noise

Use the sixteen-layer octave-spaced profile below. In this formula, `word(k, n)`
is the unsigned SplitMix64 word defined above, and `~k` flips all 64 bits.
Layer zero updates every sample, and layer fifteen updates every 32,768 samples.
Each layer has a distinct derived key. Evaluate the signed integer sum before
converting to binary64 and scaling by the exact power of two.

```text
layer_key[i] = word(~k, i), for i in 0..15 inclusive
total = sum((word(layer_key[i], n >> i) >> 11) - 2**52 for i in 0..15 inclusive)
pink[n] = float64(total) / 2**56
```

The average approximates 1/f power over the octave bands and stays in
`[-1, 1)`. The key and index determine any sample directly. The profile uses
sample counts for its layer periods, so the frequency bands scale with the
sample rate.

## Brown noise

Integrate the white **sample** from the same key and index. Use the positive,
finite sample rate in Hz for the lifetime of the voice. The coefficient sets a
low-frequency corner near 10 Hz at normal audio sample rates.

```text
weight = 64 / (64 + sample_rate_hz)
brown[-1] = 0
brown[n] = (1 - weight) * brown[n - 1] + weight * white[n]
```

Evaluate the coefficient and recurrence in binary64, using separate
multiplications and addition. Each output is a weighted average in `[-1, 1]`.
Authored gain controls level. Restart from zero for a fresh voice. To resume,
restore the exact previous sample together with the key and next sample index
and prepare at the same sample rate.

## Other fixed sources

* `"blue"` and `"violet"` take half the first difference of pink and white
  respectively, using index 2⁶⁴ − 1 before onset. Power rises by roughly
  3 and 6 dB per octave respectively below the top octave.
* `"binary"` returns +1 for a set high bit of the white word and −1 otherwise.
* `"gaussian"` uses the Box–Muller transform with standard deviation 0.25.
  Samples can exceed unity. For white samples x and y from keys k and ~k,
  the result is `sqrt(-2 log((1-x)/2)) cos(π y) / 4`.

## Configurable sources

Each example is the value of the voice's `noise` field. Rates are positive
and in Hz. A listed modulation target uses name `noise`, the field name as
its parameter and the authored value as its default.

| Example | Sound and settings | Modulation target |
|---|---|---|
| `{"kind":"colored","slope_db_per_octave":-2}` | Continuous spectral slope from −6 to +6 dB per octave. Zero gives white. | `slope_db_per_octave` (db) |
| `{"kind":"dust","density_hz":30}` | Random bipolar impulses at the given average density | `density_hz` (hz) |
| `{"kind":"velvet","density_hz":2000}` | One randomly placed ±1 impulse per equal cell | |
| `{"kind":"stepped","rate_hz":100}` | Hold each random value until the next update | `rate_hz` (hz) |
| `{"kind":"interpolated","rate_hz":100}` | Join successive random values with straight lines | `rate_hz` (hz) |
| `{"kind":"lfsr","bits":7}` | Repeating binary sequence, 7, 15 or 23 bits | |
| `{"kind":"crackle","chaos":1.95}` | Nonlinear recurrence with chaos from 1 to 2 | |
| `{"kind":"band_limited","low_hz":300,"high_hz":3000}` | White noise with fourth-order Butterworth skirts. Both edges must be below Nyquist and in ascending order. | |
| `{"kind":"pitched","frequency_hz":220}` | A looping table of white samples, independent of note pitch | `frequency_hz` (hz) |

Impulse and update rates cannot exceed the sample rate R. Dust emits the
white sample when the top 53 bits of word(~k,n) divided by 2⁵³ fall below
density/R. Velvet rounds R/density to the nearest frame (ties up). In
cell j the offset is word(k,j) modulo cell size, and the sign comes from
the high bit of word(~k,j). Cells and pitched tables hold at most 2³² frames.

Stepped and interpolated sources start with white(k,0) and white(~k,0)
as endpoints. Advance phase by rate_hz after each sample. When it reaches R,
subtract R, move to the next endpoint and draw its successor at white(k,n+1)
with wrapping index. Interpolation uses phase/R. Pitched noise uses the
same phase rule with frequency_hz up to R/2. Linearly interpolate at
phase/R times the fixed table length, wrapping at its end. The table
starts at white(k,0) and its length is R divided by the authored frequency
rounded to the nearest frame (ties up).

LFSR starts at 1 + word(k,0) modulo (2ᵇⁱᵗˢ − 1), taking the remainder
before adding one. Emit +1 for an odd register and −1 otherwise. Shift
right and, if odd before shifting, XOR with 0x60, 0x6000 or 0x420000
respectively. Crackle starts at x[-2] = 0 and x[-1] = 0.3 + 0.25 white(k,0).
Compute x[n] = abs(chaos x[n−1] − x[n−2] − 0.05) and emit x[n] − x[n−1].

Variable colour cascades twelve one-pole shelves on white noise at R/2ⁱ
for i from 2 through 13. For input x, low-pass output l and gain
g = 10^(slope/20), each stage outputs (x + (g−1)(x−l))/max(1,g).
The band-limited source cascades high-pass then low-pass sections.
See the [Python scalar reference](../ufor/noise.py) and
[Rust scalar reference](../crates/ufor/src/noise.rs) for filter updates.

## Stream progression and snapshots

The next sample index is an integer in `[0, 2**64]`. The value `2**64` is
the exhausted sentinel. A positive render that would cross exhaustion fails
before state is changed. Each active frame advances the index once, including
muted frames and release tails. Zero frames and ended voices advance no state.
Block size, rendering order between voices, and parameter changes do not alter
the stream. The formulas specify the source level before authored processing.

Snapshots retain key and index exactly, plus source memory and the host's
envelope, filter, control, and lifecycle state. Source memory starts at zero.
It holds the brown accumulator, shelf or band filter states, step phase and
endpoints, pitched phase, LFSR register or crackle history as applicable.
The [shared color vectors](../conformance/colored-noise-v1.json) check the
source declarations, exact pink sample bits, and brown samples and continuation
at 48 and 96 kHz. The white source uses its existing vectors. Python and Rust
expose scalar references in their `noise` modules. Buffer rendering and DSP
backend identity belong to the host.
