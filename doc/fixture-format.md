# Fixture scores

Fixture scores carry semantic cues for logical fixtures. A profile defines numeric
parameters with units/ranges and discrete parameters with explicit choices. Its
channel encodings declare one or two DMX slots, byte order, numeric range or
discrete byte table. The profile also declares whether disconnect/stop blacks out,
fades, or holds its last state.

A physical `FixturePatch` maps each logical fixture to universe and slot; changing
that map never changes cues. `universe_offset` explicitly derives an Art-Net wire
universe from a display universe. Multiple writers for a fixture parameter at one
tick require an authored compositor rule.

`RawDmxCapture` preserves exact universe frames, slot count, optional sequence,
patch contract, synchronization method, and measured multi-universe skew. Raw
playback bypasses semantic remapping and therefore requires that contract. A
`PixelPatch` separately maps stable layout light names to a device and LED index;
layouts also name their coordinate frame. Ufor does not send DMX or Art-Net.

Channel slots are relative to the fixture's start slot. Profile encodings must
use distinct slots. Numeric encoding bounds must match the parameter domain;
discrete encodings must cover every choice using exactly one byte slot.
`patch_fixtures` rejects placements extending past slot 512 or sharing encoded
slots in the same wire universe. Slot aliasing is unsupported. A profile without
channel encodings has no declared physical footprint to check.

Rust reads and writes version 4 fixture scores in JSON and TOML. It resolves
numeric cue values in the parameter's unit and normalizes positions to signed
64-bit ticks. The [shared fixture score](../conformance/fixture.json) exercises
numeric and discrete encodings, composited cues, and synchronized capture.
`fixture::patch_fixtures` checks a physical patch against the validated logical
show without sending or changing any frames.
