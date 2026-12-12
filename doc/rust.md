# Rust implementation

The `ufor` crate in `crates/ufor` reads and writes all 18 version 4 score kinds
in JSON and TOML. It also provides checked pitch arithmetic, tuning and
generator definitions, modulation and target resolution, and portable
instrument preparation. Python and Rust use independent implementations with
shared conformance fixtures. Rust hosts can use the crate directly.

## Score coverage

These are the version 4 kinds in Python's `ScoreValue` union. The Rust
`codec::parse_score` and `codec::score_text` APIs cover the rows marked
JSON/TOML score. Preparation APIs accept the indicated body or resolved
declarations.

| Kind | Rust coverage |
| --- | --- |
| `tuning`, `scale`, `oscillator` | JSON/TOML score and standalone musical definitions |
| `envelfo` | JSON/TOML score, generator definitions, parameter materialization, and binding checks |
| `sequence` | JSON/TOML score, ordered event body, and sequence playback planning |
| `automation` | JSON/TOML score, control curves, and scalar evaluation |
| `synth_instrument` | JSON/TOML score and standalone body, including public ports, timebases, and oscillator, FM, noise and Yamaha voices |
| `instrument` | JSON/TOML sampler score, asset inventory, authored slot predicates and settings, selection, and traversal |
| `recording` | JSON/TOML recording score, native capture extents, gaps and discontinuities, and public stream exports |
| `performance_binding` | JSON/TOML score, MIDI channel assignments, and contextual preparation against supplied controls and resolved tunings |
| `preset` | JSON/TOML score and application to resolved sampler, EnveLFO, arrangement, and animation parameter contracts |
| `arrangement` | JSON/TOML score, local part and mixer graphs, public port contracts, and control clip placement |
| `fixture` | JSON/TOML score, fixture profiles, semantic cues, raw DMX captures, and offline patch validation |
| `slideshow` | JSON/TOML score, finite assets, slide and caption timelines, directory selection, and run observations |
| `arpeggiator` | JSON/TOML score, typed banks and ranks, exact rhythm declarations, pitch transforms, and grammar expansion |
| `broadcast` | JSON/TOML score, source and timing declarations, provisional sections, and as-aired observations |
| `binding` | JSON/TOML host-adapter score, numeric and enum parameter maps, and stream/control declarations |
| `animation` | JSON/TOML score, typed composition operations, RGB effects, envelope and LFO controls, and public light layout |

## Preparation and evaluation APIs

`envelope::frame_spans` prepares half-open render intervals for a resolved
envelope phase moving forward or backward. Boundaries remain rational until
they are assigned to frames. At an exact segment boundary, the segment that
starts there supplies the value in either direction. Negative coordinates
sample the value at zero, including any instantaneous jumps there. Later
spans override earlier spans, including terminal silence when requested.
`envelope::FrameAnchor` resolves the elapsed seconds and signed duration scale
from an exact playback anchor and the materialized phase.
`envelope::modulation_frame_spans` also holds the final level after the last
segment, including after a release.
`envelope::ResolvedPhase::beat_samples` evaluates an active one-shot envelope
on the exact host beat clock. It observes stops and subframe tempo changes,
and the elapsed driver ignores transport seeks.
`envelope::ResolvedPhase::value_at` supplies the stationary value and whether
the phase has completed. An indefinite hold remains active.

`envelfo::lfo_block::sample` evaluates forward seconds-clock LFO blocks from
an exact event anchor. It resolves duty and activation boundaries before
converting to binary64 and supports an event-anchored sine interpolation
interval. Phase wrapping uses widened intermediate products, keeping the
returned rational phases within the portable 64-bit range.
`sample_exact` evaluates paused and reverse playback and samples beat
clocks with elapsed or transport positions from a host tempo map.

`samples::controls::ControlState` represents one linear source-control ramp
on an exact seconds clock. It starts at the declared or supplied value,
captures the current value when interrupted, and orders same-time updates by
event ordinal. State serializes with the Python field names and rational
strings. `value_at` evaluates one observation and `fill_frames` writes a
block into caller-owned storage, using exact time to determine the first
settled frame. Rust and Python exercise the same
[control evolution cases](../conformance/control-evolution.json).
Live hosts can prepare a fractional frame duration with `FrameSmoothing`
and use `FrameRamp` to read, advance, or retarget a ramp without allocating.
The frame evaluator compares the integer frame position with the exact
duration before applying the live interpolation arithmetic.

`codec::parse_light_effect` and `light_effect_text` interchange the 42 RGB
effect declarations as JSON or TOML. The Rust types preserve the effect
family, validate RGB bytes and effect-specific domains, and normalize portable
frequency, time, pixel, and frame quantities. The
[shared defaults](../conformance/lights/effect-defaults.json) can be refreshed
with `uv run python schema/generate_light_effect_defaults.py`.

Animation scores validate cue timing, local part and control references,
public light contracts, and numeric parameter bounds. Inline animation
parts use the same versioned codec and relative references as arrangements.
`Animation::operation_at` evaluates autonomous envelope or LFO controls and
applies modulation to operation fields. `light_animation::operation::cue_weights`
returns active outputs with their local times and blend weights.
`light_math::compose_frame` combines supplied child frames in logical order.
`light_math::wire_frame` applies a physical output permutation, and
`light_math::byte_frame` converts frame values to clamped 8-bit values.
`AnimationScore::resolve_streams` validates the resolved graph against the
logical update rate, component and layout contracts, and cue source extents.
The prepared graph exposes native output extents, evaluation windows with
child pre-roll, and inherited public parameters. Arrangements can forward
these light outputs. RGB effect frame generation belongs to the host renderer.

`codec::parse_captured_phrase` reads arpeggiator source material in JSON or
TOML. It retains original event order, note identities, control entry state,
note-gap observations, and marked sample slices. It validates references
against the event ledger and applies the preparation record budget to the
capture. Python and Rust exercise the same four capture fixtures.

`samples::regions::prepare` converts an ordered captured-note selection
into sample runs. It checks note identity, channel availability, gate
trimming and seam widths, and joins consecutive runs that share an asset
and a boundary. The host supplies decoded asset metadata and renders the
runs.

