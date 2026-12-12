# Portable live-effect graphs

## Move between scenes

Use one pedal to brighten a noise instrument while reducing its insert
gain. The [pedal example](../conformance/morphing.json) selects the
trigger control `color` and the `gain_db` parameter of an insert named
`trim`. Load it from the repository root.

```python
import json
from pathlib import Path

from ufor.morphing import Morph

examples = json.loads(Path('conformance/morphing.json').read_text())
pedal = Morph.model_validate(examples['pedal'])
assert pedal.values(0.5) == {'brightness': 0.5, 'level': -6.0}
```

Scene keys are target names. Each scene must supply exactly one value
for every selected target. Keep unselected settings under their usual
controls. Apply the brightness to each active trigger and the gain once
to the instrument, at the same audible frame. A new note starts at the
current position. The host checks the owner, control scopes, processor
parameters, units and competing assignments before playback.

Use `linear` for cents, dB and normalized controls. A target in Hz needs
positive values and the `log` rule. For mono pan, `equal_power` returns
a position from -1 to 1 for the host's equal-power panner. Use `mute`
on a separate gain ratio, with zero for silence and one for unity.

For an XY pad, add `y_control` and supply four scenes in the order
(0, 0), (1, 0), (0, 1), (1, 1). Call `values(x, y)` with both positions
in [0, 1]. Save the positions to replay the same gesture with new scenes.

## Playable resonant bodies

Use the [modal bank example](../conformance/modal-bank.json) to pass a live
input, sample attack or noise burst through a bank of resonators. The graph
processor has `kind="modal_bank"`, a name, a `bank` and an optional
`bypass_fade_frames` (default 64). Process each channel independently
with zero added latency. To give each note its own state, put the same bank
object in `processing.modal_bank` on a noise voice, sampler slot or slot group.
Apply it after amplitude and before output routing. Each new voice starts
silent. When excitation ends, continue with zero input until the tail falls
below `tail_threshold` (default 1e-12) or a hard stop. Flush state magnitudes
below `state_floor` (default 1e-30, positive and below the threshold).

Declare 1 to 64 modes, each with a positive `frequency_hz`, signed linear
`gain` and positive `decay_seconds` (time to decay by 60 dB). Sum the modes
without normalizing. Use the processor name for graph controls and
`modal_bank` for voice targets. Changes preserve ringing state.

- `transpose_cents` defaults to 0 and accepts −12,700 through 12,700 cents.
  Multiply all frequencies by `2^(transpose_cents / 1200)`. Silence modes at
  or above Nyquist. For key tracking, map key 69 to zero and add 100 cents
  per key. A noise voice keeps its own pitch tracking disabled.
- `damping` is a ratio from 0 to 1, default 0. Multiply each decay time by
  `100^(-damping)`. Bind a trigger-scoped control to damp one note with pressure.
- `mix` is the wet fraction from 0 to 1, default 1. Blend the dry excitation
  and wet sum linearly.

The example's `voice` contains the key and pressure routes. Assign its
`processing.modal_bank` from the graph processor's `bank` and declare a
unipolar `pressure` control on the instrument.

## Rectification, enhancement and octave division

Waveshaper additionally accepts `half_wave` (`max(x, 0)`) and `full_wave`
(`abs(x)`). Both retain the 4x/48-frame profile and the zero-preserving formula
`f(drive*x + bias) - f(bias)`. Their DC is intentional; a separate Highpass
can remove it.

`enhancer_graph` composes a 2 kHz Highpass, soft Waveshaper (drive 2, bias 0.25),
and 20 Hz Highpass. A Mixer adds this branch at amplitude 0.25 to unity dry.
Graph alignment delays dry by 48 frames. Gains are explicit; there is no
automatic normalization or hardware model.

`OctaveDivider` preserves channels independently. Initially silent and unarmed,
each detector arms at input <= -threshold and toggles polarity at the next
input >= threshold, then disarms. The first toggle produces positive output.
Output is a square wave multiplied by that channel's peak envelope, using the
same exponential attack/release law as Follower. Defaults are threshold 0.01,
attack 1 ms, release 50 ms, mix 1. All three detector/envelope controls and mix
accept ordinary ramps and scoped modulation; threshold stays strictly positive
and times nonnegative. No pitch estimation or chord/noise tracking is promised.
Envelope values below state_floor become zero and reset detector phase. Bypass
keeps processing warm. Input end supplies zeros and drains when all envelopes
are below tail_threshold; stop is immediate. Tail retirement clears detector
state. The processor has no added latency and needs constant state per channel.
Defaults for floors, tail thresholds and bypass fades match existing processors.

## Graph contract

### Transient shaper

`TransientShaper` uses the maximum absolute input sample across all named
channels to feed two existing peak-follower laws. Fast attack/release are
1 ms / 10 ms; slow attack/release are 10 ms / 100 ms. Both start at zero and
flush levels below 1e-30 to zero. Define
`contrast = (fast-slow) / max(fast, slow, 1e-12)` and apply
`gain_db = attack_gain_db*max(contrast,0) + sustain_gain_db*max(-contrast,0)`.
Multiply every input channel by `10^(gain_db/20)`. Attack/sustain controls each
range from -24 through +24 dB with neutral zero defaults; mix defaults to one.
Detector times and normalization floor are fixed for this profile. It shapes
rising and decaying sound; a steady level returns to unity gain. There is no
output ceiling, automatic normalization, extra gain smoother or look-ahead.

Attack gain, sustain gain and mix accept ramps and scoped controls. Bypass
uses the existing warm fade contract. There is zero intrinsic latency; ordinary
upstream compensation applies to its controls. Input end retires immediately
and clears both follower levels because those levels generate no audio tail.
Stop is immediate. Snapshots retain two nonnegative finite follower levels.

### Sample-peak limiter

`Limiter` links all named channels using their maximum absolute input sample.
Defaults are a -1 dBFS ceiling, 5 ms look-ahead, 50 ms release and mix 1.
Prepare `L = ceil(lookahead_seconds * sample_rate)` frames of latency, at least
one. Look-ahead is fixed at preparation; ceiling (at most 0 dBFS), nonnegative
release and mix accept ramps and scoped modulation. Other gain controls may
still raise the signal after this node.

At render frame t, use the greatest input peak over the inclusive window
[t-L, t]. Let C = 10^(ceiling_db/20) and target = min(1, C/window_peak), or 1
when the window is silent. Release gain toward unity using
`released = gain + (1-gain)*(1-exp(-1/(sample_rate*release_seconds)))`, or 1
for zero release. The next gain is min(target, released), so reduction is
instantaneous. Apply it to input frame t-L with one linked gain, clamping the
result to [-C, C] to contain floating-point rounding. Initialize gain to one
and history to zero. This profile limits digital samples, not reconstructed
intersample peaks. It does not claim transparent attack shaping.

Dry audio is also delayed by L; mix/bypass retain their ordinary laws and do
not promise a ceiling. Delay ceiling, release and mix/bypass controls by the
upstream latency plus L so authored changes align with output audio. Bypass
keeps the detector and history warm. After input end, feed zeros and output
the final L delayed frames, then retire; stop is immediate. Snapshots retain
input history, ring position, gain and remaining tail frames. Native storage
can derive a bounded sliding-maximum queue from that history during restore.

