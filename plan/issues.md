# uFor review

The findings below describe Python and Rust at `7d485b2`. Checked headings
mark resolved items. The examples describe the original failures.

## Resolution and limits

- Library loading bounds discovery and reads. Keep parent directories trusted
  and stable. Use a lock timeout if a stalled writer must not delay setup.
  Fully qualified file selectors use the existing address index. Less specific
  selectors still check all candidates, including unavailable definitions.
- Composition checks depth and expanded counts before instantiating parts.
  The library copies only reachable definitions into a composition.
- Portable input rejects duplicate JSON members. Rust counts JSON values
  during decoding. Python checks the decoded tree with bounded traversal
  storage. Python JSON and both TOML readers still allocate decoded data.
- Playback validates the longest owned ID before iteration. The control ledger
  and delayed onset queue now remove ownership by trigger. Effect graphs use
  sorted ready layers and checked frame totals.
- Rust FM hosts should call `validate_buffers` during preparation and use
  indices from `order()`. Callback indexing retains its documented preconditions.
- Public effect module paths stay stable. The API map distinguishes lighting
  and audio, and both codecs exercise the tuning guide's TOML examples.

## Fix first

### [x] 1. A sampler variation draw can run forever

`ufor/samples/variation.py` passes `offset_frames + 1` to `_integer`. Python's
`Frame` has no upper bound. With `offset_frames = 2**256`, the bound exceeds
the entire SHA-256 range. The acceptance threshold is zero and every retry
fails. A single voice can stop trace preparation.

Limit this variation field to the nonnegative signed 64-bit range used by
`crates/ufor/src/samples/variation.rs`. Check the bound before drawing, including
direct calls. Test the maximum, maximum plus one and the impossible bound by
testing rejection before entering the loop. Preserve existing seeded results.

### [x] 2. A deep dependency can disable an unrelated, valid preset

`Library._visit` in `ufor/library.py` and `Library::visit` in
`crates/ufor/src/library.rs` mark the current dependency rejected when the
caller's stack is full. Previously resolved entries bypass that check.

With depth two, let preset A use preset B and B use tuning C. Visiting A first
rejects C and blocks B. Visiting C first leaves B and C usable and rejects A.
Renaming files can therefore break an otherwise valid selection.

Compute depth from the dependencies of each definition. Keep traversal bounded
without recording a caller's exhausted allowance as a failure of its child.
Test all input orders, a second preset sharing C, and a cycle. Compare the
state of every entry. The existing depth test in `test/test_library.py` checks
the far end of a long chain but misses the valid suffix.

### [x] 3. Small composition graphs can exhaust memory

`Composition._check_definitions` and `_instantiate` in `ufor/composition.py`
both traverse every occurrence. Two differently named parts referencing the
same next definition at each of 20 levels produce over a million leaves.
The library depth limit alone does not bound this expansion. Direct Python
construction can also exhaust the call stack on a long chain.

Check each definition once, still checking each incoming digest and tracking
active ancestors. Charge each instance before expanding it. Match the depth
and part accounting in Rust's `arrangement/resolved.rs::children`. Test with
a small budget, including a diamond whose two child instances must keep
independent parameters. Reject before allocating the expanded graph.

### [x] 4. Python scale lookup can allocate far beyond the document size

`ufor/scale.py` expands each interval into positions with progressively longer
accidentals. One large integer can require quadratic spelling storage.
`flats_sharps` also rebuilds `note_numbers` inside both comprehensions, which
can regenerate the entire spelling table for each position.

Apply the position and spelling-character checks from `crates/ufor/src/scale.rs`
before expansion. Compute spellings and selected membership once per operation,
preserving visibility of edits. Test position and character limits separately,
with and without a note filter. Avoid constructing huge tables in tests.

### [x] 5. One malformed scale can interrupt library loading

In `ufor/scale.py`, the before-validator iterates its input before checking
the container. A TOML scale with `intervals = 12` raises `TypeError`, outside
the `ValueError` handler around score validation in `read_library`. Conversely,
a mapping such as `{"2": false}` supplies its keys as intervals and silently
ignores the values. Reject invalid containers in the validator. Test that
the bad entry gets a diagnostic and an adjacent valid score still loads.