`arpeggiator_capture::Occurrence` describes an output lifetime with an exact
beat or seconds clock and exact transposition in cents. `arpeggiator_ports`
validates scalar controls and ordered rhythm and note notifications. It caps
each notification list at 65,536 entries. The shared port cases exercise
both language implementations. Scheduling and delivery belong to the host.

The arpeggiator score codec validates authored rhythm and selection rules,
explicit seeds for stochastic choices, tuning constraints, and distinct MIDI
channels for ordered lanes. Beat durations and timing ratios use checked
64-bit rationals. `Grammar::expand` produces the authored rank sequence
within the same 32-round and 4,096-symbol bounds as Python. Scheduling,
device I/O, and generator state belong to the arpeggiator host.

Recording scores validate asset and timebase references, sealed and open
session state, explicit audio coverage and exact alternate captures, native
event extents, and public stream exports. The Rust codec keeps native
coordinates and loss observations, including losses with no known frame.
It accepts integer ticks and frames and applies the caller's preparation
limit to recording records. `recording::stream_outputs` derives full audio
and native event output ports in recorded stream order. External event streams
stay in the recording body. Asset loading and event file decoding belong to
the host.

`PresetScore::apply` takes an already resolved score, substitutes its
public parameter defaults, and applies the preset's name, title, and tags.
Sampler exports honor both the internal modulation range and the export's
own restrictions. Metadata-only presets can alias any resolved score.
`PresetScore::apply_with_resolver` uses the composition resolver to apply
arrangement and animation presets, including limits inherited from child
exports. The caller supplies the target's content identity to resolve its
relative references and checks reference integrity.

`selector::ScoreSelector` parses and matches literal library names, score
names, tags, and addresses. Score references and arpeggiator selectors use the
same canonical syntax and the Rust tests read the [shared selector cases](../conformance/selectors.json).

`library::Library` resolves supplied entries in registration order. It checks
relative paths and digest pins, detects ambiguous selectors and dependency
cycles, and reports invalid or blocked entries while keeping usable scores
available. Preset entries retain their authored declaration and the content
origin of the resolved body. Pass `Library::resolve_reference` to a composition
resolver to use those origins for nested references. `Library::materialize`
instantiates Envelfo uses in the selected score and revalidates it. Each use
keeps the selected entry's identity and digest, including when it selects a
preset.

`ResolvedArrangement::extent` returns the native start and optional exclusive
end of a public output. `ResolvedArrangement::events` returns embedded events
in that output's clock, preserving their payloads and ordinals. An empty part
path selects the root. Streams whose payloads are supplied by the host return
`None` from `events`.

`library::files::read` loads an explicit `library.toml`, resolves relative
roots against its directory, and discovers local TOML scores in registration
and address order. It computes SHA-256 from each file's original bytes. The
loader skips symlinked entries and Windows directory reparse points. It
applies discovery, file-count and byte limits alongside the portable score
limits. Python score files reserve their address and digest. A Python host
can supply executed declarations through `Library::new`.

`Library::prepare_midi_bindings` resolves a binding's instrument and tuning
scores and validates MIDI control maps against the instrument declarations.
The result uses the same `MidiBindings` and `HeldNotes` APIs as the codec
path that receives those dependencies from a caller.

Arrangement scores validate local part references, clip extents, track and
bus layouts, route and connection cycles, public ports, and render
destinations. Rust keeps relative score references and supports inline scores
for the kinds in the Rust codec. Inline JSON samplers retain exact play
counts. `ArrangementScore::validate_resolved_streams` checks nested public
port compatibility, required inputs, exact sequence-event positions and
audio clip source extents. The host supplies resolved documents and verifies
reference pins. `ArrangementScore::resolve_streams` retains the checked graph
and verifies automation targets, clock placement, and values at authored
segment boundaries. Use `ResolvedArrangement::input` and `output` to inspect
the typed stream declaration and exact rate at an instance path. `timebase`
looks up any clock declared on that instance. An empty path selects the root.
Its `configure_parameters` method applies root overrides
and authored defaults to independent part instances, using the exported
units and ranges. Its `evaluation_windows` method maps requests through
forwarded outputs, audio clips, bus routes and control clips, preserving
source clocks and including control history. `performance_trace` delivers
stored sequence events at each requested instrument's native clock, including
pre-roll. It validates controls and required `pitch_hz` and sorts deliveries
by physical time, ordinal, and receiver. External event data requires a host.

`codec::parse_yamaha_patch` and `codec::yamaha_patch_text` read and write the
hexadecimal edit buffers used by DX7, TX81Z, and WT11 voice declarations.
`yamaha::Dx7Voice` decodes front-panel operator fields, pitch envelopes, and
validated VCED globals from either packed or unpacked voice data. TX81Z and
WT11 preserve the additional operator buffers, including WT11's aftertouch
record and reserved bytes. `yamaha::Patch::parameter_diagnostic` reports
invalid decoded parameters in front-panel operator order. Structurally valid buffers retain their raw
bytes even when they have a diagnostic. The patch codec covers the Yamaha
discriminator and edit buffers within an authored voice.
`Tx81zVoice::operators` and `Wt11Voice::operators` pair VCED and ACED fields in
each model's front-panel order, retaining raw flag values.
`FourOperatorGlobals` validates and decodes TX81Z and WT11 VCED globals,
including each model's breath pitch-bias range.
`FourOperatorAdditionalGlobals` exposes the ACED reverb rate and foot
controller pitch and amplitude depths.
`yamaha::dx7::algorithm` exposes the 32 DX7 topologies in front-panel order,
including carriers, delayed feedback and current-sample operator order.
`yamaha::tx81z::algorithm` exposes the eight shared TX81Z and WT11 topologies
and their fixed operator order and delayed-feedback operator.
`yamaha::Wt11Voice` exposes validated pitch-envelope and aftertouch fields.
It can also copy the VCED and ACED operator blocks into TX81Z order while
retaining the WT11 global fields and original edit buffers.

`yamaha::bulk::parse` inspects DX7, TX81Z, and WT11 dumps. It reports bulk
format and checksum diagnostics independently of parameter validity. Each
entry borrows its original byte span, and a supported entry also exposes its
record or bank payload.

`yamaha::dx7::voices` reads a single DX7 edit voice or iterates the 32 packed
voices in a bank. Each decoded voice retains the original bytes for inspection.

