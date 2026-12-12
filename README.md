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
- [Modular instruments](doc/modular.md) with one patch per note or continuous audio processing.

- Scalar timeline automation for gain, frequency and logical gates, with explicit units.
- Light animation descriptions, arbitrary component counts, layouts and wiring,
  with exact composition and shared parameter controls.

Extracted from Recs, Tuney and Lyte. MIT licensed.
