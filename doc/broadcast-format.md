# Broadcast scores

A broadcast score is planned playout: named recorded, live, or relay sources and
sections with fixed, after-section, or cue starts. Cue starts may give an earliest
position and deadline. Each section has exactly one end rule: duration, fixed
position, or cue/source-end bounded by a maximum. Cue-dependent sections are
valid but reported as provisional by `provisional_sections`.

Sections declare cut, crossfade, or mix transitions; late-join behavior; and an
availability policy to replace, skip, or stop. Relay sources declare the buffer
they require before starting, measured in programme timeline ticks. An optional as-aired run records actual starts,
ends, cues, dropouts, replacements, source instances, local submission, remote
delivery, and delivery failures. These observations do not capture the live media
itself: replay requires retained finite media as well as resolved timing. Ufor
does not connect inputs, capture live sources, or deliver output.

`provisional_sections` includes cue-dependent sections and all sections starting
`after` them, transitively, in authored order. Their complete timing is unknown
until live decisions are available. Only cue starts may declare `earliest` or
`deadline`; fixed and relative starts reject these fields.

Rust reads and writes version 4 broadcast scores in JSON and TOML.
`Broadcast::provisional_sections` reports the same authored order as Python.
The [shared broadcast case](../conformance/broadcast.json) covers a relay buffer,
transitive cue dependencies, replacement sources, and separate submission and
delivery observations. Hosts resolve source names, supply live decisions, and
play or capture the media.