`yamaha::wt11::Bank::new` accepts a WT11 bank message from the bulk parser.
Its 32 records retain their one-based slot numbers and original packed bytes.
`Record::decode` yields a WT11 patch for VMEM, a typed PCED buffer for PMEM,
or access to the DSP enables and settings for PMEM2. Parameter errors leave
the packed record available for inspection.

`yamaha::performance::Performance` decodes TX81Z and WT11 PCED allocations
using each model's voice-number and effect ranges. It retains the raw bytes,
including the original title, and reports parameter diagnostics independently
of buffer validity. `yamaha::wt11::PerformanceEdit2` decodes PCED2 DSP settings
and checks the fixed-on enables. Packed PMEM2 and PCED2 share the DSP setting
ranges.

`vl70::parse_vl70` inspects VL70m bulk dumps as borrowed spans with their
original offsets. It retains repeated messages and opaque bytes.
`Vl70Patch` exposes the title and address of a validated message and creates
a relocated copy with a recalculated checksum. Rust and Python verify
relocation against the same [binary vector](../conformance/vl70.json).

`codec::parse_synth_instrument` and `codec::synth_instrument_text` handle
complete synth instrument bodies. For Yamaha voices this includes DX7
performance controls, per-voice modulation targets, and TX81Z shared outputs
and LFO owners. The shared preparation record budget covers the voice
definitions and group declarations together.

`codec::parse_score` and `codec::score_text` handle the version 4 synth
instrument document. They validate its performance input, sampled audio
output, timebase references, and mono voice routes to the declared channels.
Shared TX81Z output routes are checked against the same audio port. The
score envelope and instrument body share one preparation record budget.

`scala::parse_scala` and `scala::scala_text` interchange repeating ratio
tables. Imports use an ASCII integer pitch count, implicit unison and the
last pitch as the repeat ratio. A decimal pitch is read in cents. Exports keep
exact ratios as fractions and write approximate pitches to twelve decimal
places in cents. Import uses the tuning table entry and document text
limits. The [shared Scala cases](../conformance/scala.json) verify both
languages against the same examples.

`codec::parse_scale` reads scale definitions and `Scale` maps note names,
note numbers and tuning coordinates. Rust supports whole-step and half-step
accidentals, compact interval strings, and integer steps with the portable
semitone, cent and octave aliases. Rust uses ASCII octave numbers in note
names. Scale preparation permits up to 10,000 spellable positions and uses
the document character limit for generated spellings. Zero intervals and
partial note filters can be stored and edited. Naming or tuning lookup
returns an error when the scale has no playable positions.
`Scale::all_spellings` returns the complete prepared spelling table.
`Scale::playable_spellings` visits the pairs selected by the note filter.
Each pair contains the flat spelling followed by the sharp spelling, without
an octave suffix.
The [shared scale cases](../conformance/scale.json) cover negative notes,
filtered scales and aliases.

The crate also implements [modulation routes, control declarations and binding
value types](rust-modulation.md), including scalar reference evaluation and
explicit reporting of unresolved generator/processor references. Full
instrument/effect preparation and runtime integration remain with consumers.

The [generator-definition module](rust-envelfo.md) adds LFO, Envelope, SampleHold,
Stages, Patch and unresolved reference models, portable JSON/TOML bodies,
configurable preparation limits, graph ranges and captured-approach mathematics.
Envelfo scores, public rate parameters and materialization are implemented, as
are generator-aware binding checks with typed outstanding requirements for
unresolved references, followers and target compatibility.

`automation::Automation` evaluates gain, frequency, and gate curves at signed
64-bit ticks in the declared timebase. Use `codec::parse_automation` for a standalone
body or `codec::parse_score` to validate its control output and timebase together.
The [automation format](automation-format.md) defines the scalar and timing rules.
`automation::placement::ControlClip` places a resolved part-scoped numeric
automation output on another clock. It validates exact placement and returns
the source interval needed to reconstruct the curve for a render window.

`envelope::curve_progress` evaluates the normalized exponential interpolation
used by authored envelope segments. Positive and negative coefficients use
stable exponential forms, with exact endpoints and linear interpolation when
the coefficient is zero.
`envelope::segment_progress` also evaluates sampled normalized progress.
Frame preparation lowers each sampled segment into linear spans between its
knots, using the existing exact event coordinates and half-open frame
boundaries in either direction. A release uses the caller's captured entry
level. Knot times must fit the checked rational coordinate domain.
`codec::parse_curve` and `codec::curve_text` read and write standalone
`envelope::Curve` bodies. `Curve::at` takes a nonnegative rational distance from
activation. It uses the durations' magnitudes, leaving clock conversion to the
caller. The evaluator checks the signed 64-bit rational domain and finite
scalar result. The budget counts the curve, its segments, and sampled knots. The
[shared curve cases](../conformance/envelope-curves.json) cover jumps, wrapping,
final hold and signed exponential interpolation.

`oscillator::phase_at_frame` computes transport-synchronized starting phase in
sample-rate units. It reduces the exact frame-frequency product modulo the
sample rate before rounding to binary64. Whole frames retain signed 64-bit
precision and fractional origins retain their binary64 value.
`oscillator::sample_at_angle` evaluates sine, square, triangle and parabolic render
samples with a prepared binary64 duty value. Enge uses it for block and
persistent synth oscillators and FM graph operators.
`oscillator::advance_phase` carries the compensated-addition error through
phase wraps and block boundaries. Both values are in sample-rate units.

[Portable SoundSettings](rust-sound-settings.md) adds processing declarations,
base target resolution and contextual validation for the settings body.

`codec::parse_sample_slots` reads the slots and groups directly from an
authored sampler body in JSON or TOML. It prepares the eligibility
predicates and resolves each slot's settings and selection with its group.
It resolves each slot's playback against the instrument defaults and checks
trigger and loop compatibility against the referenced slice.
It validates slot references to controls, articulations, selections, voice
pools, and choke groups, including the microphone sets of linked takes.
It checks instrument, group, and effective slot sound settings against
declared controls, including filter order, voice scope, key source coverage,
and combined pan and stereo-balance bounds.
Prepared slots expose the control domains, initial sustain state, and
latched keyswitches for the consumer's event preparation.
It preserves nested declaration order for decoding with SoundSettings.
`samples::inheritance::resolve_slot_settings` applies the same inheritance
rules to individual setting fragments.
The [shared cases](../conformance/slot-settings.json) cover inherited
categories, explicit resets, and selection opt-out.