`ufor.audio_effects` defines fixed acyclic processor graphs for offline and live audio effects.
enge owns their numerical realization. A graph belongs to a voice, instrument,
master, or host attachment and has named audio inputs, processor nodes, explicit
connections, and one public output. These are embedded models, not a root score
kind accepted by the common codec. Hosts attach graphs to their owners explicitly.

Every processor has a stable local ID. Audio input ports are fixed by processor
type and are distinct from scalar modulation. Gain, waveshaper, resonant filter,
delay, and granulator processors have `input`; multiplication has equal-layout `carrier`
and `modulator` ports. Compression has `input` and `detector`, whose layouts may
differ. Connections may fan out, but a port has one source and
implicit mixing is forbidden. Preparation validates all references, layouts,
required ports, whole-program cycles, and reachability before establishing a
canonical topological order. A producer executes once per span even when its
output fans out.

Graph inputs name the stream presented by their owner. Exactly one has `main`
source. Host and instrument graphs may additionally reference declared host
streams or instrument pre-effect/post-effect outputs. A per-voice graph receives
only its own source stream; dynamic voices cannot name one another. Consumers
must expand all graph and stream references before checking cycles.

## Processor profile

Reverb maps mono or named stereo input to named stereo output. Other processors
preserve the primary input layout in this profile. Multiplication
requires identical carrier and modulator layouts and multiplies corresponding
samples. Wet/dry uses the designated dry input and linear interpolation:

```text
output = (1 - mix) * aligned_dry + mix * wet
```

Bypass ramps toward dry over `bypass_fade_frames` (default 64) while processing
and state advancement continue. Authored processor frame counts and effect
action positions and durations accept whole-frame quantities such as
`"64 frames"`.
Authored mix remains independent, so unbypass
returns to its current value. Tail retirement uses the graph's
`tail_retirement_fade_frames` (default 64). Filters and delays declare
`tail_threshold` (default `1e-12`) and `state_floor` (default `1e-30`, strictly
below the threshold). Only designated decaying state may be trimmed. These are
serialized settings, not fixed constants that a host may silently substitute.

`TapDelay` declares a positive `delay_seconds`, a prepared
`maximum_delay_seconds`, and feedback in [0, 1). `ModulatedDelay` adds
`base_delay_seconds`, `depth_seconds`, `rate_hz`, waveform, and optional per-channel
phase offsets. Its whole delay span must remain positive and within the prepared
maximum. Delay realizations use bounded linear-interpolated reads, with an
effective minimum of one output frame. Fixed taps use continuous retiming
crossfades over `retime_fade_frames` (default 64); already-retiring reads finish
on their existing deadlines, while a new destination takes the remaining gain.
Preparation reserves `retime_fade_frames + 1` read heads. Modulated reads move
continuously without that crossfade. Parameter actions
are checked against the prepared bounds; decoding or allocating a larger delay
buffer during processing is not part of this contract.

### Oversampled rectifier

`Rectifier` blends the signed signal and its absolute value at twice the
input sample rate. Each channel uses separate even and odd six-section
all-pass cascades. Downsampling exchanges the cascades and averages
their outputs. The two resampling stages contribute one pipeline frame
each. The graph treats this phase response as part of the effect and
does not compensate it on parallel paths.

`amount` is the blend inside the resampler. Zero retains the signed
signal through both filters, one gives full-wave rectification, and
one half gives half-wave rectification. `mix` combines the processed
output with the original input after downsampling.

### LoFi

`Lofi` applies two independently bypassable stages. `bit_reduction` and
`decimation` are percentages. Zero bypasses the respective stage.
Bit reduction rounds magnitude to the nearest multiple of
`1 / (0.75 * (101 - bit_reduction))`, with ties away from zero.
Decimation advances a wrapping clock by the sample period divided by
`0.0001313298 * (1.289079 ** (0.1384141 * decimation) - 1)`.
It takes a new sample when the accumulated phase exceeds one.

Each active stage feeds the average of its previous and current held
values and then its current value through the two-times all-pass
downsampler. Each downsampler contributes one pipeline frame. The
processor retains the clock and filter state across blocks.

### Auto-pan

`AutoPan` takes a named left/right stereo pair. Its two waveform views
start at phase zero and `phase_offset` cycles. The oscillator advances by
`frequency_hz / sample_rate` per frame, wraps at one cycle, and advances
through silence and bypass. Phase and phase advances use single precision.
A zero frequency holds both views at their initial phases.

The waveform choices are a signed triangle and parabola starting at
zero, four unipolar pulses with duty cycles of 75%, 50%, 25% and 12.5%,
and a signed rising ramp or falling saw. Each channel uses its own
input, scaled by `dry + wet * (1 ± displacement)`. The displacement
is half the difference between the left and right waveforms times
`depth`. The left channel subtracts it and the right channel adds it.
The stage adds no latency or tail. Snapshots preserve the clock.

### Peak follower limiter

`PeakFollowerLimiter` processes channels independently at twice the
render rate using the same all-pass resampler as the rectifier. Each
resampling stage contributes one frame of pipeline delay.
The detector follows instantaneous peaks with a 500 ms exponential
release and then applies a 0.8 ms smoothing pole. A detected peak
above unity requests its reciprocal gain. Lower peaks request unity
gain. A 0.4 ms smoothing pole approaches that target from an
initial gain of zero.

The detector and gain use single precision and advance during
silence. The smoothed response can overshoot unity on transients.
Only the resampler contributes an audio tail after input ends.
Snapshots preserve the detector, gain, and resampler history.

### Oversampled gate

`OversampledGate` uses independent detectors at twice the render rate
with the rectifier's all-pass resampler. The magnitude detector uses
the shorter of the attack and release time constants. Crossing above
the threshold requests unity gain. Crossing back to or below it starts
the hold, truncated to an integer number of oversampled frames.
After the hold, the gate requests zero gain. Gain follows the requested
level with separate attack and release time constants. A zero time is
an immediate step. All four settings default to zero.

Snapshots preserve the detector, hold, gain and resampler history.
Resampling contributes one pipeline frame on each side of the detector.

### Oversampled compressor

`OversampledCompressor` applies input gain after two-times all-pass
upsampling. An independent detector per channel smooths the absolute
driven signal. It selects the attack pole when the signal rises above
the current envelope and the release pole otherwise. The amount by
which the envelope exceeds the threshold in decibels is multiplied by
`1 / ratio - 1`. A separate pole with half the attack time smooths
that gain reduction in decibels. Its linear equivalent scales the
driven signal before downsampling. Both resampling stages contribute
one pipeline frame each.

The default ratio is one. Threshold, input gain and both times default
to zero. A zero time is an immediate step. Snapshots preserve each
channel's detector, decibel gain and resampler history.

For `OversampledGate` and `OversampledCompressor`, the default
`detector_link="independent"` keeps each channel's detector and gain
separate. The `callback_held_right` mode requires named left and right
channels and uses a shared gain. After input gain, capture the magnitude
of the right channel's second oversampled value at the start of each
callback. Add that held magnitude to the magnitude of the current left
oversampled value for each detector update. Apply the resulting gain to
both channels. Reproduction requires the same callback boundaries.

### Hysteresis distortion

`HysteresisDistortion` scales each channel by `input_gain` and applies a
one-pole low-pass filter before eight-times all-pass oversampling. The
normalized `tone` sets the cutoff on the logarithmic scale from MIDI
note 21 to note 129. The processor cascades one to four sigmoid stages.
In each stage, an input falling below -0.25 selects the lower output
offset, and an input rising above 0.25 clears it. The offset smooths over
10 ms. The sigmoid slope is `2 + 20 * depth`. Each stage removes DC at
40 Hz, and the final signal is downsampled and blended with the original
input using `mix`. Dry audio has no added latency.

