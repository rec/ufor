# Captured-buffer profile

`CapturedBuffer` is the shared definition for triggered `reverse`, `scrub` and
`stutter` modes. The shared contract below specifies bounded storage and exact
traversal; renderer qualification is supplied by enge.

The prepared `window_seconds` defaults to 0.25 seconds and must be positive and
at most two seconds. Capture selects the most recent complete input window
before its aligned execution frame. Duration rounds to frames using nearest
ties-to-even. At least 129 frames are required for the fixed 64-frame fades.
Insufficient history is an explicit error. Recording
continues during captured playback, so another capture selects a fresh window.
Storage must be prepared before rendering; capture may copy the bounded window
but must not allocate callback storage.

Reverse traverses the captured region backward once. Stutter repeats it until
release. Scrub exposes a normalized `position` in [0,1], default zero, using
linear interpolation and synchronized traversal across named channels. Nonzero
authored positions and position automation require scrub mode. Position uses the
ordinary ratio modulation unit. Mix defaults to fully wet; ordinary mix and
warm-bypass controls use the existing effect contract. The processor declares
zero intrinsic latency; it replays previously recorded audio rather than
delaying all live input by its window length.

`CaptureAction` targets a captured-buffer processor. `CaptureReleaseAction`
releases its held playback and is a lifecycle action for batch admission.
Both use the existing exact frame and ordinal ordering. They are invalid on
other processor kinds. Stop remains immediate and graph-wide.

Input end stops recording and prevents new captures, including on its first
ended frame. An active reverse finishes
once; held stutter/scrub playback continues until release or stop. Such a held
graph is intentionally not drained merely because its input ended.

Playback starts from dry. Capture fades linearly from the current dry/captured
mixture to a fresh region over 64 frames; release retimes each current captured
gain toward zero over 64 frames. Recording and traversal continue under ordinary
mix or warm bypass. Two prepared captured regions support a recapture crossfade;
capture rejects while both are occupied. Release on idle playback is harmless.

Reverse reads newest to oldest, one frame per output frame. Its final 64 frames
apply an additional linear tail envelope reaching zero on the oldest frame,
blending back to dry. A release or recapture cannot extend this natural ending.
Stutter uses a 64-frame overlap seam and a period of window_frames-64. For cycle
offset p below 64, blend the tail sample at period+p with the head sample at p,
using head weight p/64; otherwise read p directly. Capture starts at cycle offset
zero, the beginning of that tail/head seam. All channels share traversal.

Scrub maps position 0 to the oldest sample and 1 to the newest sample. It uses
linear interpolation, without an autonomous clock. A stationary position holds
the sample value, including DC; abrupt position changes may click. Authors use
explicit parameter ramps or modulation for motion and Highpass for DC removal.

Capture/release commands follow upstream latency to the processor's aligned
input timeline, preserving frame/ordinal order. `maximum_pending_actions`
defaults to 64 and must be a positive integer. Its preallocated queue rejects
exhaustion explicitly. Captures execute before that frame's input is written,
and require input to be live at execution time. Pending commands, recording
history, both regions, traversal and fades are snapshot state. Capture copies
the fixed window into prepared storage; that work scales with window and channel
count even though it allocates no callback storage.

`conformance/captured-buffer.json` supplies the three definitions and the
capture/release action shapes. The foundation tests cover interchange, named
layout preservation, zero declared latency, lifecycle classification and the
duration/position restrictions.

## Frame-timed looper

`Looper` prepares one recording with a required, positive
`maximum_recording_seconds`. Capacity rounds to frames using nearest
ties-to-even and must contain at least one frame. It preserves the input's
named channels and adds zero intrinsic latency. `maximum_pending_actions`
reserves positive command capacity and defaults to 64.

`LooperAction` addresses a looper by name. Its `record` command starts a new
recording, replacing any previous clip. It includes the aligned action frame
and requires live input. The first capacity frames are retained, and later
input passes through without replacing them. `play` requires a nonempty clip
and plays from its first frame on the aligned action frame, excluding that
frame from recording. Playback repeats at the exact recorded period, with a
literal tail-to-head seam. `stop` returns to dry at its action frame and
retains the clip for another play command. It is a lifecycle action.

Commands share frame and ordinal ordering and follow upstream latency. Audio
passes through while idle or recording. Existing mix and warm bypass apply
during playback without changing its clock. Input end stops recording.
Playback already in progress can continue after input end until a looper stop
or graph stop. Snapshots retain the clip, its length, mode, playback position,
and pending commands. The host owns transport scheduling and file operations.

See `conformance/looper.json` for the portable graph and commands.

## Spectral freeze

`SpectralFreeze` preserves named input channels and introduces 1,024 frames
of latency in both its audio paths. Analysis uses a periodic square-root
Hann window of 1,024 frames with a 256-frame hop. The synthesis window is
the same window, with overlap-add divided by two. Preceding input before
frame zero is zero. At each hop the synthesized window starts on the frame
after the last analyzed input frame.

`FreezeAction` selects capture or release at the first hop whose exclusive
window end exceeds the action frame on the aligned input timeline. The
captured magnitudes are held. At each subsequent hop, advance each bin from
its captured phase by the observed difference between the capture and
preceding analysis phases, wrapping modulo a full turn. Bins without a
preceding magnitude advance at their bin-center frequency. Release returns
to live analysis at the next hop, with existing windows continuing through
overlap-add.

For rhythmic recapture, have the host send a `capture` action to each
selected spectral processor at the onset frame. This enters a hold or
replaces the held spectrum with the latest live analysis, including its
phase history. The same hop rule applies. A cue at frame 255 selects
the window ending at 256, while one at 256 selects the window ending
at 512. Apply actions in tick and ordinal order. Captures in the same
hop use the same analysis. Use `freeze` with `frozen = false` to release.
`capture_release` is invalid for this processor.

For a chord, connect parallel freezes to the same input and give each
one a fixed `transpose_cents` between -2400 and 2400 inclusive. Multiply
held frequencies by `2 ** (transpose_cents / 1200)`. Omission gives
unison. The existing `octave_up = true` selects a ratio of two and
requires omitting the interval. Leave live analysis and dry audio at
their original pitch. Discard shifted frequencies above Nyquist.

Mix and warm bypass retain the synthesis clock and the declared latency.
Input end supplies zeros to flush windows that still include live input.
A frozen output persists until release or graph stop. Once unfrozen, the
graph drains after the final scheduled window. A snapshot retains the input
and output rings, analysis history, held magnitudes and phase progression.

See `conformance/spectral-freeze.json` for the graph and action shapes.