### [x] 6. Portable library loading differs from direct score loading

Python `read_library` in `ufor/library_files.py` parses TOML, then calls
`TypeAdapter(ScoreValue).validate_python(data)` without portable context.
Rust `library/files.rs` calls `codec::parse_score`. A TOML computed tuning with
`notes_per_octave = "12"` can be accepted by the Python library and rejected
by both portable readers. Score-specific record limits can also be skipped.

Use the portable validation path for decoded TOML while retaining valid header
metadata for rejected entries. Keep trusted Python authoring separate. Compare
both readers with direct score parsing for coercions, excess records and a
rejected entry that makes a selector ambiguous.

## Correctness and interchange

### [x] 7. Migration stops at the outer score

Both `migrate_score_v3` implementations in `ufor/codec.py` and
`crates/ufor/src/codec.rs` change the outer version and selected top-level
asset lists. An arrangement containing an inline version 3 recording still
contains the old version and asset fields when validated. Python also tests
membership in a set before checking that `kind` is a string, so a list there
raises `TypeError`.

Walk only actual inline score positions such as `Part.score`, with the usual
document limits. Test nested inline scores, external references, malformed
kinds and preservation of the input dictionary. Leave opaque argument objects
untouched. If migration intentionally excludes inline scores, reject them
explicitly and narrow the promise in `doc/validation.md`.

### [x] 8. JSON can silently discard an earlier field

Python `_parse_json_document` uses ordinary `json.loads`. Rust `parse_value`
decodes into a JSON value map. Duplicate keys have already collapsed before
validation or value counting. For example, two `root_frequency` fields can
silently select the second pitch. Decoding the original text again into a
typed Rust struct can produce a different outcome.

Decide whether portable JSON must reject duplicate members. Prefer rejection
at decode time, including nested objects and escaped spellings of the same key.
Check both score and standalone readers without changing declaration order.

### [x] 9. Document limits do not bound temporary storage

Both codecs build a full tree before counting values. Python
`_check_document_budget` then queues every child as a tuple and Rust
`parse_value` queues every child reference. A flat array of small numbers can
fit the character budget and greatly exceed the value budget before rejection.
Python `sound_settings_text` also skips the score writer's final character and
value checks. Rust `sound_settings_text` uses the generic writer.

Reject collections larger than the remaining budget before queuing children.
Distinguish decoder allocation from traversal memory when measuring the fix.
Check standalone output against reader limits. Test an array just over the
limit and a settings body that grows beyond a limit when defaults are emitted.

### [x] 10. Scala export can produce unreadable text

`ufor/scala.py` and `crates/ufor/src/scala.rs` interpolate unrestricted names
and descriptions into a line-oriented format. A description of `!study` is
discarded as a comment on import. An embedded newline in the name can insert a
record before the description. Whitespace-only descriptions disappear.

Define which metadata is representable and reject lossy exports. Test line
breaks, leading whitespace before `!`, blank descriptions and a normal Unicode
description. Retain the existing empty-description default.

### [x] 11. Scale lookup has inconsistent failure modes

`conformance/scale.json` deliberately admits `intervals = [0]`. Python
`Scale.to_name` and `tuning_number` divide by zero for that scale. Rust
`Scale::position` reports no playable positions. Separately, Python interpolates
`self.names` unescaped into a regex character class. The alphabet `Z-A` with
begin/root Z and end A becomes an invalid range when filtering notes.

Report a domain error on lookup for empty playable sets and match literal
glyphs in filters. Keep permissive editing and test punctuation, zero intervals
and an empty selection after filtering.

### [x] 12. Playback can create identifiers that Rust rejects mid-loop

`ufor/base.py::identifier` has no length cap. Rust `identifier.rs` caps names
at 4,096 characters. Both playback planners prefix owned trigger IDs, but only
Rust `playback.rs::scoped` validates the result. For selection `a`, a 4,085
character ID fits with `clip-1-a-0-` and fails at iteration 10. Earlier
iterations may already have been delivered.