The defaults are zero input gain and depth, brightest tone, one stage
and full processed output. The filter starts from zero memory, so a stage
can have a startup transient with zero input gain. Snapshots preserve
the tone filter, resamplers and each stage's hysteresis and DC history.

### Sympathetic strings

`SympatheticStrings` sums a named stereo pair at equal-power mono
gain and excites a bank of zero to 88 chromatic resonators starting at
MIDI note 24. Each resonance uses a 1 Hz input bandpass followed by a
quadrature oscillator. Feedback applies the per-sample factor
`exp(-6.91 / (0.05 * sample_rate))` to the real oscillator update.
The bank sums the real outputs at a gain of 0.001 per string.

The wet return is added equally to both dry channels. The defaults are
88 strings and zero wet gain. An active bank requires its excitation
bands below Nyquist. Snapshots preserve the input-filter and oscillator
state for every active string.

### Oversampled waveshaper

`Waveshaper` replaces `SoftClip` and its `soft_clip` discriminator, without an
alias. Its `curve` is `hard` (clamp to [-1, 1]), `soft` (tanh), or `fold`
(symmetric triangle folding). For `fold`, let r=(x+1) modulo 4 in [0,4);
then f(x)=1-abs(r-2). The curve is unchanged on [-1,1], reflects repeatedly
beyond those boundaries, and has period four and range [-1,1]. At each
oversample, apply `f(drive*x + bias) - f(bias)`. Positive drive and finite bias
are automatable. Subtracting the bias point preserves zero input at zero while
allowing asymmetric distortion. Apply `10 ** (output_gain_db / 20)` to the wet
output after downsampling; a non-finite represented gain is an error.

Upsample twice by two, apply the curve at four times the input rate, and
downsample twice by two. Each of the four FIRs uses the same 65-tap normalized
half-band coefficients. For tap `n` in 0..64, ideal response is 0.5 at n=32,
zero at other even n, and `sin(pi*(n-32)/2)/(pi*(n-32))` at odd n. Multiply by
the Blackman window `0.42 - 0.5*cos(2*pi*n/64) + 0.08*cos(4*pi*n/64)`, then
normalize the coefficient sum to one. An upsampler inserts a zero after each
sample and multiplies filtered output by two. A downsampler filters every
sample and retains even-indexed outputs. All clocks start at phase zero.

The resulting audio latency is exactly 48 input frames, independent of sample
rate. Delay the dry path by 48 frames too, including while bypassed. Retain four
65-frame histories, their write positions, and a 48-frame dry history per
channel. After its input ends, the processor drains for 96 frames, the finite
support of the FIR cascade. The fixed resource bounds and latency do not change
with curve, drive, bias, output gain, mix or bypass. FIR state stays warm while
bypassed. This mathematical profile does not claim analogue emulation.

`EffectGraph.latencies(sample_rate)` reports each processor's output latency.
The render rate is explicit because time-based look-ahead changes frame count.
Align all
incoming audio and end markers to the greatest upstream latency before running
each processor. Delay its resolved controls by that upstream latency too. For a
Waveshaper, additionally delay drive/bias by 24 frames to the nonlinear stage and
mix/bypass/output gain by 48 frames to the output stage. Resolve one control row
per input frame and hold drive/bias through its four oversamples. Initialize
control histories to authored values, with bypass enabled. Snapshots retain all
audio, control and end-marker compensation state.

### Shared-sweep phaser

`Phaser` retains its input layout and runs six identical first-order all-pass
stages. Its instantaneous frequency is
`center_hz * 2 ** (depth_cents * sweep / 1200)`. The nonnegative depth uses the
existing musical-cents unit, accepting values such as `"2 octaves"`; sweep is
in [-1, 1]. Center, depth, sweep, feedback and mix are automatable. Bind sweep
to a shared enveLFO or Patch output for motion; no additional LFO clock is
created inside the processor. The default sweep of zero is static.

At each frame, compute `g = tan(pi * frequency / sample_rate)` and
`a = (g-1)/(g+1)`. Evaluate the frequency in log2 space to avoid an overflowing
intermediate exponent. Resolved frequency must be positive and below Nyquist,
and the represented coefficient must satisfy -1 < a < 1; otherwise fail
explicitly. For each channel, start with
`x = input + feedback * previous_wet`. Set `b = sqrt((1-a)*(1+a))`.
Each of the six stages computes `y = a*x + b*memory`, then
`memory = b*x-a*memory`, using its old memory in both expressions, and passes y
to the next stage. This normalized lattice preserves the stage energy balance
even when a changes every frame. At fixed a, its transfer function is
`(a + z**-1)/(1 + a*z**-1)`.
Store the final y as previous_wet for the next input frame. Feedback is bounded
to [-0.95, 0.95] and always has a one-frame delay.

Mix follows the common linear dry/wet rule, default 0.5; bypass keeps all stage
and feedback state warm. Values below `state_floor` become zero in stage and
feedback memories. After input end, drain until every retained value is below
`tail_threshold`. State floor must be below that threshold. The profile adds
no algorithmic latency: its phase response and internal feedback delay are
intentional DSP behavior. Reserve six stage memories and one feedback value
per channel. Snapshots retain those values and the common controls, lifecycle
and upstream compensation state.

### Compressor and ducker

`Compressor` is a feed-forward, linked peak profile with no look-ahead or added
latency. The `input` port is the dry/output layout. `detector` may have any
nonempty declared layout; its peak at each frame is `max(abs(channel))`. Connect
the main signal to both ports for ordinary compression, or use an external
detector for ducking. It does not mix the detector into the output.

Let `x = 20*log10(peak) - threshold_db`, `r = ratio >= 1`, and `k = knee_db >= 0`.
For nonzero peaks the target gain reduction in decibels is:

```text
x <= -k/2:  0
x >=  k/2:  (1/r - 1) * x
otherwise: (1/r - 1) * (x + k/2)^2 / (2*k)
```

With `k == 0`, use zero below or at threshold and the above-threshold expression
above it. A zero detector peak targets zero reduction. Starting from zero
reduction, update `g = target + exp(-1/(sample_rate*time)) * (g - target)` before
rendering the frame. Use `attack_seconds` when the target is more negative than
the current gain and `release_seconds` otherwise. A zero time means an immediate
update. Times are one-pole time constants, not completion durations.

Multiply every input channel by `10^((g + makeup_db)/20)` before the common
wet/dry interpolation. Defaults are threshold -18 dB, ratio 4, knee 6 dB, attack
10 ms, release 100 ms, and makeup 0 dB. All six parameters are automatable and
can be shared-generator targets. Makeup is explicit; there is no automatic
normalization. Bypass continues advancing detection and reduction. The reduction
scalar is snapshot state. Ending the detector feeds silence and permits gain
recovery; ending the primary input ends this processor's output immediately.
It retains no audio and has no tail. The language-neutral graph and static-knee
examples are in `conformance/compressor.json`.

### Broadband de-esser composition