`samples::routing` builds an explicit matrix in input and output channel
order. It also resolves native and Sfizz pan laws for sampler mono pan and
stereo balance. Sampler mono pan uses center-relative scaling of authored
routes. The [shared vectors](../conformance/channel-routing.json) cover
layout order, signed gains, and the pan endpoints.

`codec::parse_oscillator` and `codec::oscillator_text` handle oscillator
declarations in JSON and TOML with a checked exact duty cycle. The common
score codec also reads and writes version 4 oscillator scores. The oscillator
provides key-scaled linear gain, correctly rounded binary64 duty for
renderers, and scalar sine, square, triangle and parabolic shape observations.
The [shared cases](../conformance/oscillator.json) cover gain, asymmetric
and endpoint duty cycles, and rounding near a discontinuity.

`synth_pitch` realizes routed oscillator pitch from onset `pitch_hz` and
cents. FM multiplies the onset pitch by the operator ratio before applying
the sum of voice and operator cents. Both functions reject nonfinite or
nonpositive rendered frequencies with allocation-free errors. The
[shared vectors](../conformance/synth-pitch.json) cover both calculations.

`ufor::fm::Fm` validates the authored two-to-six operator phase-modulation
graph, its operator Envelopes, and its edge and carrier references. It exposes
the current-sample operator order, carrier position, and edge endpoints in
declaration order. It also resolves operator ratios and tuning, edge indices,
and carrier level from the owning declarations. `FmTopology` groups incoming
edges without changing their summation order. It reads delayed samples from
edge history and captures feedback after each output frame. Use
`codec::parse_fm` and `codec::fm_text` for JSON or TOML FM bodies. This API
provides graph facts for consumer preparation. The renderer owns sample-rate
conversion, voice state and execution.

`ufor::effects::Processor` reads all authored effect processor kinds through
`codec::parse_effect_processor`. It resolves modulation units, defaults, and
parameter domains from the authored definition, including named filter stages,
compressor bands, and mixer inputs. Use `Processor::validate_parameters` to
check combined base-delay and depth ranges. Matrix and convolution declarations
have no modulation targets.

`effects::granular` defines the per-frame launch scheduler, periodic Hann
window, latched overlap gain, and deterministic jitter. These functions work
on scalar values and require no grain buffers. Rust and Python use the same
[granular conformance cases](../conformance/effects.json).
`effects::reverb::delay_frames` prepares the eight reverb delay lengths at
the host sample rate. Each length is rounded ties to even, with a minimum
of one frame. The [shared reverb case](../conformance/reverb.json) checks the
geometry at 48 kHz.
`effects::reverb::coefficients` calculates damping and per-line feedback gains
from that geometry, the decay time, and the damping frequency. It rejects
coefficients that round to unity and can be called without allocating.
`effects::phaser::coefficient` prepares the stable all-pass coefficient from
center frequency, depth in cents, normalized sweep, and sample rate. The
[shared phaser case](../conformance/phaser.json) covers the swept frequencies.
`effects::highpass::coefficient` prepares the one-pole high-pass filter.
`effects::resonant_delay::tuning` resolves the integer delay length and
fractional all-pass coefficient, and `loss` sets the per-period feedback gain
from the nominal 60 dB decay time. The host owns filter memories and buffers.
`effects::smoothing::coefficient` calculates the per-frame update weight for
one-pole attack and release time constants. Zero seconds gives an immediate
update, and the calculation preserves small weights for long time constants.
`effects::bitcrusher::quantize_frame` applies signed quantization to a captured
frame in caller-owned storage. It rounds ties away from zero and clips positive
full scale to the largest representable step. The host owns the hold counter.
`effects::compressor::target_reduction` calculates the unsmoothed reduction
in dB from a linear detector peak, threshold, ratio, and knee width. The
[shared compressor case](../conformance/compressor.json) covers the soft knee
and its boundaries. Hosts retain the attack and release state.
`effects::dynamics` advances gate, downward expander, and sample-peak limiter
gain without allocating. The gate tracks elapsed hold frames and uses the
current hold setting on each update. Hosts supply linked detector peaks,
maintain the limiter look-ahead window, and apply the gain to audio.
`effects::waveshaper` defines the authored transfer curves and computes the
65 normalized half-band taps for the four-times oversampling profile. Hosts
apply bias compensation and maintain FIR histories and dry-path alignment.
`effects::state_variable::Coefficients` implements the trapezoidal filter
used by resonant voices and multiband crossovers. It prepares the integrator
weights and advances the caller's two state values for one sample, including
the scaled update for small Q. Hosts select the response and store the state
between samples.
`effects::delay` resolves fractional read positions in a caller-owned ring and
advances fixed-tap retiming in a caller-owned slice of read heads. It preserves
the existing retiring heads and their remaining durations when a new delay is
requested. The host chooses the delay bounds and retains the audio history.
For moving taps, `modulated_frames` evaluates the shared waveform at the
current phase and channel offset, with a minimum read distance of one frame.
`advance_phase` advances the common modulation clock after that frame.
`effects::frequency_shifter` prepares the fixed Blackman-windowed Hilbert FIR,
evaluates paired taps against caller history, and rotates the delayed signal
using the current oscillator phase. It returns the next phase separately so
the same rotation applies across channels.
`effects::peak` advances linked peak followers, the per-channel Schmitt trigger
of the octave divider, and the transient shaper's fast and slow detectors.
Hosts supply the detector input and apply the resulting signal or linked gain.
`effects::mix` provides compensated weighted sums for channel matrices and
mixers, an absolute row sum for checking feedback matrices, and a linear
selector fade that begins a new transition at the current gain. Callers own
the scratch storage, source layouts, and mute and solo policies.

`codec::parse_effect_topology` reads the authored graph fields for scope,
owner, inputs, processors, connections, output, modulation, bindings, generators,
and event connections. It checks processor parameter domains and their coupled
ranges, plus local generator bindings and event ports. Unresolved generator
references still require a host before execution. A topology-only projection
may omit the generator map and event connections. The complete declaration can
also supply graph capacities, timebases, and assets. Rust checks positive
capacities and resolves convolution kernels to named channels on finite,
nonempty authored impulse assets. Asset bytes are still supplied by the host.
It checks connections and named layouts, preserves Python's sorted order
within each dependency layer, and includes follower edges in latency
alignment. `Topology::latencies` uses checked 64-bit frames at the host
sample rate. Enge resolves assets, assigns runtime slots, and prepares DSP.
The topology retains the validated modulation and bindings so hosts can
prepare runtime routes from the same graph used for validation.