Align portable identifier limits and check the longest generated ID before
yielding playback. Include the decimal width of the final iteration, Unicode
character counts, omitted notes and cleanup releases. Preserve existing IDs.

### [x] 13. Effect latency arithmetic differs across languages

`ufor/audio_effects.py::processor_latency` accepts a finite limiter lookahead
of `1e20` seconds and returns a frame count outside i64 at 48 kHz. A larger
finite value can overflow to infinity before `ceil`. Rust `effects/topology.rs`
checks the converted count and cumulative latency.

Check positive integer sample rates, finite products and signed frame bounds
for individual and chained processors. Test two individually valid latencies
whose sum overflows, as well as an ordinary fractional-frame ceiling.

### [x] 14. Public Rust FM helpers can panic on mismatched buffers

`crates/ufor/src/fm.rs` indexes caller slices in `FmInput::sample` and
`capture_feedback`, and indexes `incoming[operator]` in `phase_offset`.
Invalid dimensions panic. Short history can be partially updated before the
panic. This is checked indexing, not an out-of-bounds memory write.

Check graph and buffer dimensions at preparation, before updating history.
Document the remaining hot-path preconditions, including what the generic
error type covers. Test short output/history buffers and an invalid operator
without adding allocation to the callback.

## File handling and liveness

### [x] 15. Oversized files do not consume the total read allowance

Python `read_library` and Rust `Loader::read_root` charge bytes only after
the per-file size check succeeds. Each oversized file can cost 16 MiB plus
one byte while leaving the advertised 256 MiB total unchanged. Failed reads
can also discard progress. Rust stops on total exhaustion, as does Python.

Account for bytes consumed by rejected files and define how the extra probe
byte counts. Use tiny limits and several oversized files followed by a valid
score in a second root. Check diagnostics and which files were actually read.

### [x] 16. Discovery can stall and can select different partial indexes

`ufor/library_files.py::score_files` uses `Path.walk`, then copies the two
lists and repeatedly searches `names` for each entry. A wide directory incurs
quadratic comparisons even for irrelevant extensions. The directory is already
materialized before the 100,000-entry check. Rust `Loader::discover` breaks
out of the whole walk on overflow, dropping the current directory's collected
children. Python retains earlier candidates from that directory.

Bound enumeration before sorting, process folders and files separately, and
agree which incomplete directories contribute candidates. Test wide and nested
trees and ambiguous selectors under truncation. Avoid relying on OS order.

### [x] 17. Discovery and opening are separate operations

Both loaders check metadata and open a pathname later. A concurrent replacement
can redirect the read, change the bytes compiled as a Python score, or block a
reader on a Unix FIFO. `doc/library.md` already requires trusted roots. This
is a residual race during updates. Separately, `create_library` waits forever
on `ResourceClaim(timeout=None)` if a live writer stalls.

For hosts needing stronger guarantees, evaluate reccy's descriptor-relative
opening and Windows `open_file_beneath` before duplicating filesystem code.
Its POSIX helper in `reccy/runtime/assets.py` checks regular-file status after
open, so FIFO blocking needs separate handling. Test replacement between
discovery and open. Decide whether callers need bounded lock waits using
reccy's existing timeout support. Keep the existing atomic configuration write.

## Cost, duplication and naming

### [x] 18. Library preparation repeatedly copies unrelated scores

`Library._visit` builds a new registry containing all previously ready records
for each interface score. `Composition.__init__` dumps and revalidates every
record in it. Loading N independent sequences therefore processes about
N(N+1)/2 records. `Library._select` also scans the full library per reference.

Prepare only reachable records, retaining copy isolation. Measure independent
sequences and many presets sharing one base. Index exact addresses if lookup
still dominates, retaining ambiguity checks for unavailable entries.

### [x] 19. Replace repeated graph and event scans