`deesser_graph(name, scope, input, maximum_block_frames, owner=None)` creates
two ordinary processors. `<name>-detector` is a single normalized two-pole
band-pass filter (`band`) centered at 6 kHz with Q 1. `<name>-compressor`
receives the original signal at its input and the filtered signal at its
detector. The detector never enters the audio output. Defaults are threshold
-24 dB, ratio 4, knee 6 dB, attack 1 ms, release 50 ms, makeup 0 dB and mix 1.
The greatest absolute detector-channel sample controls one gain across all
signal channels. The composition adds no latency and preserves named channels.

This is level-based broadband attenuation, not speech classification or
split-band processing. Strong non-vocal energy in the detector band also
reduces the whole signal. There is no separate maximum-reduction cap. Existing
parameter actions and modulation routes target `band-cutoff_hz` and `band-q`
on the detector and ordinary compressor parameters on the compressor. Cutoff
uses the existing sample-rate-dependent filter bounds without silent clamping.
Use compressor mix or warm bypass for the complete effect; bypassing only the
detector would instead feed the unfiltered signal to gain detection.

Input end silences the signal path immediately. Filter state may continue
draining internally; it cannot generate an output tail through the compressor.
Snapshots and errors use the constituent processors' existing contracts.
`conformance/de-esser.json` contains the default composition.

### Modulated plate reverb

`PlateReverb` takes and returns named `left` and `right` channels. It
uses the Dattorro tank with four decorrelating input diffusers per
channel, two cross-fed tank paths, and seven signed taps per output.
The first tank all-pass in each path uses a shared oscillator with
quadrature phases and dual delay taps. The damping filter sits in the
feedback path. Normalize density and decay to fractions below one.

The input, dry, and wet gains are independent. Dry starts at the same
frame as the input and rises from zero using the same per-sample
0.999 smoothing coefficient as the input and wet gains. The defaults
target unity dry gain and zero wet gain. The smoothed predelay uses an
integer tap capped at 65,536 frames. The configured predelay may be up to
10 seconds. Tone and damping are frequencies in hertz. The modulation
rate is 0.01 through 4 Hz and its depth is at most 10 ms. These are
preparation settings. The common `mix` and bypass remain live controls.

### Eight-line algorithmic reverb

`Reverb` is a fixed eight-line feedback delay network. Its input is either one
mono channel or named `left`/`right` stereo; its output is always `left`/`right`.
Mono dry audio maps to both outputs with gain `1/sqrt(2)` per channel. Stereo dry
passes through unchanged. The same mapped stereo signal feeds the wet network.
The profile adds no algorithmic latency: its predelay and network echoes are
intentional wet timing, while the dry path stays at its authored frame.

The controls are `predelay_seconds` (default zero), `decay_seconds` (default two),
`damping_hz` (default 6000), and the common `mix` (default 0.25). Predelay must stay
within `maximum_predelay_seconds` (default 0.25); that maximum may be zero.
Predelay uses linear fractional reads including zero-frame delay, with continuous
fixed-tap retiming over `retime_fade_frames` (default 64) and the same bounded
read-head weighting rule as `TapDelay`. Its prepared input history includes the
current frame and the older interpolation neighbor. The maximum, retiming length,
network geometry, tail threshold and state floor are fixed preparation settings.

The eight line lengths in seconds are 0.0297, 0.0371, 0.0411, 0.0437, 0.0531,
0.0617, 0.0713 and 0.0797. `reverb_delay_frames(sample_rate)` rounds these to the
nearest frame with ties to even, retaining at least one frame per line. Each
line is a scalar delay initialized to zero. At frame `n`, read all eight delayed
values `r[i]` before writing their replacements. Wet stereo output uses these
reads with coefficients:

```text
left[i]  = (-1)^(i mod 2) / sqrt(8)
right[i] = (-1)^popcount(i) / sqrt(8)
```

For the feedback path, update each one-pole damping memory before writing:

```text
a = exp(-2*pi*damping_hz/sample_rate)
d[i] = (1-a)*r[i] + a*d_previous[i]
h[i] = d[i] - sum(d)/4
g[i] = 10^(-3*line_frames[i]/(sample_rate*decay_seconds))
```

The Householder feedback matrix is `I - J/4`, where every entry of `J` is one.
Inject predelayed stereo `pL`, `pR` and write:

```text
input_left[i]  = (-1)^floor(i/4) / sqrt(8)
input_right[i] = (-1)^(floor(i/2) mod 2) / sqrt(8)
line_write[i] = input_left[i]*pL + input_right[i]*pR + g[i]*h[i]
```

The input columns and output rows are orthonormal. `decay_seconds` is the nominal
undamped T60; damping shortens high-frequency decay. Coefficients must be
representable with `0 <= a < 1` and `0 <= g[i] < 1`; unsupported floating-point
extremes fail explicitly. Apply the declared `state_floor` to decaying line and
damping state. Bypass keeps processing the wet network. An ended input feeds
silence; drain occurs when predelay history, line histories and damping memories
are all below `tail_threshold`. Stop ends the graph at its exact frame.
Snapshots retain those buffers, write positions, read-head fades and damping
memories. The mono graph and 48 kHz geometry are in `conformance/reverb.json`.

The granulator declares `maximum_duration_seconds`, the fixed output-grain
storage bound. It defaults to the larger of `duration_seconds` and
`history_seconds` and is serialized as a concrete value. The authored duration,
duration actions and the entire duration-modulation domain must remain positive
and at or below this maximum. Raise it explicitly for longer future grains.
Input history and output-grain storage are independent: slow playback can create
an output grain longer than its retained source span. Each native slot reserves
`max(2, round(maximum_duration_seconds * sample_rate))` frames, with ties to even.
The cap is fixed after preparation. Unavailable source footprints still skip
launches under the existing rule; the storage cap does not enlarge input history.

The initial granulator uses a periodic Hann window
`0.5 - 0.5*cos(2*pi*i/N)` for frame `i` of an `N`-frame grain. A grain requires at
least two frames. Duration, playback ratio, source position, and gain are latched
at launch. Gain is `1/sqrt(max(1, density_hz * duration_seconds))`. Before each
output sample the scheduler adds `density_hz/sample_rate` to phase; it launches
one grain and subtracts one when phase reaches one. Density may not exceed the
sample rate. Actions at that frame are applied before the scheduler step.

History uses absolute frame coordinates and linear interpolation. A launch is
skipped unless the complete interpolation footprint is in valid retained input.
Skipped launches still advance scheduler and random state. Jitter uses the
noise-v1 SplitMix64 stream with a processor-instance key. Freeze latches the
valid interval and replays it circularly. For `N` valid frames, let
`X = min(freeze_crossfade_frames, floor((N - 1) / 2))` and `P = N - X`. Map a
requested source position to `q` in `[0, P)` with modulo `P`. At an integer
offset `i < X`, the loop value is the linear blend from frozen frame `P + i` to
frozen frame `i` with weight `i / X`; at other offsets it is frozen frame `i`.
Linearly interpolate between adjacent loop values, wrapping the upper value from
`P` to zero. Thus a full history uses `freeze_crossfade_frames` (default 64), while a
startup freeze uses only available recorded frames and never exposes initialized
but unavailable storage. Implementors must retain samples used by active grains
across unfreeze without allocation.

## Actions and timing

Prepared parameter, bypass, freeze, input-end, and stop actions use absolute
integer frames and ordinals. `ActionBatch` contains every effect action produced
by one event at one frame; its ordinals strictly increase. Admission accepts or
rejects the entire batch. Parameter actions ramp linearly for their declared
frame duration. Actions apply before processing their frame. Processor parameters
are addressed by graph-local processor ID and parameter ID.

