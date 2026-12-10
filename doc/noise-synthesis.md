# Noise synthesis

`NoiseVoice` shares synth mapping, lifecycle, envelope, processing, and channels.
Its required `noise` field accepts `"white"`, `"pink"`, and `"brown"` and
selects the source algorithm below. Set mapping `pitch_tracking: false`.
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

## Stream progression and snapshots

The next sample index is an integer in `[0, 2**64]`. The value `2**64` is
the exhausted sentinel. A positive render that would cross exhaustion fails
before state is changed. Each active frame advances the index once, including
muted frames and release tails. Zero frames and ended voices advance no state.
Block size, rendering order between voices, and parameter changes do not alter
the stream. The formulas specify the source level before authored processing.

Snapshots retain key and index exactly, plus the brown accumulator when
applicable and the host's envelope, filter, control, and lifecycle state.
The [shared color vectors](../conformance/colored-noise-v1.json) check the
source declarations, exact pink sample bits, and brown samples and continuation
at 48 and 96 kHz. The white source uses its existing vectors. Python and Rust
expose scalar references in their `noise` modules. Buffer rendering and DSP
backend identity belong to the host.