`codec::parse_effect_action` and `codec::parse_effect_action_batch` read effects
automation, bypass, capture, freeze, and lifecycle actions. A topology checks
processor capabilities, authored target bounds, and input names.
`Topology::prepare_action` returns checked values for host runtime commands,
including the processor's authored bypass fade. Batches require one frame and
strictly increasing ordinals, and the authored graph capacity can further
restrict the caller's batch limit. Enge retains frame windows, runtime slot
assignment, queue admission, and state-dependent checks.

`codec::parse_tempo_map` and `codec::tempo_map_text` handle host-supplied tempo
maps with exact rational seconds, beats, and BPM. `control::tempo::TempoMap`
distinguishes transport position from elapsed running beats, resolves
quantized targets, and reports seeks that invalidate pending beats. Enge uses
its exact frame points for native beat-clock preparation.
Python and Rust both check signed 64-bit rational intermediates when advancing,
integrating, or resolving beats.

`control::schedule::schedule_commands` resolves quantized EnveLFO command
coordinates on a host tempo map. It rounds dispatch times up to frames,
places moved commands after authored events on the destination tick, and
drops pending commands invalidated by a seek or an unreachable beat.
Python and Rust reject overflow of the signed frame or unsigned ordinal.
The [shared cases](../conformance/command-schedule.json) cover these rules,
including a tempo change and multiple commands arriving on the same tick.

`events::prepare_performance` applies that scheduler to typed performance
events, checks duplicate coordinates and validates controls against the
instrument's declarations. Its indices refer to the original event slice
and its coordinates give the dispatch order. Ordinary events need no clock.

`codec::parse_sample_slice` and `codec::parse_sample_playback` read sample
traversal declarations. `samples::playback::Slice` validates native frame
intervals, loop crossfades, and resolved playback against decoded asset length.
`samples::playback::onset_gain` combines key and velocity crossfade weights with
instrument, slot and variation decibels. Control fades remain time-varying.
Sampler batching uses `samples::playback::maximum_tuning_cents` to select each
layer's declared tuning maximum or its static tuning. If the combined bound
overflows, `maximum_sample_step` selects one-frame batches for finite traversal.
Loop repeat limits and the number of additional plays use unsigned 64-bit
counts. The renderer owns the audio, traversal state, and interpolation.
`codec::parse_sample_mapping` validates authored note and velocity ranges and
the sample's reference frequency. `Mapping::pitch_ratio` combines resolved
`pitch_hz` with tuning and variation cents. Sample-rate conversion remains a
renderer operation.

`codec::parse_sample_crossfade` reads key, velocity, and control layer fades.
The shared gain curve supports linear and equal-power fades with exact endpoint
weights. Hosts retain control smoothing, event routing, and layer selection.
`Crossfade::prepare_control` resolves a live fade against the instrument's
control declarations, validates both endpoints, and converts smoothing to
signed 64-bit rational frames from the decimal seconds magnitude. Enge uses the
result to prepare its live sampler control tables.

`codec::parse_sample_eligibility` prepares ordered sampler slot predicates.
`samples::eligibility::Eligibility::matching_slots` filters them using the
trigger, note and velocity, articulation, resolved controls, held keys,
previous key, sequence count, and random draw supplied by the caller.
The [shared cases](../conformance/sample-eligibility.json) cover inclusive
note and control bounds, half-open random ranges, and sustain event keys.
Python trace preparation supplies these event facts and owns voice lifecycle.

`codec::parse_articulations` reads ordered articulation IDs, keyswitches and
disjoint control ranges. `Articulations::validate_controls` checks the range
endpoints against instrument control declarations. Enge prepares the native
sampler's latched keyswitch lookup through `Articulations::latched_keys`.
A switch can clear the current articulation or consume the onset. The trace
stores the resulting latch independently for each part.

`codec::parse_voice_eligibility` prepares mappings for synth-family voices.
It shares the sampler's inclusive note and velocity predicates and matches
the declared event key for sustain triggers. The
[shared cases](../conformance/voice-eligibility.json) cover layering in
declaration order, boundary velocities and synth sustain mappings.

`codec::parse_synth_voice_templates` reads a `voices` list containing mapped
voice metadata. It validates route names, finite gains, exact minimum holds,
and unique route, choke and articulation entries. Enge passes this
projection to its native trace matcher. The preparation budget counts the
root, voices, routes, chokes and articulation references.

`codec::parse_synth_voices` reads mapped oscillator, noise and FM voices
with their flat SoundSettings fields. Oscillator and noise voices use the
voice-scoped unipolar envelope in `SynthVoice::settings()`. FM uses its
operator envelopes. `SynthVoice::resolve_target` resolves FM graph targets
against the voice's own graph and delegates the rest to SoundSettings.
The preparation budget covers the template, source and settings together.
`codec::parse_synth_instrument` adds the instrument's controls, voice policy,
sustain declaration and articulations to that budget. It validates binding
domains against the controls, note-key coverage against the mappings, and
articulation and choke references against the instrument. The prepared body
exposes the initial sustain state and ordered voice matching used by enge.
The [noise contract](noise-synthesis.md) defines white, pink and brown sources
and the scalar functions in `ufor::noise`.

`samples::selection::Sequence::advance` returns the next take and partition
state for cycle, seeded random, and shuffle. It preserves the portable
SHA-256 draw and selection snapshot fields. The
[shared vectors](../conformance/selection.json) cover choices and continuation
after restoring the partition. Rust uses a checked unsigned 64-bit counter.

`codec::parse_sample_take_selector` prepares named selection groups and
the resolved selection and take identity of each slot. Given eligible slots
in declaration order, `TakeSelector::select` keeps ungrouped slots first,
then advances each eligible group in selection declaration order. Slots
sharing the chosen take stay together. The snapshot contains partitions in
order of their latest successful choice, matching the Python trace format.
The preparation limit counts the root, selection declarations and slots.