The live transport has fixed capacities for batches, actions per batch, and
actions per frame. Hosts publish ordered whole batches with scheduling lead;
offline rendering uses the same executor after admission. Late controls are
discarded and reported. A late lifecycle batch requires stream resynchronization.
Stop uses a separate bounded path. These transport rules do not relax offline
validation.

Each graph input ends independently. A node specifies which inputs govern its
lifetime and reports the exact first frame after its output. End markers and
controls receive the same latency compensation as audio. Temporary silence does
not end an instrument or master stream. Graphs cannot restart after output end
without reset.

Snapshots include processor state, input-end state, compensation buffers,
internally delayed actions, active grains, random state, and capacity reservations.
Unconsumed transport batches return to the caller before snapshot and are
resubmitted after restore. The graph/asset digest and capacities must match.

Granular position jitter uses the launch counter as a SplitMix64 input. Add the
golden-ratio increment, apply the standard two xor-shift/multiply mixes and final
xor shift with wrapping unsigned 64-bit arithmetic, then convert the upper 53
bits to `[0, 1)` and linearly map that value to `[-1, 1)`. The counter advances
for every scheduled launch, including launches skipped for unavailable history
or a full grain pool.

## One-pole highpass and DC removal

`Highpass` preserves its input layout, defaults to 20 Hz, and has unity gain at
Nyquist. It has zero initial state and zero algorithmic latency. Cutoff must
remain positive and strictly below Nyquist, including resolved automation.
There is no implicit clamp. `cutoff_hz` uses hertz and accepts generator routes.

Let `g = tan(pi*cutoff_hz/sample_rate)`, `a = (g-1)/(g+1)` and
`b = sqrt((1-a)*(1+a))`. For each channel and frame, use the old memory `s`:
`allpass = a*x+b*s`, `s_new = b*x-a*s`, `highpass = (x-allpass)/2`.
This normalized lattice retains an energy balance under cutoff modulation.
At fixed cutoff its response is `(1-a)/2*(1-z^-1)/(1+a*z^-1)`.
Retained state below `state_floor` becomes zero; after input end, drain until
all channel memories are below `tail_threshold`. Bypass keeps state warm.

## Always-applied channel routing

`ChannelMatrix` declares ordered `input_channels`, `output_channels`, and one
coefficient row per output channel. Every row has one coefficient per input.
The input layout must match its source exactly; channel names are unique within
each layout. Coefficients are finite linear gains. There is no implicit
normalization, clipping, wet/dry control, bypass or coefficient automation.
Parameter, bypass and freeze actions are rejected for routing matrices.

An output sample is the compensated sum of its coefficient/input products,
matching scalar `fsum` behavior under cancellation. Non-finite products or
unrepresentable sums fail explicitly. Storage is fixed by the authored matrix.
The routing is stateless, has zero added latency and ends with its input.

The Python preset functions produce ordinary `ChannelMatrix` definitions:
`polarity_matrix` negates each declared channel; `pan_matrix` maps named `mono`
to `left/right` using cosine/sine equal-power gains for pan in [-1, 1];
`balance_matrix` attenuates the opposite stereo side without boosting either
side; `width_matrix` scales side by width in [0, 2], leaving mid unchanged;
`mid_side_matrix` encodes or decodes with `(L+R)/sqrt(2)` and `(L-R)/sqrt(2)`.
Swap, unnormalized sum/difference and arbitrary channel mapping use explicit
coefficient rows, as illustrated in `conformance/channel-matrix.json`.

## Named mixers and crossfaders

`Mixer` declares its ordered input ports through `MixerInput` entries. Every
port has a unique name, a decibel gain, mute and solo selectors. All input
layouts must match exactly. No wet/dry or bypass control is added. Inputs are
summed with compensated accumulation, without normalization or clipping.

If any input is soloed, only soloed inputs are eligible. Mute still silences a
soloed input. Initial gate gains are the authored eligibility values, without
startup fades. Selector changes target eligible gates at one and others at
zero. A changed target starts a linear amplitude fade from the current gate
over `switch_fade_frames` (default 64). The request frame uses the old gain;
the target is reached after that many frames. Another changed target retimes
continuously from the current value; duplicate selectors do not restart a fade.

Parameter names are `<port>-gain_db`, `<port>-muted` and `<port>-solo`. Gains
accept ordinary ramps and generator routes. Selector actions use exactly zero
or one with zero `duration_frames`; the mixer supplies their internal fades.
Selectors are not continuous modulation targets. Ending an input makes it zero
without changing gain/mute/solo selection. The mixer ends only after every
aligned input ends; no implicit reweighting occurs.

`Crossfader` has named `first` and `second` ports with identical layouts and an
automatable position in [0, 1]. Its law is required explicitly. Linear weights
are `1-position, position`; equal-power weights are cosine/sine of
`pi*position/2`. Endpoint weights are exactly zero/one. Equal-power center
can boost correlated inputs. There is no additional wet/dry or bypass control,
normalization or clipping. It ends after both aligned inputs end.

Both profiles preserve input channels and add zero algorithmic latency. All
authored ports determine fixed prepared storage. Audio, controls and input-end
markers retain shared upstream latency compensation; stop is immediate.

## Audio-derived envelope followers

`Follower` is an analysis processor with one `input` audio port. It has no
audio output, wet/dry or bypass control. A dedicated binding
`{kind: "follower", name: "amplitude", processor: "level"}` exposes its
linear-amplitude observation to effect modulation. Follower bindings are
rejected in synth/sample modulation settings. A follower cannot feed an audio
port or be the graph's audio output. Every follower must contribute through a
control route to the graph output, directly or through other processors.

For each frame, peak is the maximum absolute input sample across channels.
Initially level is zero. Select `attack_seconds` when peak exceeds level,
otherwise `release_seconds`. Defaults are 0.01 and 0.1 seconds respectively;
both accept nonnegative ramps and modulation. With a zero duration, level
becomes peak immediately. Otherwise update
`level += (peak-level) * (1-exp(-1/(sample_rate*seconds)))`.
The newly updated level is available to downstream control routes in that
same frame. Retained level below `state_floor` (default 1e-30) becomes zero.
Input end supplies zero peak; release continues until level is below
`tail_threshold` (default 1e-12), then level becomes zero and analysis ends.
State floor must be strictly below tail threshold. Stop is immediate.

The source uses voice scope for one graph instance, with minimum zero and an
explicit authored maximum. Output is raw amplitude, without normalization or
clamping; it can exceed one. Observations beyond the authored source domain
fail under the ordinary modulation contract. Route mapping remains explicit.

Follower routes add directed processor dependencies. Self-dependencies and
combined audio/control cycles are rejected. Preparation orders each analysis
before its consumers. A consumer's arrival latency is the maximum of all its
audio and control-source latencies; earlier paths are delayed to match it.
Authored parameter actions and generator observations use that same arrival
time. Processor-specific internal control compensation still applies, such as
the oversampled Waveshaper's drive/bias and output-gain delays. Alignment and
follower level are retained in snapshots. End markers follow the aligned
dependencies, so a consumer ends only after its required paths have ended and
its own tail has drained. The conformance example is `conformance/follower.json`.

## Spectral blur

