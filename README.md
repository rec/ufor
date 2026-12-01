# 🛸 `ufor`: The universal electronic music format 🛸

**A common language for things that happen in time.**

Recordings, sequences, mixes and instruments share portable, human-readable
definitions. Exact timing, explicit units and named connections keep their
meaning intact across applications.

A **score** is a saveable description of material, a process, or a composition.
Scores can contain named **parts**, each using another score. Their interfaces
expose named inputs, outputs and parameters. See the [composition design](doc/composition-design.md).

Today, Ufor covers:

- User score libraries, literal selectors, Python declarations and reusable presets.
- Audio recordings and arrangements; MIDI, OSC, keystrokes and performance events.
- Tunings, scales and oscillator definitions, with fractional ratios and Scala import.
- Sample instruments and asset slices; [safaz](https://github.com/rec/safaz) owns SFZ conversion.
- Segment envelopes, LFOs and typed modulation routes.

- Scalar timeline automation for gain, frequency and logical gates, with explicit units.
- Light animation descriptions, arbitrary component counts, layouts and wiring,
  with exact composition and shared parameter controls.

`ufor.envelfo.LFO` is the single LFO definition, including lighting controls.
Use `shape`, not the removed low-level model's `waveform` field. Timestamped
playback and state transitions live in the standalone enveLFO library.
`ufor.lfo` retains only reset declarations and stateless activation mathematics;
the former LFO models and execution functions have no compatibility aliases.

Ufor also defines fixture cues/patches, slideshow images and finite video clips,
and broadcast programmes. Device output, video decoding, and playback belong to
hosts. Control voltages remain a broader ambition.

The Python library provides frozen Pydantic models, validation, JSON and TOML interchange,
JSON Schema and reference calculations. An explicit library reader loads
configured local files. Applications supply devices and audio rendering. The
native [Rust library](doc/rust.md) reads and writes all 18 score kinds in JSON
and TOML, subject to the format's representable values. Shared conformance cases
check portable validation and mathematics in both languages.
Rust also supports [modulation routing and control declarations](doc/rust-modulation.md),
with scalar evaluation and a defined local-binding validation boundary.
Native [generator definitions](doc/rust-envelfo.md) now include LFOs, envelopes,
Stages and Patches, with matching Python portable validation and pure preparation
mathematics. Generator execution remains in enveLFO and consumers.

Start with the [musical definitions](doc/musical-format.md),
[instruments](doc/instrument-format.md), [modulation](doc/modulation-format.md)
or [light animations](doc/light-format.md). The [Lyte port instructions](doc/port-lyte.md)
describe the remaining host work; Lyte has not yet been migrated.
The implemented [score composition design](doc/composition-design.md) describes
shared interfaces, nested mixes and sequence-driven instruments.
See [user libraries](doc/library.md) for configuration, selection and host integration.
See [units](doc/units.md) for quantity strings, canonical magnitudes, and exact clocks.
See [editing and validation boundaries](doc/validation.md) before mutating model collections.
See the [API map](doc/api-map.md), [capability matrix](doc/capabilities.md), and
[control comparison](doc/control-guide.md) for ownership and implementation limits.
Explore the [schema](schema/scores.json) and [conformance cases](conformance/).
See [scalar automation](doc/automation-format.md) for editable curves and examples.

The [VL70m SysEx proof of concept](doc/vl70m-sysex-example.md) implements lossless
dump inspection and explicit patch relocation with a partial MIDI description.
Device communication and integration into scores remain deferred.

For development, use Python 3.13+:

```sh
uv sync
uv run --locked pytest
```

The full suite uses parallel workers and work stealing by default. Use
`uv run --locked pytest -n 0` for small selections or serial debugging. On the
measured 10-CPU development machine, eight workers and automatic selection both
completed in about 4.4 seconds, so the automatic default is retained.
Run one full suite at a time when also verifying safaz or enge.
The release [cross-platform workflow](.github/workflows/test.yml) checks the
parallel default on Linux, Windows, and macOS with Python 3.13 and a non-editable
installation. Tests use Python UTF-8 mode (`PYTHONUTF8=1`) for the Unicode
documentation and fixtures. Git keeps text fixtures at LF line endings so
content hashes agree across platforms. Library files themselves are explicitly
read and written as UTF-8 regardless of the system locale. Discovery skips both
symbolic links and Windows directory junctions.

Extracted from Recs, Tuney and Lyte. MIT licensed.

Sequence cropping, seeking, loop ownership, and UMP storage are described in
[sequence playback](doc/sequence-playback.md).
# Indefinite Envelope segments

An Envelope segment with `duration: null` holds its incoming value until an
`advance` command moves playback to the next segment. It has no destination or
curve. In TOML, use an empty segment table (`{}`), since TOML has no null value.
Use a preceding finite or zero-duration segment to set a new held level.
Note-off enters the release section directly. Release segments may also wait.
Indefinite Envelopes cannot use normalized seek/shift, percentage-position markers,
or loop/ping-pong playback. Stages use these Envelopes instead of a separate Hold
generator; the former `kind = "hold"` is not supported.