`samples::selection::state::SelectionState` builds eligibility facts and take
choices from prepared sampler slots. It tracks part controls, latched
keyswitches, held keys, previous notes, and note-on counts. Onset selection
sees the current held key and the previous onset's key. A consumed keyswitch
still updates both histories when they are used. `into_snapshot` preserves the
Python selection snapshot fields and the order of take partitions.
`SelectionState::from_snapshot` resumes those choices and histories against
the same prepared slots. It validates the saved partitions, control values,
and latched articulations before making the state available for new events.

`samples::trace::prepare` consumes prepared slots and a batch of validated
performance events. It resolves selection, voice pools, release and sustain,
linked-take variation, and the final lifecycle and selection snapshot at the
authored event coordinates. Voice starts carry resolved `pitch_hz`, sample
coordinates, routes, and slot settings. Asset access and rendering belong to
the host.
`SampleSnapshot` reads back the same flat lifecycle and selection document
that the trace writes. Its selection state can resume take choices. The
observational snapshot omits the next voice ID, sustain state, and latest
key velocities needed to continue the whole trace.
`samples::trace::TraceSession` processes consecutive half-open frame windows.
It applies authored events before dispatching queued starts at the same tick,
and an empty input window can advance time and dispatch previously queued
starts. A rejected window leaves the session at its previous position.
Its versioned JSON checkpoint retains the full trace continuation. Restore
requires identical sampler JSON bytes, the same seed, and the same fixed
tempo map and sample rate. `TraceCheckpoint::to_json` and `from_json` both
limit encoded checkpoints to 16 MiB. Restore validates slot, voice, trigger,
and onset references before replacing session state.

`SampleInstrumentScore::prepare_slot_mixes` resolves static channel gains
from the declared asset and output layouts, instrument pan law, and inherited
processing. It checks authored filter defaults at the output sample rate and
computes equalizer coefficients in slot-before-instrument order.

`samples::variation::DrawEvent` derives the shared random-range draw for
an event. `Variation::resolve` uses that event and the supplied take or slot
identity to resolve independent delay, frame offset, pitch and gain draws.
The portable API uses signed 64-bit ticks and frame offsets, unsigned 64-bit
seeds and ordinals, and binary64 scalar bounds in canonical units.
The [random-range](../conformance/random-ranges.json) and
[variation](../conformance/variation.json) cases pin both draw contracts.
Hosts can deserialize previously resolved `ResolvedVariation` and
`SourceWindow` values directly. Variation delay and offset must be
nonnegative, and source windows must be ordered half-open frame intervals.
Both types accept compatible unit strings and serialize numeric values.

`codec::parse_voice_admission` reads the selected batch and its active-voice
context. `Admission::retirements` returns the ordered trace actions for
chokes, per-part voice pools in name order, and the global voice policy.
The [shared case](../conformance/voice-admission.json) covers choke
precedence, same-key retriggers and oldest-first retirement across parts.

`codec::parse_choke`, `parse_voice_policy`, and `parse_voice_pool` read the
same declarations used in admission requests. Fade mode requires a positive
duration, which can use portable seconds units, and each voice limit must
be positive. Enge's existing native admission path uses these validators
when decoding each batch.

`codec::parse_voice_release` reads a key release or a per-part sustain
change with its ordered trigger state. `ReleaseRequest::plan` identifies
physical and logical releases and pedal transitions. Hosts use the returned
indices to apply release layers in order, updating the active voice state
after each layer. The [shared cases](../conformance/voice-release.json)
cover deferred releases, duplicate releases, part isolation and threshold
crossings.
`voice_release::ReleaseEvent::plan` uses the same planner directly on typed
active triggers. This lets native trace preparation pass its current state
without serializing or copying the trigger records.

`instrument_trace::LifecycleSnapshot` reads and writes the ordered active
voices and triggers shared by Python sampler and synth traces. The snapshot
tick accepts signed, whole-tick quantities and is serialized as an integer.
Decoding checks for duplicate voice IDs. `reusable_trigger_index` resolves
whether a part can reuse a trigger ID after logical release and after all of
its voices have retired. The index refers to the original trigger order.

`codec::parse_sustain` reads the named sustain control and its positive
threshold. `Sustain::initially_pressed` checks the resolved unipolar control
declaration and compares its default to the threshold, including equality.
Enge uses it to initialize each part's pedal state when preparing native
sampler and synth-family traces.

`voice_start::prepare_values` applies a voice's frequency offset to
resolved pitch and derives EnveLFO and optional noise stream keys from the
performance seed and voice ID. It preserves an absent pitch and rejects
arithmetic overflow. The [shared vectors](../conformance/voice-start.json)
pin both hash domains and the existing EnveLFO graph identity format.

`synth::trace::prepare` takes a validated instrument, authored performance
events, a seed, and an optional tempo map with the host sample rate. It returns
ordered semantic actions and one final lifecycle snapshot. Voice starts borrow
their settings from the instrument and carry resolved pitch and stream keys.
The trace covers oscillator, FM, noise and Yamaha templates. The host handles
rendering. Articulation preparation is unsupported in this trace profile.

`codec::parse_slot_playback` reads slot direction and mode overrides for
resolution against instrument defaults. `codec::slot_playback_text` writes
exact delay text and leaves inherited overrides omitted. The prepared
declaration sums slot and variation delays with checked 64-bit rational
arithmetic and rounds up once to an output frame. JSON preserves totals
through `2^64` plays by storing the additional-play count. Use JSON for
totals above TOML's signed 64-bit integer range.

`codec::parse_score` recognizes version 4 sampler scores and prepares their
asset inventory and authored slots together. `codec::score_text` preserves
authored order and metadata. Use the JSON codec for exact numeric playback
lexemes and play counts above TOML's signed integer range.
The score exposes typed `assets::Asset` declarations. Rust validates
contained file paths, full Git commit IDs, encoding names, and encoded-source
content identity, including nonnegative byte lengths and lowercase SHA-256
digests. The asset decoder applies URL rules for download, Git, and stream
locations and bounds provider arguments to 10,000 values and 64 levels. Rust
uses Python 3.13's Unicode 15.1 repertoire for provider names and URL authority
delimiter checks.
Sampler public parameter exports preserve numeric values and quantity text.
Rust checks unique parameter names and bindings and the ordering of numeric
ranges. Active pan and stereo balance also require their authored channel
layouts and canonical routes, including when a slot inherits its settings.