`SpectralBlur` uses the spectral freeze window and hop sizes, with an
intrinsic latency of 1,024 frames. Per channel, it takes the arithmetic
mean of the magnitudes in the most recent `time_hops` analysis windows,
including the current one. Startup supplies zero for earlier windows.
It then averages the time-smoothed magnitudes in each bin's
`frequency_radius_bins` neighborhood, with the neighborhood clipped to
the first and last FFT bins and divided by its actual size. The defaults
are four hops and two neighboring bins in each direction. Both settings
are fixed at preparation, with one to eight hops and zero to eight bins
of radius.

Use the phase of the current analysis bin when its magnitude exceeds
\(2^{-40}\) times that channel's peak analysis magnitude. For bins at or
below this floor, use the phase of their bin-center oscillators anchored
to absolute frame zero and sampled at the window start. This keeps phase
from depending on FFT roundoff in nearly empty bins. The
endpoints of the real transform keep only their real component.
The profile averages linear magnitudes and applies the ordinary overlap
normalization. A one-hop, zero-radius blur reconstructs the delayed input.

After input end, windows that still overlap input are analyzed with
zero padding. Feed a further `time_hops - 1` zero analysis windows through
the history and let all scheduled overlap audio finish. Warm bypass
keeps the history advancing and shares the transform's fixed dry latency.
Portable checkpoints preserve the input and overlap rings, magnitude
history, and frame positions needed to resume. See
`conformance/spectral-blur.json` for the shared declaration.

## Capturing a follower level

A follower with `sample_and_hold` enabled accepts the ordinary `CaptureAction`
and `CaptureReleaseAction`. A capture holds the level after analyzing the
aligned sample in the action frame. Release returns to the current measured
level. The underlying attack and release state runs throughout the hold.
When both actions occur at the same tick, the later ordinal determines which
level is emitted. Detector input end stops the analysis after its release
tail has decayed. A held output retains its captured level after that point
until released or captured again.

A `PitchTracker` uses the same follower binding and optional capture actions.
Its detector must be mono. Its prepared frequency range is positive and
ascending, and its confidence threshold is in [0, 1]. A confident
measurement is normalized linearly into [0, 1] over that range. The
unvoiced result is zero. It has no graph delay, audio output, mix, or
bypass. Its authored tracking settings are fixed at preparation.

## Restoration profiles

`ClickReducer` replaces an isolated center sample by the average of its
neighbours. In each channel, both differences from the center must exceed
the positive `threshold` in the same direction. The neighbours must
differ by at most one quarter of that threshold. Graph latency is one frame.
The first and last samples have no pair of neighbours and pass through.

`SpectralDenoiser` uses the 1,024-frame spectral transform and a hop of
256 frames. For each bin it subtracts `noise_magnitude` from the magnitude
normalized by the sum of the window, preserving phase. `minimum_gain`
limits the reduction in each bin. Both authored controls are in [0, 1].
The two profiles keep their repair settings fixed, support wet/dry mix
and warm bypass, and receive standard input-end actions.

## Spectral morph

`SpectralMorph` takes named `carrier` and `modulator` ports with identical
channel layouts. It uses the shared 1,024-frame sine window and 256-frame
hop, aligning both input paths at preparation. Output retains the carrier
layout and adds 1,024 frames of intrinsic latency. At each hop the current
`morph` ratio in [0, 1] interpolates the corresponding bin magnitudes.
The carrier supplies phase for bins with magnitude above 10⁻¹². The
modulator supplies phase for other bins when it has a nonzero magnitude.
Zero morph passes the carrier spectrum through intact.

`mix` and warm bypass use the delayed carrier for dry audio. Each input may
end independently. Missing input frames enter that input's analysis history
as zeros. The node retires when both analysis windows and the synthesis
overlap have drained. Snapshots retain the two input histories and the
pending synthesis overlap without storing FFT plans.

## Spectral delay

`SpectralDelay` uses the 1,024-frame window and 256-frame hop of the
other spectral effects. The bands partition bins from zero through
Nyquist. Each band's exclusive `upper_bin` starts the next band, with
513 as the final upper bound. Delay is fixed at zero to 64 analysis
hops. Feedback is fixed in [0, 0.95] and requires a positive delay.

A positive-delay bin emits the complex coefficient stored in its current
slot, then stores the current analysis coefficient plus feedback times
the emitted coefficient. Each channel has independent state. Complex
coefficients preserve phase in the delayed windows. A zero-delay band
passes the current coefficients. Coefficients with stored magnitude
below 1e-12 are cleared for a finite decay. Once input windows and
spectral histories finish, all scheduled overlap audio drains.

Dry and wet paths share the transform's intrinsic latency of 1,024 frames.
Musical delays within the spectrum are additional to that latency.
Ordinary mix and warm bypass retain the history. Checkpoint restore
retains complex histories and the input and overlap rings.
See `conformance/spectral-delay.json` for the shared declaration.

## Ring and amplitude modulation

`ring_modulator_graph` accepts separate named carrier and modulator inputs
with matching channel layouts. Each channel multiplies the two samples and
mixes that product with the carrier using the authored depth. Supply
`dc_cutoff_hz` to apply the existing one-pole highpass to the modulator
before multiplication. The carrier remains active when the modulator
input ends. Any prepared highpass tail still contributes to the product.

`sine_ring_graph` uses an elapsed, seconds-clock sine to interpolate
between inverted and direct copies of the input. With depth d, the gain
is `1 - d + d * sine`. The sine can run at audio rate and shares its phase
across the channels. For unipolar modulation, `tremolo_graph` uses
`1 - d/2 + d/2 * sine`. In both generated profiles the oscillator starts
at the authored phase and the graph adds zero intrinsic latency.

## Filter-bank vocoder

`vocoder_graph` takes distinct carrier and modulator inputs and explicit
band center frequencies. Each center gets matched bandpass stages for both
inputs. A linked follower measures the modulator band. Its linear amplitude
sets the gain of the matching carrier band, with unity at
`detector_full_scale`, then the mixer sums the carrier bands.

The output preserves the carrier layout. The modulator can have a different
declared layout. Prepare a detector range that covers the filtered peak;
the graph rejects observations beyond that range. The default profile uses
Q 4, 5 ms attack and 25 ms release, with zero intrinsic latency. Ended
modulator bands decay through their own filter and follower before becoming
silent. Carrier bands retain their own filter tail. All state belongs to the
ordinary graph processors and snapshot representation.

## Peaking and shelving equalizer

`Equalizer` runs an ordered chain of named bands using the same RBJ
coefficients as voice equalizers. A band has a peaking, low-shelf or
high-shelf response, frequency in Hz, gain in dB, and exactly one of
resonance or bandwidth in octaves. Channel layout is preserved and the
processor introduces no intrinsic latency. Mix and warm bypass use the
ordinary effect controls.

Each band accepts `<band>-frequency_hz`, `<band>-gain_db`, and the one
authored width parameter. These targets support actions and shared
modulation. Frequency and width must remain positive, and prepared
frequencies must remain strictly below Nyquist. The state floor and tail
threshold use the same policy as the resonant filter profile. See
`conformance/equalizer.json` for the portable graph and commands.

A graphic equalizer uses peaking bands with preset centers and widths and
automates only their gains. A parametric equalizer can also automate frequency
and width. Shelf bands use the same gain controls and retain their declared
low- or high-shelf response.

