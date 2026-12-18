# Artifact route

A read-only Rust command that maps artifact types to assembler, observer,
producer and packet-builder families from an index of JSON manifests.

```text
route image/photo --index INDEX.json --json
route image --index INDEX.json --layer artifact_quality --include-reference
```

Select the index explicitly or through `ROUTE_INDEX`. There is no built-in
machine directory. Layers are `artifact_quality`, `alignment` and `exploration`.
Type matching preserves equality, wildcard and slash-prefix matching in both
directions. Family order follows index and manifest order; repeated identifiers
replace their definition without moving their original position. Assembler
hand-offs resolve observers in encounter order, preserving duplicate references
and every non-null hand-off field. Layer filters apply to artifact draws, as in
the reference, and do not filter an assembler's declared observers.

Use `route TYPE --index INDEX.json --dispatch-observer REPO/ID` at a
dispatch boundary. The command reads the manifests for that invocation and
emits an `artifact-route/observer-dispatch/v1` JSON receipt with
`completion: complete` only when the route has no limits and the selected
family is an active observer with a declared definition path.
That path must not name the manifest root itself, and none of its existing
components below the root may leave the canonical manifest root through a
symlink or junction or be a link whose target cannot be resolved; a
definition file that does not exist yet is still admitted. A refusal exits
nonzero with empty stdout.
Consumers should check both exit status and the receipt before sending work.
Load the recipient's definition from `observer.path`. When present,
`observer.definition_selector` carries the original `#anchor` or `:line`
suffix so the consumer can select the definition within that file. Consumers
perform the actual dispatch.

Assemblers lacking declared hand-offs use their definition's Hand-offs Markdown
table. Ranges expand before individual tokens, observer identifiers deduplicate
within each prose row, and the result records that prose supplied the evidence.
Missing manifests or unresolved families appear as limits. Native diagnostics
for malformed JSON, inaccessible files and invalid command arguments differ
from Python exceptions. JSON uses the reference's one-space indentation and preserves input object
key order; values compare structurally. Prose output preserves line order.
Text uses the reference platform's line endings, including CRLF on Windows.
Integer extension fields retain arbitrary precision, including values beyond
unsigned 64-bit and below signed 64-bit ranges.
Manifest decoding uses the session Codec's ordered JSON parser. Numbers retain
their source text, every object key remains data, and object key order survives
projection. No serde_json arbitrary-precision feature or private tagged-number
convention is used. The Codec is pinned to a published revision. A bounded
container adapter preserves the reference's duplicate-key behavior (last value,
first key position) and the former 127-container nesting allowance when the
Codec's stricter container parser refuses those shapes. Scalar decoding still
uses the shared Codec except for strings and Python non-finite float constants:
a local adapter admits isolated UTF-16 surrogates and `NaN`/`Infinity`/`-Infinity`
as Python does, without changing shared Codec admission. Both values and object
keys retain those units. Unused fields cannot discard a family.
JSON uses `ensure_ascii=False`; an emitted isolated surrogate fails strict UTF-8
output with exit 1 and no stdout. Text has the same failure for rendered strings.
Native stderr summarizes `UnicodeEncodeError` instead of Python's traceback;
this declared diagnostic difference affects stderr log readers.

Number spelling deliberately differs for literal JSON consumers: original tokens
are retained in JSON output where Python rewrites decoded values. Examples are
`1e2` versus `100.0`, `-0` versus `0`, `1.234567890123456789` versus
`1.2345678901234567`, and `1e-400` versus `0.0`. Family keys and rendered string
fields use Python's decoded `str()` identity so decoded-equal numeric `repo`
values resolve and replace identically to the reference.
Exact large integers and recursive object key order remain preserved.

String storage is shared with the audit front through the pinned
`python-codepoints` crate. It stores Python's complete code-point sequence,
including isolated surrogates. Equality, ordering and hashing use that sequence;
observer-source sets therefore use Python code-point order. There is no implicit
replacement-character analysis view. The optional UTF-8 view is available only
for scalar strings. Windows paths preserve UTF-16 units, and path-suffix regex
selection uses the shared checked code-point adapter. The strict Codec's own
admission remains unchanged.

Arguments and the optional index environment value enter through OS strings.
On Windows, UTF-16 units become complete Python code-point strings; an explicitly
named non-scalar index reaches the same strict output failure as the reference.
Data-dependent suffix-matching errors propagate as clean command errors.

```text
cargo test --locked
cargo build --release --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

This repository is the canonical owner of the `artifact-route` (`route`)
implementation and routing contract. Machine launcher wrappers in
`machine-tools` invoke an installed `route` executable and do not define an
independent implementation; this repository builds the binary at
`target/release/route` (with `.exe` on Windows) and does not switch or install
an existing launcher itself. Source behavior is derived from `machine-tools`'s
historical `route.py` at revision `29a234c3c5da37341c51cfff030b910055091924`.

## Semantic Quality Controls

This repository tracks architectural layer boundaries, hotspot scores, circular dependency counts, lint suppression hygiene, and write-target isolation with a semantic profiler via `semantic-profile.json` and `semantic-baseline.json`.

To verify all declared architectural budgets and compare against the committed baseline, run the profiler's `check` command from the repository root, where `PROFILER` is the semantic profiler executable:

```text
PROFILER check . --require-profile --base semantic-baseline.json
```

`tools/verify.py verify` runs this check as its profile step and takes the executable from `ROUTE_VERIFY_PROFILER`.

CI (`.github/workflows/ci.yml`) enforces `[lints]` via `cargo clippy --locked --all-targets -- -D warnings`, runs `cargo test --locked`, enforces the zero-SQLite dependency policy, and validates `semantic-profile.json` and `semantic-baseline.json` invariants on every push and pull request.