`codec::parse_sample_score_inventory` prepares the asset inventory directly
from an authored sampler score in JSON or TOML. It checks the public
performance and audio ports, finite source kinds, timebase and slice
references, native frame extents, and slot channel routes. This is the
inventory stage of sampler score preparation. Asset acquisition is the
host's responsibility. `codec::parse_sample_inventory` also accepts
standalone inventory declarations. Both entry points count the inventory
root, timebases, assets and slices under the same record budget.
`Inventory::integer_rates` checks the supplied decoded shapes against the
referenced assets and resolves the output and native rates. Both rates must
declare a denominator of one for that preparation profile.

`codec::parse_timebase` reads a named physical timebase. Rates have positive
signed-64-bit integer components and retain their declared denominator.
The numerator also accepts the portable exact Hz syntax, such as `48 kHz`.
Python and Rust `convert_tick` functions convert absolute signed 64-bit
coordinates exactly and round once with ties to even. Negative coordinates
are supported. A rounded result outside the signed 64-bit domain returns an
error. The
[shared vectors](../conformance/physical-time.json) include conversions
whose exact intermediate products exceed 128 bits.
Rust `time::convert_tick_exact` rejects fractional target ticks. Enge uses it
to place resolved arrangement events on the output frame clock.

`time::duration_frames` converts nonnegative seconds at a positive integer
sample rate to a checked rational frame duration. Enge uses it to prepare
fractional minimum holds for its persistent synth, FM and noise renderers.

`time::PpqnClock` converts ordered MIDI file ticks into sample frames at an
integer rate. It keeps elapsed time exact across tempo changes and rounds
each absolute frame once, with ties to even. Pass the new tempo with its
event tick as a positive 24-bit value in microseconds per quarter note. It
applies to subsequent intervals. The clock accepts synchronous PPQN timing and
leaves file decoding and MIDI dispatch to the host.

`codec::parse_midi_bindings` takes an authored performance binding score and
a separate context document in the same format. The prepared bindings retain
part order and map primitive MIDI values to configured control ranges,
including both asymmetric bend endpoints. The host resolves the instrument
and tuning references. When the host supplies a `controls` map, preparation
checks every mapping against those declarations. The `tunings` map uses
relative paths or `selector:` followed by the canonical selector as keys.
Preparation decodes each referenced tuning body once and makes it available
by channel. The record limit covers the authored score, reference records,
supplied control declarations, and used tuning definitions.
`performance_binding::HeldNotes` owns one source's held-note queues,
admission limit, and trigger IDs. It resolves a note against the supplied
tuning or 12-tone equal temperament with A4 at 440 Hz. It pairs releases
using the supplied channel policy and requires explicit restart after loss.
Restart retains the trigger ID counter. The host supplies event coordinates
and order.

`codec::parse_performance_event` and `codec::performance_event_text` handle
trigger, release, scoped control change, LFO change, and Envelfo change
records in JSON and TOML. Performance ticks are signed 64-bit. Ordinals are
nonnegative and use unsigned 64-bit in Rust, with TOML limited to its signed
integer domain. Beat divisions are positive exact rationals. The
[shared cases](../conformance/performance-events.json) cover command payloads,
control addressing, and pitch units.

`codec::parse_performance_payload` validates the same records without
coordinates. `PerformancePayload::validate_controls` checks trigger overrides
and control changes against host-supplied instrument declarations. Enge uses
this payload boundary in native instrument traces and retains its existing
host event coordinates.

`codec::parse_stored_event` also reads captured MIDI bytes, complete UMP
packets, OSC packets with decoded messages and diagnostics, and key events.
It preserves the capture payload without interpreting it as performance
instructions. Decoded OSC integer arguments use signed 64-bit values.
JSON preserves null OSC arguments, and TOML export rejects them because
TOML has no null array element.

`codec::parse_event_sequence` checks unique ordinals, order by tick and
ordinal, and membership in the half-open sequence extent. The extent is
independent of the event count. Version 4 sequence scores use the same body
and validate the declared timebase and event output kinds. The preparation
budget counts the root and events, plus timebases and output declarations
for a score. Python and Rust exercise the
[shared sequence cases](../conformance/event-sequence.json).

`codec::parse_sequence_selection` reads a nonempty half-open source interval,
a destination start tick, a positive repetition count, and the active-note
policy. `playback::state_at` reconstructs triggers and controls strictly before
the requested tick. `playback::plan_playback` validates ownership through the
selected end and checks that every destination boundary fits in signed 64-bit
ticks. Its iterator builds one repetition at a time.

Each repetition carries initial instrument and part controls, retimed
performance events, captured records, and explicit boundary releases.
Trigger identities are scoped by the selection name and iteration.
The host applies controls, events, and cleanup in that order. Captured
records retain their source ordinals and are available for inspection.
The [shared playback cases](../conformance/sequence-playback.json) cover
both active-note policies, control ordering, and cleanup across parts.

`samples::cursor::Cursor` advances a validated slice in native frames. It
handles pending loop boundaries, release, overlap taps, whole plays, and end
fades. The host can copy the cursor for interpolation lookahead and restore a
`CursorState` for continuation. `Cursor::read_plan` prepares interpolation
knots and their loop overlap weights. The host can reuse the plan across
channels by supplying decoded values by native frame index.
`Cursor::start_offset` combines signed asset alignment with variation measured
in the initial playback direction. `Cursor::offset_start` marks exhaustion
when the resulting position lies outside the slice.
`Cursor::active_prefix` bounds control batches with the
maximum cursor step, the remaining traversal, and any latched end fade.
`Cursor::advance_with_release` splits a step at a fractional frame using a
signed-64-bit rational. Each side is rounded once from its exact share of
the binary64 step. A release coincident with an uncommitted boundary takes
effect before the cursor chooses whether to turn or wrap.
The playback module applies layered cents with `tuned_pitch_ratio` and
converts a ratio into cursor units with `sample_step`. Both check the
positive finite result. The [shared playback cases](../conformance/sample-playback.json)
exercise the conversion and its numeric limits.