For tilt, use two shelf bands at the same pivot frequency with the same
resonance, such as 1 kHz and Q of 0.707. Choose a tilt in dB and assign minus
half to the low shelf and plus half to the high shelf. The pivot stays at
unity in the steady-state response, while the asymptotic gains differ by the
requested tilt. Send the two gain actions at the same frame and with equal
ramp durations to keep their dB values complementary throughout a sweep.

## Zero-look-ahead gate and downward expander

`Gate` and `Expander` have explicit `input` and `detector` audio ports.
Their detector is the maximum absolute sample across detector channels. The
detector may use the program source or a separate sidechain, with any declared
channel width. One gain applies to all program channels; the program's named
layout is preserved. Both add zero algorithmic latency and use common mix,
warm bypass, upstream compensation and immediate-stop rules. Ending the
detector supplies silence without ending the program. Neither stores audio:
an ended, aligned program has no independent dynamics tail.

Defaults are threshold -40 dB, attack 0.001 seconds and release 0.05 seconds.
The gate additionally defaults to 6 dB hysteresis and 0.01 seconds hold. It
starts closed at zero gain. It opens at or above threshold. While open, it
counts consecutive frames strictly below threshold minus hysteresis. Hold is
`ceil(hold_seconds*sample_rate)` frames: that many low frames remain open,
then the next low frame closes it. Zero hold closes on the first low frame.
Returning to or above the closing threshold resets elapsed hold. The count
is compared against the current hold setting every frame, so shortening an
active hold can close the gate immediately; lengthening it extends the wait.
Reopening requires reaching the opening threshold. Target gain is one when
open and zero when closed.

The expander starts at unity gain and defaults to a 2:1 ratio. It has a hard
knee. With detector level `L` dB below threshold `T`, target gain is
`10**(((ratio-1)*(L-T))/20)`. At or above threshold it is one. Ratio one is
unity, including at silence; otherwise silence targets zero gain. Negative
infinite attenuation is permitted to underflow to zero. Gain never exceeds one.

Both smooth linear gain toward its target using attack when target gain is
higher and release otherwise: `gain += (target-gain)*(1-exp(-1/(rate*seconds)))`.
Zero time applies the target immediately. The updated gain multiplies that
frame's program audio. Threshold, attack/release, gate hysteresis/hold and
expander ratio accept actions and modulation. Hold counts use integer frames;
JSON/native snapshots retain gain, gate state and elapsed hold in addition
to shared graph state. The conformance example is `conformance/gate-expander.json`.

## Multitap authoring composition

`multitap_graph` accepts named `DelayTap` definitions and expands them into
ordinary `TapDelay`, `ChannelMatrix` and `Mixer` processors. Each tap declares a
positive delay and maximum delay, gain in dB (default -6), and static pan/balance
in [-1, 1] (default center). Tap names are unique and at least one is required.
The input is mono with any declared name, or named left/right stereo; output is
named left/right stereo. Mono uses equal-power panning, including a centered
dry path. Stereo uses attenuation-only balance and preserves centered dry.
Dry gain defaults to 0 dB. There is no implicit clipping or normalization.

For graph name `echo` and tap `first`, node IDs are `echo-tap-first` for the
delay and `echo-pan-first` for placement. `echo-dry` places the dry input;
`echo` is the mixer with ports `dry` and `tap-first` (and one such port per tap).
Delay retiming targets `echo-tap-first.delay_seconds`; gain targets
`echo.tap-first-gain_db`. Mixer mute/solo and gain ramps retain their ordinary
contracts. Placement is static. Each tap has zero feedback and independent
bounded delay/retiming storage. Musical delay adds no algorithmic latency, so
the dry path is not compensated to the echo time. The mixer ends after every
input tail has drained.

The emitted graph is the portable definition and can be extended with ordinary
modulation, actions or routing. It uses the standard scope/owner and prepared
block limits, without another DSP or snapshot type. The conformance authoring
example is `conformance/multitap.json`.

## Optional feedback damping

`TapDelay.damping_hz` defaults to `None`, selecting the existing undamped loop.
A positive frequency prepares one initially zero normalized all-pass memory per
input channel. It is a one-pole low-pass with unity DC gain and zero gain at
Nyquist: `g=tan(pi*cutoff/rate)`, `a=(g-1)/(g+1)`, `b=sqrt((1-a)*(1+a))`;
using old memory `s`, `allpass=a*x+b*s`, `s_next=b*x-a*s`,
`filtered=(x+allpass)/2`.

Each frame reads and mixes its existing delay heads, filters that delayed value,
multiplies the filtered value by feedback gain, and adds it to the new input
before writing history. The audible delayed read remains unfiltered, so later
repeats become progressively darker. Damping adds no algorithmic latency and
does not change interpolation or retiming. Bypass keeps the complete loop warm.

Prepared damping accepts positive cutoff actions and modulation. Cutoff must
remain strictly below Nyquist with a representable coefficient in (-1, 1);
renderers reject unsupported values without clamping. Disabled damping cannot
be enabled by an action: it requires preparing another definition. State below
`state_floor` becomes zero; after input end both delay history and damping
memories must fall below `tail_threshold` before retirement. Snapshots retain
damping memory and its enabled/disabled preparation identity. The conformance
example is `conformance/feedback-damping.json`.

## Failure and real-time boundary

Preparation and submission reject detectable errors outside processing. Native
processing performs no allocation, deallocation, Python calls, blocking locks,
file access, decoding, or logging. Fatal processing failure zeros the entire
caller block, records the first processor/frame in bounded status storage, and
latches the graph failed until reset. Successful blocks are partition-independent;
the discarded block after failure follows the host block boundary.

State trimming is not a complete defense against subnormal operands or results.
Native implementations must benchmark tiny inputs and long decays on each target
before choosing a scoped thread-local floating-point mode.

### Matrix feedback delay

`MatrixDelay` uses the same bounded fixed-delay settings and controls as
`TapDelay`, with one delay time shared by all channels. It preserves its input's
named channel layout. Its required static `feedback_matrix` is square and must
match that channel count. Rows are destinations and columns are sources; signed
finite coefficients are accepted unchanged, and each row's absolute sum must be
at most one. The separate `feedback` gain remains in `[0, 1)`.

For every frame, read all delayed channels, optionally low-pass them using the
shared damping profile, multiply that vector by the feedback matrix, then apply
`feedback` and add the current input before writing the history. The audible wet
read remains unfiltered. All channel writes use the same pre-write vector, so
cross-feedback has no channel-order dependency. For stereo, `[[0, 1], [1, 0]]`
swaps feedback channels and makes successive echoes alternate sides when the
initial input occupies one side. An identity matrix has TapDelay semantics.
Coefficients are static and have no automation target; delay time, damping,
feedback, mix and bypass retain their existing controls and tail rules.

`conformance/matrix-delay.json` provides a damped stereo ping-pong definition.

### Doubling, ensemble and ADT composition

`modulated_multitap_graph` takes authored `ModulatedTap` voices and returns an
ordinary effect graph using ModulatedDelay, ChannelMatrix and Mixer nodes. Each
voice holds an existing `ModulatedDelay` in `delay`, plus `gain_db` and `pan`.
The delay's name identifies the voice. All of its bounded timing, waveform,
per-channel phase, feedback, mix and tail settings remain explicit. The helper
uses the same mono equal-power pan, stereo attenuation-only balance, dry mapping,
layout restrictions and dry-gain convention as `multitap_graph`.

