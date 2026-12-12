# Describe a performance contribution

Supply one version 1 JSON document per host and run. Paths are relative to the
document. List a session directory or individual score, asset, observation,
capture or render files. Supply known byte lengths and SHA-256 digests in
`content`. List unavailable inputs by label in `external`. Omit credentials
and private connection details.

```json
{"version":1,"host":"recs","run":"evening","files":[{"role":"session","path":"take"}]}
```

Keep elapsed playback events in order within each clock segment. Only include
a session timebase with a measured anchor. Preserve its uncertainty. In
`conformance/contribution.json`, pause and resume have the same playback
position but occur at session frames 144000 and 384000.