Generator execution belongs to the separate `engelfo` crate. Enge uses Rust uFor
for supported generator, Patch, binding and modulation preparation, and resolves
configured MIDI tunings to Hz before rendering. See
[enge's integration record](https://github.com/rec/enge/blob/main/doc/rust-ufor-integration.md).
Rust validates complete version 4 sampler and synth instrument scores, local
score references and library resources, and effect graph and SoundSettings
declarations. The host provides decoded media and executes the renderers.

The crate uses Rust 2024 with a minimum compiler version of 1.85. Import symbols
from their defining modules:

```rust
use ufor::expression::evaluate;
use ufor::number::Rational;

let value = evaluate("5/4")?;
assert_eq!(value.rational(), Some(Rational::new(5, 4)?));
let step = evaluate("2^(1/12)")?;
assert!(step.rational().is_none());
# Ok::<(), ufor::error::Error>(())
```

`Number` distinguishes exact `Rational` values from approximate finite `f64`
values. Rational components are reduced signed 64-bit integers with positive
denominators. Arithmetic cross-cancels where possible, checks overflow, and
returns `Error::ArithmeticRange` rather than silently converting an exact result
to float. Fractional powers produce approximate values even when their numerical
result is an integer. `Rational::from_f64` recovers the exact binary fraction only
when its components fit the same bounds.

The expression parser accepts decimal/scientific literals, parentheses, unary
signs, division, and `^` powers. It implements the documented grammar directly,
including leading zeroes and whitespace between tokens. Limits are 4096
characters, 64 levels of parentheses or syntax depth, and exponent magnitude
1024 for powers. Scientific exponents have a separate magnitude limit of 4096;
exact literal construction and intermediate arithmetic must still fit 64 bits.
Signed and zero expressions are permitted; `Number::positive` supplies the
additional pitch constraint.

`limit_denominator` approximates the exact input, including the binary fraction
of an approximate value. Ties favor the smaller denominator, then the lower
value when the denominators also tie. Numeric display uses Rust's formatting
and is not a canonical cross-language serialization of approximate values.

## Tuning

The [tuning contract](rust-tuning-contract.md) describes the shared defaults,
numeric behavior, and conformance fixtures.
Validated constructors and Serde deserialization reject the same invalid
definitions. Source fields and evaluated tables are private and immutable;
construct a new value to edit a definition. Methods return typed `Error` values
for domain, arithmetic, positivity, or work-limit failures.

```rust
use ufor::codec::{self, Format};
use ufor::tuning::{Computed, Source, Tuning};

let tuning = Tuning::new(Source::Computed(Computed::default()), 69, "440Hz".into(), 0.0)?;
assert_eq!(tuning.evaluate(81)?.to_string(), "880");
let text = codec::tuning_text(&tuning, Format::Toml)?;
assert_eq!(codec::parse_tuning(&text, Format::Toml)?, tuning);
# Ok::<(), ufor::error::Error>(())
```

`codec::parse_tuning` and `tuning_text` handle tuning bodies.
`codec::parse_score(text, format, limits)` and `score_text` handle the typed
`score::Score` enum described in [Score coverage](#score-coverage). Select JSON
or TOML with `Format`. The score codec requires an explicit supported `kind`.
Deserializing a concrete score type can supply its default `kind`.
`PreparationLimits` controls record budgets for EnveLFO, sequence, automation,
and performance binding scores. Tuning has fixed table and materialization
bounds. Direct Serde use also validates models. The codec additionally enforces
the Python codec's 16,777,216-character, 100,000-value, and 64-level document
budgets.

`codec::parse_value` applies those same document budgets to generic JSON/TOML
values, allowing consumers to decode preparation declarations with existing uFor
types. It does not establish domain validity or retain object declaration order.
Order-sensitive generator/score bodies must still use their typed adapters on
the original text. This helper does not add a full instrument/settings model.

Tables may have at most 10,000 entries. The same limit applies to materializing
`Computed::as_ratios()`, while the stored computed note count may be any positive
`i64`. Finite sources reject notes outside their domain. Repeating sources use
Euclidean division for negative degrees. Detuning must produce a positive finite
frequency; underflow, overflow and approximation to zero are explicit errors.

The portable frequency units are `Hz`/`hertz`, `kHz`/`kilohertz`,
`mHz`/`millihertz`, and `MHz`/`megahertz`. Detuning supports
`cent`/`cents`/`musical_cent`, `semitone`, and `octave`/`oct`.
Unit spellings are case-sensitive. A quantity may use one unit factor attached
to a numeric power/sign term or parenthesized expression, or a bare unit meaning one unit.
For example, `1 kHz / 3` and `(440/3) Hz` normalize to exact hertz expressions;
`2^3 kHz` means 8,000 Hz. Use parentheses for powers of an entire quantity.
Division and powers must leave the expected dimension: `1/(3 kHz)` and `1Hz^2`
are rejected. Multiple unit factors and general Pint syntax are outside this
adapter. Unitless frequency strings retain their spelling.

Python installation remains independent of Rust. The core uses Serde,
`serde_json` and `toml` for document interchange and `sha2` for deterministic
sample draws,
without Python or host-library dependencies.

## Verification

Run the native checks from the repository root:

```sh
cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

For a focused run, use `cargo test --test integration codec::`, replacing
`codec` with the test module name. Register new modules in
`crates/ufor/tests/integration.rs`. Test builds keep source line numbers.
Use `CARGO_PROFILE_TEST_DEBUG=2` in your environment for full variable information.

The release workflow runs these checks on Linux, Windows, and macOS with the
minimum compiler and current stable Rust. The manual qualification runs the
full Rust workspace tests, formatting and strict Clippy with stable Rust, and
tests the installed Python package on each platform.

The [hosted port qualification at `1efead7`](https://github.com/rec/ufor/actions/runs/48076175807)
passed those checks on Ubuntu 24.04, macOS 15, and Windows Server 2025.
Enge tracks its use of Rust uFor and its audio and callback verification
in the [consumer integration record](https://github.com/rec/enge/blob/main/doc/rust-ufor-integration.md).

Python and Rust pass the same shared definition, expression, preparation, unit
and document cases. The [score interchange fixtures](../conformance/score-interchange.json)
cover JSON and TOML round trips for every current score kind in both languages.
Fixtures with a record count also exercise the exact acceptance boundary.
See [portable validation](validation.md) for the sampler and synth budget rules.
Python uses `model_validate` or `model_validate_json` with
`context={'portable': True}` for strict portable input; the score codec applies
that context automatically. Ordinary Python construction retains authoring
coercions and broader Pint syntax. Both languages enforce checked pitch
arithmetic and preparation limits during evaluation.