For graph `ensemble` and voice `one`, the delay node is `ensemble-tap-one`, its
placement node is `ensemble-pan-one`, and the mixer input is `tap-one`.
The mixer is named `ensemble`. Delay base/depth/rate/feedback and mixer gain,
mute/solo remain ordinary graph targets. Standard shared enveLFO bindings can
replace periodic motion by setting internal depth to zero and routing to the
voice's base delay; preparation still checks the declared delay span.

The authored voice count and each maximum delay fix storage. Initial phases
and rates are explicit and deterministic; this profile uses no random drift or
tape-transport clock. Snapshots and endings use existing processors only.
Musical delay adds no graph alignment latency. There is no gain normalization
or clipping. `conformance/modulated-multitap.json` gives named mono-input recipes:
two wet voices for doubling, four for ensemble, and one wet voice alongside the
dry signal for ADT. Their phases, rates and placement decorrelate the reads;
they are authored recipes rather than additional DSP processor kinds.

### Karplus-style resonant delay

`ResonantDelay` is an input-excited feedback resonator preserving each named
channel independently. It declares fixed `frequency_hz` and `damping_hz`, nominal
`decay_seconds` (default 1), ordinary mix/bypass and existing tail/state floors.
Frequency and damping have no action or modulation targets. Decay, mix and bypass
remain dynamic. At preparation, frequency must be positive and no greater than
one quarter of the output sample rate; damping must be positive and below
Nyquist, with representable filter coefficients.

For sample rate Fs and w=2*pi*frequency/Fs, the normalized one-pole low-pass has
phase lag phi=atan2(tan(w/2), tan(pi*damping/Fs)). Choose integer delay
N=floor((2*pi-phi)/w-0.5) and residual phase theta=2*pi-phi-N*w. The first-order
tuning all-pass A(z)=(a+z^-1)/(1+a*z^-1) uses
q=tan(theta/2)/tan(w/2), a=(1-q)/(1+q). Thus the open loop's phase lag at the
authored frequency is one full cycle, including damping. This defines the tuning
target; a short, strongly damped response need not have a spectral peak exactly
at that frequency. The quarter-rate bound keeps the residual delay around half
to one-and-a-half samples, away from zero-delay pole/zero cancellation.

Read the integer delay, apply the tuning all-pass for the audible wet signal,
low-pass that signal, multiply by g=exp(-3*ln(10)/(frequency*decay_seconds)), and
add the current input before writing history. Decay is nominal before damping;
damping can shorten audible decay further. There is no gain compensation or
saturation in the loop. Gains that round to one are rejected rather than clamped.
Very short representable decays may produce zero scalar feedback.

Authored fixed tuning determines history capacity; no retiming heads or internal
excitation generator are needed. Preparation rejects unrepresentable tuning,
capacity and decay coefficients, including declared decay modulation domains.
Snapshot replay retains history, write index and both normalized filter memories.
Input-end retirement checks the history and both memories against the tail
threshold. Wet/dry, warm bypass and callback failure/recovery follow the existing
profiles. Musical resonance delay adds no graph-alignment latency.

`conformance/resonant-delay.json` is the portable stereo example. The model follows
Smith's [fractional-delay discussion](https://www.dsprelated.com/freebooks/pasp/Delay_Line_Signal_Interpolation.html)
and [loop-filter phase compensation](https://www.dsprelated.com/freebooks/pasp/Loop_Filter_Identification.html).

### Matrix convolution

`Convolution` is always wet. It declares named `input_channels` and
`output_channels`, and one `ConvolutionKernel` per authored input/output pair.
Each kernel explicitly identifies an input channel, output channel, graph-local
asset ID and IR channel name. There is no inferred mono/stereo routing and no
internal mix, bypass, IR normalization or trimming. Existing matrices and
Mixer/Crossfader processors provide dry mapping and warm wet/dry switching.

`partition_frames` is a positive power of two, default 256. Uniform partitions
use a transform length twice that value, and declare exactly one partition of
algorithmic latency. Callback lengths need not match partitions. Existing graph
alignment applies that latency to parallel audio and dependent controls; it
composes with other processor latencies. Impulses are fixed at preparation;
changing an impulse requires a newly prepared graph.

Effect graphs now own local `timebases` and `assets` registries using the
existing Timebase and AudioAsset definitions. Kernel references must name declared
channels and finite, nonempty audio assets. Acquisition, provider execution,
decoding and any sample-rate conversion belong to callers. Effect preparation
accepts decoded arrays keyed by referenced asset ID, validates the declared
extent/channel layout and matching render rate, owns immutable data and
fingerprints decoded content for snapshot identity. No source is fetched or
loaded by the format model or callback.

The mathematical result is y[o,n]=sum(i,k) h[o,i,k]*x[i,n-k], delayed by one
partition. Missing input/output pairs contribute zero. All supplied FIR samples
retain their amplitudes and declared extent, including trailing zeros. After
input end, the complete FIR tail is drained; no amplitude-threshold truncation is
part of this finite profile. The longest referenced kernel determines the tail.
A kernel of length L with one partition B finishes at exclusive output frame
T+L+B-1 for an input ending at exclusive frame T.

Snapshots must retain partial input/output blocks, overlap, spectrum history and
partition clocks, and bind to the decoded IR content and fixed routing. The
native implementation uses shared RealFFT/RustFFT plans and caller-owned scratch
created during preparation. FFT numerical comparisons use an explicit tolerance
rather than promising bit-identical transforms across implementations.

`conformance/convolution.json` is a four-kernel stereo matrix. Its encoded-file
content identity is unspecified; it is a declaration for a caller-supplied fixture,
not an instruction to read a file or download an impulse.

### Tape/tube coloration compositions

`coloration_graph` creates three serial nodes: `{name}-dc` (20 Hz Highpass),
`{name}-drive` (4x soft Waveshaper), and `{name}-tone` (one two-pole lowpass
with Q=1/sqrt(2), filter name `low`). Profile `tape` uses bias zero and 8 kHz
cutoff; `tube` uses bias 0.25 and 12 kHz cutoff. Both default to drive 2 and
output gain 0 dB. These are mathematical coloration profiles, without hardware
equivalence, hysteresis, automatic level normalization or an additional clock.
The ordinary node controls, warm bypass, tails and snapshots apply. The graph
has 48 frames of latency and preserves input channel names. Existing filter
preparation rejects cutoff frequencies outside the render rate's usable range.

### Bitcrusher and integer sample hold

`Bitcrusher` preserves channels and adds no latency. It captures the first
input frame, hard-clips each channel to [-1,1], and quantizes at step
`2^(1-bits)`, rounding nearest with ties away from zero. Clamp the result to
[-1,1-step]. Thus one bit produces -1 or 0. Bits are integer 1..24, default 8.
There is no dither, oversampling or implicit gain normalization.

Hold the captured value for `hold_frames` output frames (integer 1..65536,
default 1). Bits and hold length are latched together at each capture; changing
them during a hold affects the next capture. Integer-control actions are
immediate requests and reject ramps. Their modulation domain is dimensionless
integer counts; generated values must be whole numbers in range on every frame.
`hold_frames` declarations/actions also accept authored frame units. Mix and
bypass retain ordinary ramps and warm processing. On input end, finish the
current hold without capturing a new frame, then emit zero and retire. Stop is
immediate. Snapshots retain the held channels and remaining frame count, bounded
by 65535 after a rendered frame. `conformance/bitcrusher.json` provides an example.