- Python `audio_effects.stable_order` ignores its `processors` argument and
  rescans all remaining nodes per layer. Follow Rust `layered_order` with
  dependency counts and reverse edges. Sort each entire ready layer, preserving
  the order for ties. Test a chain, a diamond and a cycle.
- Python `playback.state_at` rebuilds all controls on every release.
  `plan_playback` scans the prefix twice and then filters the full sequence.
  Follow the Rust playback ledger, grouping controls by trigger and capturing
  the initial state during one pass. Check control ordering and reused IDs.
- `samples/trace.py::prepare` filters and heapifies every pending onset for
  every release. Measure many grid-delayed notes released before dispatch.
  Index cancellations by trigger occurrence so reuse cannot revive old notes.

### [x] 20. Consolidate framing and sampler draws

- `parse_dx7`, `parse_tx81z` and `parse_vl70` repeat the same byte partitioner.
  `parse_wt11` constructs TX81Z entries just to discard their type. Share one
  offset/span iterator following Rust `sysex.rs`. Test exact reconstruction,
  opaque spans, repeated starts and unterminated messages across all four.
- `samples/selection.py` and `samples/variation.py` duplicate length-prefixed
  hashing and rejection sampling. Use one internal implementation as Rust
  `samples/random.rs` does. Preserve field order, domain tags, retry spelling
  and the distinct 53-bit and 56-bit draws. Keep existing vectors unchanged.

### [x] 21. Separate audio and lighting terminology

Python `effects.py` means light effects while Rust `effects` means audio.
Python `audio_effects.py` combines 2,929 lines of definitions, graph validation,
latency and action checks. Rust `effects.rs` still has 2,239 lines alongside
its submodules. Group changes by responsibility and point readers to both
languages in `doc/api-map.md`. Avoid breaking published import paths for a
cosmetic rename. Remove the unused graph argument from item 19 after checking
callers. Check consumers before removing apparent dead code. For example,
recs imports `ufor.encoding` and `FileDestination` directly.

## Release and user documentation

### [x] 22. The 0.3.0 release matrix failed strict Clippy

[Release run 48587123670](https://github.com/rec/ufor/actions/runs/48587123670)
passed all Python jobs. Rust 1.85 failed on all three platforms at
`crates/ufor/tests/yamaha.rs:286`. Parenthesize `6 << 1` in the bitwise OR.
Check the Yamaha test with strict Clippy on the failing toolchain. Stable
Linux and Windows passed. Stable macOS was cancelled and remains unverified.
Manual dispatch in `.github/workflows/test.yml` exercises stable only.

### [x] 23. Correct the authoring examples and shorten the guides

- `doc/musical-format.md` still describes tuning tables with `values`. Show
  `frequencies = ["440"]` and `ratios = ["1", "3/2"]` in separate source
  examples, explain field-based inference and use `ratios[r]` in the formula.
  The Scale section says unknown fields are ignored. Both Python `Model` and
  Rust `ScaleDefinition` reject them. Distinguish ignored note text.
- `ufor/accidentals.py` comments describe plus/minus spellings. The parser
  uses `^` and `v` for half steps and accepts `#` and `b` as aliases. Correct
  the source comments so generated help and examples agree.
- `doc/sequence-playback.md` promises silence for an interval without events.
  A held note is retriggered by default. Show a selection fully inside a note
  with each active-note policy and state when silence actually follows.
- `doc/index.md` gives no route into the guides. Link first-score loading,
  library resolution, validation and the Rust guide. Replace test-runner
  inventories in `rust-tuning-contract.md` and `rust-envelfo-contract.md` with
  links to conformance fixtures. Remove historical validation commentary from
  `port-lyte.md`. Keep user decisions, supported limits and runnable examples.
  Verify examples through the public codecs before publishing.

## Review boundaries

Rust forbids unsafe code in the uFor crate. Inspection found no confirmed
use-after-free, dangling pointer, retained-module leak or cyclic lock wait.
The Python score loader removes its temporary module in a finally block.
Memory growth, bounds panics and indefinite waits above have distinct causes.
This was a static review, without stress tests, heap profiling or a new CI run.

## Additional work beyond the prompt

None.
