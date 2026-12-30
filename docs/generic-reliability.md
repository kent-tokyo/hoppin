# Generic ETL reliability

[日本語](generic-reliability.ja.md)

Hoppin remains an industry-neutral ETL engine. Domain rules, specialist libraries
and industry-specific UI steps belong in user pipelines or external libraries.
Neither `hoppin-chematic` nor chemistry-specific steps are part of the core plan.
The existing Apache Hop migration goal remains in place. Performance,
Compatibility, Usability, Reliability and Extensibility guide the work below.

## Advanced and temporal lookup

The existing `lookup` step accepts these optional settings. Existing definitions
using `keep = "first"` or the default last-record behavior continue to work.
Use `mode` or `keep`, never both.

| Mode | Result per main row |
|---|---|
| `first` / `last` | First / last matching reference record in input order |
| `all` | One output row per matching reference record |
| `error` | Abort on more than one match |
| `count` | Add only the match count (default name `match_count`); `values` may be omitted |
| `collect` | One JSON array per projected column, stored as string columns |
| `priority` | Lowest `priority` value wins; `priority-desc = true` selects highest; ties retain input order |
| `unique-only` | Project values only when exactly one record matches |

`match-status`, `match-count`, `matched-key` and `match-score` name optional output
columns. Status is `matched`, `unmatched` or `multiple`; count describes all
eligible records before selection. `matched-key` is a JSON array of the selected
reference key values (NULL when no record is selected). `match-score` requires
fuzzy matching. Output column names must be distinct from each other and the
main input. `unmatched = "default" | "skip" | "error"` controls missing matches
and ambiguous `unique-only` rows. Defaults come from the existing `defaults`
setting; collect returns empty arrays and count returns zero. NULL keys retain
Hop stream lookup equality by default; use `nulls-equal = false` for NULL keys
that must never join.

A temporal lookup adds `as-of` (main event column), `valid-from` and optionally
`valid-to` (reference columns). It compares timestamps after date conversion and
keeps the original projected values and types. Intervals are **start-inclusive,
end-exclusive**; a NULL end is unbounded. A NULL start, invalid timestamp or
non-increasing interval fails. A NULL event has no match. Overlapping intervals
within each reference key/version fail before held rows are released, unless
`allow-overlaps = true` explicitly delegates ambiguity to the selected mode.
Without `valid-to`, the latest start at or before the event is selected (as-of
join); equal latest starts still participate in the ambiguity policy.

`memory` retains its existing role as the early main-row spill threshold.
`reference-memory` independently bounds the estimated reference-index state
(default 256 MiB) once any of the settings above is used. It fails with a
diagnostic rather than growing indefinitely. A lookup without them keeps only the
projected values and has no such limit, as before.
Legacy first/last/count paths retain one record and an exact duplicate count per
key. Other modes retain candidates within that budget. For large ordinary joins,
continue using the existing spilling `join` implementation.

Run the self-contained example with:

```sh
hoppin run fixtures/reliability/temporal.hoppin.toml
```

Its three output prices are 100, 120 and 150. Output paths are relative to the
pipeline file.

### Temporal interchange acceptance

The [acceptance corpus](../crates/hoppin-engine/tests/temporal_interchange.rs)
checks typed leap dates, nine-digit timestamp fractions, half-open boundaries,
unordered masters, open ends, NULL events, invalid/overlapping periods and
ambiguity at the latest as-of start. Matching uses normalized timestamps while
projected original columns retain their declared types and values. A NULL
`valid-from` or a non-increasing period is invalid; a NULL event is unmatched
and follows the configured unmatched policy.

`Timestamp` has no time zone. Offset-bearing text is rejected rather than
silently losing its offset. Normalize **both** streams to the same timeline,
for example `zoned_time('UTC', event_time)` and `zoned_time('UTC', valid_from)`
in `calc` steps before lookup. Preserve NULL upper ends when normalizing. The
corpus distinguishes `2026-11-01T01:30:00-04:00` from the repeated
`01:30:00-05:00` after the US daylight-saving transition: they are 05:30 and
06:30 UTC. Normalizing to an ambiguous local wall clock would lose that
distinction. Year-first, Japanese-era and supported Hungarian date text is
accepted; ambiguous day/month-first text needs explicit parsing upstream.

The interchange check compares identical prices from CSV, a real SQLite table
(with an explicit absolute connection URL), synthetic OOXML workbooks using
both the 1900 and 1904 date systems, and a checksum-pinned typed reference
snapshot. It verifies leading zeros, exact large Decimal prices, NULL upper
ends and projected Date columns. The spreadsheet test checks date cells, not
nanosecond fidelity: Excel numeric date/time precision and input connector
precision still apply. It is not desktop Excel or live Snowflake acceptance.
An invalid master also prevents a parallel CSV branch from publishing.

## Quality gates and cross-column checks

`quality-gate` holds main rows until all rules pass, spilling to disk when needed.
Rules have a unique `name`, a `metric`, decimal-text `min` and/or `max`, and
`action = "error" | "warn" | "hold"` (default error).

| Metric | Settings and meaning |
|---|---|
| `row-count` | Number of input rows |
| `null-rate` | `columns`; fraction of rows with any listed column NULL |
| `duplicate-count` | `columns`; repeated composite keys beyond their first occurrence |
| `failure-rate` | `condition`; fraction where the existing expression engine returns false |
| `sum` | One name in `columns`; exact decimal total, ignoring NULL |

Rules used by more than one pipeline can live in their own file, with a
`version` of their own:

```toml
# rules/orders.toml
version = "2"

[[rules]]
name = "no missing ids"
metric = "null-rate"
columns = ["id"]
max = "0"
```

The step says `rules-file = "rules/orders.toml"` (relative to the pipeline)
instead of `rules`, and may say `rules-version = "2"` to fail when the file is
another version. A version string does not notice an edit that keeps it, so
`rules-sha256` can pin the file's content (`sha256sum rules/orders.toml`). The
quality report carries `rules_version` and `rules_sha256`.
An approval of a held result covers the rules themselves, so changing the file
asks for a new one.

Rates are fractions: `max = "0.01"` means 1%. Cross-column constraints use
expressions such as `start <= end` or `debit = credit`. Combine lookup's
`match-count` with `condition = "match_count > 0"` for referential integrity and
unmatched-rate thresholds. A previous-period baseline can be provided through
ordinary pipeline parameters and a calculated absolute minimum/maximum.

An error withholds downstream rows. Warn releases them with a JSON rule report
in `report-column` (default `quality_report`). In `hoppin serve`, Hold records an `awaiting-review` run with its failed metrics
and withholds outputs. The Approvals page lets an administrator record a reason
and approve/resume or reject it. With named users, another administrator must
review the run; local single-user mode permits its operator to decide. See the
quality-review lifecycle below. CLI/library runs without a review context retain
the `approval required` diagnostic.
A failed run uses the runner's existing deferred output commit/rollback path;
this does not make earlier external side effects transactional. Use the gate
before side effects, and `fail-on-rejected = true` when any rejected row must
prevent publication. See [the runnable example](../fixtures/reliability/quality.hoppin.toml).

Distinct-key state is bounded by `memory`, separately from row spilling. Decimal
checks use exact addition/multiplication and refuse unrepresentable precision;
they never switch money comparisons to binary floats. Arithmetic currently uses
the existing engine's 96-bit decimal representation (up to roughly 28 significant
digits); larger values fail explicitly.

## Schema contracts and drift

`schema-contract` declares `columns = { id = "string", amount = "decimal(18,2)" }`.
Columns are matched by name and emitted in contract-name order (sorted names),
so changed source ordering is harmless. Missing required columns fail with the
existing nearest-name suggestion. Names in `optional = ["note"]` may be missing
and are filled with NULL. Extra columns fail unless `allow-extra = true`, which
keeps them after the contracted columns and reports them as additions.

Type changes fail unless `cast = true`; row conversion failures are rejected.
`max-length = { id = 12 }` rejects oversized values to the normal error route.
The `report-column` JSON lists reordered, converted, missing-optional and added
columns. Rename suggestions do not automatically rename data. This checks the
stream schema after a reader; it does not change the existing Excel sheet/header
detector.

The CSV and Excel file-check pages can save **input schema contracts** in the
server's persistent history database. A contract contains structure metadata
(names, inferred types, numeric/length bounds, format, sheet names and header
position), not cell values. The source name is a label; it is never opened by the
contract API. Choose another saved contract explicitly when next month's filename
changes. Baselines are never automatically replaced.

Saving creates an immutable numbered version. An update supplies the version it
was based on; concurrent/stale updates return HTTP 409. Previous versions remain
readable through `GET /api/schema-contracts/{name}?revision=1`. List, read, save
and compare require administrator access (or the existing local/token access
mode without named users). History retention of run records does not prune
contract versions. Back up the history database to retain them.

Comparison reports reordered, added, missing, renamed-candidate, type, numeric
precision/scale and length changes, along with format, sheet and header movement.
A required missing column or explicit length-limit violation is an error; optional
missing columns and allowed additions are warnings. A name candidate is advisory,
not a declared rename. A type change with conversion enabled is a warning until
all-row runtime conversion validates the values. Sheet suggestions and header
candidates require confirmation before rereading Excel. Header candidates match
at least 60% of baseline names, combine up to 20 header rows, and inspect only the
existing top-left preview grid. No candidate means manual selection is needed;
it does not prove that a sheet/header is absent elsewhere.

“Compare and use contract” attaches the selected **version's embedded settings**
to “Make a pipeline”. It inserts `schema-contract` and enables `fail-on-rejected`.
The pipeline therefore runs independently of future catalog changes or server
availability. CSV text is converted to the whole-file inferred target types by
default; IDs inferred as text retain leading zeros. Decimal declarations use a
conservative precision that accommodates the observed integral and fractional
extremes; values beyond 38-digit declarations stay text. Maximum observed length
is a warning, not a business limit, unless explicitly selected as a limit when
saving. Use the normal error route to isolate invalid rows, or retain the generated
fail-on-rejected policy to fail publication on transactional/atomic outputs.
Known immediate side effects are rejected before execution when fail-on-rejected is enabled.

API: `GET/POST /api/schema-contracts`, `GET /api/schema-contracts/{name}` and
`POST /api/schema-contracts/{name}/check` (revision, current snapshot, optional
raw header grid). List returns the 200 latest contract heads; direct reads can
retrieve other names/versions. Snapshots accept 1–2048 unique bounded column
names; stored metadata is limited to 1 MiB. Candidate grids are limited to 256
rows, 16,384 cells and 1 MiB of cell text, and rename suggestions share a bounded
edit-distance work budget. Exhausting the advisory budget never skips required
column/type/length checks.

## Profiling

`profile` consumes an arbitrary stream and emits one JSON report in a `profile`
string column. `sample-size` defaults to 10,000 (1–1,000,000); samples also have a
256 MiB estimated storage cap. It records rows seen, rows sampled and `complete`.
`sampling = "first"` is the default. `sampling = "reservoir"` reads the entire
stream and selects a uniform reservoir with a reproducible `seed` (default 42).
The same seed, ordered typed rows and settings produce the same sample. This
is sampling for analysis, not a security random generator. The JSON report records
the method, requested sample limit, seed (a decimal string to preserve all 64 bits
in JavaScript) and `memory_limited`. If the row-storage cap prevents an insertion
or replacement, the report is incomplete and must not be treated as uniform.
The cap covers estimated stored rows, not total process RSS or statistics working
memory. Empty data never yields a primary key candidate.

The report includes inferred types, NULL rate, non-NULL distinct ratio,
duplicate-row count, candidate keys, numeric min/max/mean/population standard deviation,
lower quartile/median/upper quartile, ten equal-width numeric intervals, the ten
most frequent typed values and exact sample NULL/distinct/other counts, whitespace, leading-zero
risk, normalized spelling variants, mixed character widths, mixed date formats,
numeric contamination and potential IQR outliers. Findings are heuristics, not
business-rule validation. Referential integrity needs an explicit reference and
lookup/gate; profiling cannot infer an absent reference table. All-NULL columns
have unknown inferred type. Candidate keys require no sampled NULLs or duplicates
and must be validated against all rows before being used as keys.

Numeric summaries and interval boundaries are approximate `f64` display values;
they are not exact decimal reconciliation. Quartiles select the lower sample order
statistic at `floor((n-1)*q)`; the median averages the two central values for
an even sample. Constant data has a single interval. Intervals include
the lower bound and exclude the upper bound except for the last interval, which
includes the maximum. Frequencies exclude NULL and count exact typed values;
long displayed labels are shortened to 128 Unicode characters with a truncation
flag, without merging different values that have the same displayed prefix.
The report includes sampled values in these frequency labels: handle the output
as input data when it contains confidential information.

CSV and Excel upload previews display the same report and an expandable distribution
view in all five UI languages. The default first-row analysis uses the existing
200-row table sample. File checks can explicitly request 1–10,000 analyzed rows,
choose first/reservoir and enter the seed. Reservoir analysis continues to the end
of the selected input; the visible table still contains only the first 200 valid
rows. The whole-file inspection is separate and retains its original counts.
HTTP query keys are `profile_sampling`, `profile_size` and `profile_seed` on
`POST /api/inspect` and `POST /api/excel`. Invalid options fail before the upload
is read. For pipelines, for example:

```toml
[[steps]]
name = "sample distribution"
type = "profile"
sample-size = 10000
sampling = "reservoir"
seed = 42
```

These summaries describe the sample; rare violations and candidate-key failures
elsewhere can be missed. Use explicit all-row quality gates, reference lookups and
reconciliation for acceptance decisions. Profiling never rewrites input values.

To follow a profile from run to run, keep each run's report (for example
`file = "reports/profile-${run_date}.csv"` on the output after `profile`) and
compare them, oldest first:

```sh
hoppin profile-trend --max-null-increase 0.01 --max-row-change 0.2 reports/*.csv
```

It prints rows, types, NULL and distinct rates for each run. With a limit, it
exits 2 when a NULL rate rose or the row count moved by more than that between
two runs, or a column disappeared; `--fail-on-type-change` does the same for an
inferred type. A rise equal to the limit is within it (rates are compared
exactly, from the counts). A report without NULL counts is an error, not 0%, a
file holds one report, and a sampled report is marked with a warning
(`--require-complete` makes it exit 2). `--require-dataset` refuses a report whose
`profile` step names no `dataset`, and `--json` gives each run's `dataset`. A column with no sampled rows cannot be
compared and counts as beyond the limit. A column that appears twice in a
report is an error. Give the `profile` step `dataset = "orders"` and reports of
different datasets are not compared
(`--json` for machines).

## What a master change affects

Before loading a new master, `diff` it against the old one and join the rows
that are not `identical` to the data that uses the keys:

```toml
[[steps]]
name = "old master"
type = "csv-input"
file = "master-old.csv"

[[steps]]
name = "new master"
type = "csv-input"
file = "master-new.csv"

[[steps]]
name = "compare"
type = "diff"
reference = "old master"
compare = "new master"
keys = ["code"]

[[steps]]
name = "changes"
type = "filter"
condition = "flag != 'identical'"

[[steps]]
name = "orders"
type = "csv-input"
file = "orders.csv"

[[steps]]
name = "affected"
type = "join"
left = "orders"
right = "changes"
keys = ["code"]

[[steps]]
name = "report"
type = "csv-output"
file = "affected-orders.csv"

[[hops]]
from = "old master"
to = "compare"

[[hops]]
from = "new master"
to = "compare"

[[hops]]
from = "compare"
to = "changes"

[[hops]]
from = "orders"
to = "affected"

[[hops]]
from = "changes"
to = "affected"

[[hops]]
from = "affected"
to = "report"
```

Each output row is an order whose product was changed, added or deleted,
with the flag beside it. A `group-by` on `flag` gives the counts.

## Reconciliation

`reconcile` takes a second input named by `from` and emits report rows, one per
entry in `metrics`:

```toml
metrics = ["count", "sum:amount", "distinct-count:customer", "null-count:amount", "duplicate-count:id"]
tolerance = { "sum:amount" = "0.01" }
relative-tolerance = { "sum:amount" = "0.0001" }
action = "error"
```

Both inputs must have the named columns. Absolute and relative tolerances are
nonnegative; the allowed difference is the larger of the absolute tolerance and
`abs(input) * relative tolerance`. The second input is compared with the first;
the reported difference is output minus expected input. Fractions use decimal
text. Composite distinct/duplicate keys use comma-separated column names; NULL
is a distinct key value. Duplicate count means records beyond the first per key.
Count starts at zero, sum ignores NULL, and empty streams still produce metrics.

`excluded-rows` subtracts explained exclusions from expected count only and
requires `exclusion-reason`. Other metrics must already reflect the intended
exclusions. Reports contain `metric`, `input`, `output`, `difference`, `tolerance`,
`status` and `exclusion_reason`. Error/hold withholds reports on mismatch; warn
emits warning rows. Compare actual destination reads in a subsequent pipeline
when verifying a committed load. Within a single graph, all deferred outputs
commit only after reconciliation succeeds; connect the comparison to the exact
stream being staged, not a separate approximation. A report alone does not
verify an unobserved remote table.


Use `excluded = { count = "1", "sum:amount" = "-10" }` to explain aggregate
adjustments, together with a nonempty `exclusion-reason`. The expected output is
`input - excluded`. A removed negative refund therefore increases the expected
remaining sum. Count/cardinality adjustments must be nonnegative integers and
cannot exceed the input metric; sum adjustments may be signed. The existing
`excluded-rows` shorthand remains available for count, but cannot be combined
with `excluded.count`. All adjustment/tolerance names must be declared metrics;
1–128 distinct metrics are accepted. A mismatch message includes every failed
metric with its input, excluded amount, expected output, actual output, difference
and tolerance. Decimal/precision errors stop validation immediately.

Report columns retain `metric`, `input`, `output`, `difference`, `tolerance`,
`status`, `exclusion_reason` and append **`expected`, `excluded`**. The input
remains unadjusted in the report. The runnable
[explained refund example](../fixtures/reliability/reconciliation.hoppin.toml)
produces count and amount reports. This is an explicit declaration of reviewed
exclusions; Hoppin does not invent explanations for lost rows.

### Validate staged database outputs

`db-output` accepts `sum-columns = ["amount"]`. Columns must be distinct input
columns with integer/decimal target types. The load checks source totals against
staged values before preparing publication. Plain appends switch from the direct
path to a staged load only when this option is selected; existing default load
behavior is preserved. Key-based writes also check their staged source totals.
For full replacement (`truncate = true`), target row count and sums are checked
again **after inserting but before COMMIT**, so a trigger changing amounts or
removing rows causes rollback. A failing reconciliation branch also prevents
prepared database and file outputs from committing.

Snowflake's ordinary bound-insert and S3/COPY output paths capture exact source
totals and validate the staged row count/sums before updating the destination.
Full replacement and `replace-by` replacement additionally check the resulting
target rows/sums within the replacement scope before COMMIT. Integer/NUMBER
metadata is required for configured sums; floating-point target types and typed
floating-point source values are rejected by this path. Checks are not bypassed
by Snowflake SQL pushdown. The separate pre-uploaded manifest replacement action
retains its existing validation; `sum-columns` belongs to `db-output`.

Append and key-based write checks establish the staged input totals; they do not
assert that the entire destination equals that input (which may coexist with or
update existing records). Use an explicit target query and `reconcile` for a
whole-destination business comparison. Source totals use the existing bounded
exact decimal accumulator (signed 128-bit units and up to 30 fractional places);
unsupported totals fail. Relational checks follow the existing backend comparison
rules: notably SQLite stores decimals as floating point and compares rounded
values at six fractional places. Use a decimal database for stricter precision.

Local acceptance covers actual SQLite staging, replacement, invalid values,
trigger-modified amounts/row counts, and reconciliation withholding both DB and
report outputs. The same database-output case is included for configured
PostgreSQL/MySQL/MariaDB/SQL Server/Oracle integration test URLs. Snowflake SQL and
source-total validation are tested with controlled executor responses. **Live
Snowflake account acceptance is deferred at the user's request**; these local
checks do not establish real-account COPY/session behavior.

## Matching, reference versions and lineage

`fuzzy-threshold = 0.8` enables Unicode scalar Levenshtein similarity on string
keys (minimum component score for composite keys). Only the highest-scoring
eligible group(s) above the threshold participate; equal scores stay ambiguous.
`first`, `last`, `all`, `collect` and priority ties use actual eligible reference
input order, including streams whose source row numbers restart. The compact
first/last/count/error/unique-only paths retain an exact match count without
keeping all duplicate reference records.

Use **`block-by = ["country"]`** to compare only candidates with exactly equal
blocking values. Different names are supported with
`block-by = { country = "region" }` (main → reference); an ordered list of pairs
is also accepted. Blocking is an explicit restriction: matching names in another
block are not examined. Normalize blocking values in preceding steps when desired.
`fuzzy-normalize = true` optionally trims outer whitespace, normalizes character
width and lowercases comparison keys. Projected values and `matched_key` retain
the original reference data. NULL and empty text are distinct; with
`nulls-equal = false`, NULL comparison or blocking keys do not match.

Each block may contain up to 10,000 distinct normalized reference keys. The whole
reference can exceed that number, subject to the configured `reference-memory`
limit. A normalized exact hash hit bypasses the edit search. At threshold 1, only
hash equality is needed, so the per-block key limit does not apply; the memory
limit still does. Comparison keys are limited to 4,096 Unicode characters before and 512 after
normalization, composite serialized blocking keys to 64 KiB, and edit work to
four million matrix cells per main row. Exceeding a limit reports an error rather
than returning partial candidates. Fuzzy and temporal matching remain separate
steps.

### Candidate clustering

`fuzzy-cluster` retains every input row and adds `cluster_id`, `cluster_size` and
`cluster_key` (configurable with `cluster-column`, `size-column`, `key-column`).
Declare 1–16 string `columns`, optional exact `block-by` columns (up to 32),
`threshold` (default 0.8) and optional `normalize = true`. The latter uses the same
case/width/outer-space normalization as fuzzy lookup. The output is a proposal
for inspection or later quality rules; the original fields remain unchanged.

Clusters are **connected components** of qualifying pairs inside each exact
block. For example, `aaaa` ↔ `aaab` and `aaab` ↔ `aabb` at threshold 0.75 link all
three, even though `aaaa` and `aabb` have similarity 0.5. A late bridging record
can join previously separate components; all final IDs/counts are emitted after
the input ends. `cluster_id` is the earliest input ordinal in the component,
`cluster_size` counts all its rows including duplicates, and `cluster_key` is the
JSON key of that first original row. IDs are reproducible for the same ordered
input, not permanent master IDs across reordered or edited deliveries.

NULL comparison or blocking keys are singleton candidates by default.
`nulls-equal = true` permits NULL keys to group with NULL, while NULL and empty
text remain distinct. Exact normalized duplicates use a hash index; nonexact
comparisons share the original/normalized character, 10,000-key/block and four-million-cell/row
bounds above. At threshold 1 the exact index alone is used. Work/size/memory
limits fail explicitly. Any clustering row error withholds the final dataset,
including when that row has an error hop, because incomplete components could
mislabel other rows. Validate/filter known invalid records before clustering
when they should be excluded.

`memory` defaults to 256 MiB, divided equally between the estimated candidate
index and buffered rows; rows spill through the existing temporary-run lifecycle.
A row larger than the buffer share, or an index larger than its share, stops the
step. This controls estimated state, not a hard process-RSS ceiling. Spilled rows
are replayed in original order after component resolution. The
[runnable candidate example](../fixtures/reliability/clustering.hoppin.toml)
shows a late bridge and a separate exact block. The editor can preview the
metadata and trace its comparison/blocking dependencies; preview clusters cover
only previewed rows, so execute the full pipeline before relying on their sizes.

`version-column` plus `reference-version` pins a reference subset before indexing
and period validation. Use immutable master files and existing input hash checks
to pin the actual content as well as its label. This selects a version within an ordinary input. For immutable files, use the
[managed catalog and pinned snapshots](#managed-reference-versions-and-execution-provenance).
The existing column-lineage API now traces
lookup keys, temporal columns, priority, version and matching metadata, as well
as the new quality and conversion steps. The definition's version/history stores
the transformation settings; runtime row-by-row provenance storage is not added.

## External UDF batches

`external-udf` has a transport-neutral, ordered JSON contract. Select input
`columns` and declare output column names/types in `outputs`. Outputs are ordered
by sorted name. Batch size defaults to 128; set 1 for row calls. `timeout-ms`
defaults to 30,000 and `max-bytes` to 8 MiB. Both are mandatory positive limits
when overridden. Responses must contain exactly one scalar result tuple per
input row, in order; malformed responses, arity/type errors and size/time failures
stop the run. No request is retried automatically because external side effects
may already have happened.

Request: `{"protocol":"hoppin-udf-v1","columns":["name"],"rows":[["ＡＢＣ"]]}`

Response: `{"rows":[["ABC"]]}`

For REST, set `transport = "rest"`, an HTTP(S) `url`, and optional `headers`.
Credentials are never repeated in transport errors. Redirects are not followed.
For trusted programs, set `transport = "process"`, an absolute `program`, and
`arguments` containing the literal `{input}` argument. Hoppin replaces that one
argument with a private JSON input-file path; the program writes its JSON response
to stdout. It runs in a private temporary directory with a cleared environment
plus only explicit `environment` entries. Both output pipes are bounded. No
shell is inserted and row values never become command arguments.

[The Python example](../fixtures/reliability/normalize.py) uses only the standard
library; users may import their own libraries in their own execution environment.
Process execution is trusted code, not an OS sandbox. It remains excluded from
local previews, untrusted editor changes and `fail-on-rejected` atomic runs.
Explicit environment and argument values are masked from AI/non-admin views.
Hoppin does not embed Python; user libraries run in the specified environment.
Rust users can also implement the public `Transform` trait or use the
trusted native plugin lifecycle below.

### Embedded WASM batches

`transport = "wasm"` uses the same typed, ordered JSON batch contract in an
import-free [Wasmi interpreter](https://docs.rs/wasmi/2.0.6/wasmi/).
Specify a local binary `module` and mandatory `module-sha256`. The module is read
and verified once during planning, frozen for that run, and instantiated afresh
for each nonempty batch. Guest globals/memory do not persist between batches.
REST/process settings are rejected in this mode. The
[runnable example](../fixtures/reliability/wasm.hoppin.toml) uses a
[212-byte binary](../fixtures/reliability/echo-udf.wasm) reproduced from its
[WAT source](../fixtures/reliability/echo-udf.wat). It appends an echo column and
preserves leading zeros and Unicode. `batch-size = 1` provides row calls.

No host functions or WASI imports are linked, so the guest has no filesystem,
network, process, clock or environment capabilities. Start sections are rejected.
Pure WASM steps are allowed in local previews (the module must be a regular file
under an allowed root), quality-reviewed runs and `fail-on-rejected` pipelines.
They remain excluded from untrusted edits that could replace code/settings.
The module resource is included in usage/dependency discovery, while its digest
is retained in the versioned pipeline definition.

| Bound | Behavior |
|---|---|
| Module | Binary WebAssembly 1 only, at most 8 MiB; verified bytes are compiled |
| Structure | At most 10,000 functions, 4,096 type groups, 10,000 locals per function and 100,000 total locals; Wasmi strict compilation limits also apply |
| Memory | `memory`, 64 KiB–256 MiB; default 16 MiB of linear memory, one memory, one table with at most 4,096 elements, 512 KiB VM value stack |
| Execution | `fuel`, 1–100,000,000; default 10,000,000 per batch across ABI/allocator/run/deallocator calls |
| Deadline | `timeout-ms`; cancellation/deadline checked between bounded fuel resumptions and ABI/host-copy operations |
| Packet | `max-bytes` bounds encoded request/response; escaping expansion is stopped during serialization |

Module verification/eager compilation happens during planning/checking, under
module/structure limits, outside the per-batch deadline. Fuel measures runtime
work, not elapsed time; eager compilation makes the batch allowance independent
of a prior batch's translation cache. Memory is a guest linear-memory cap, not a
whole-process RSS cap: compiled code, typed host rows, JSON and queues are
additional bounded allocations. Input/output schemas allow 1–2,048 distinct
input columns/typed output columns with names up to 4,096 bytes. Any UDF error
poisons that transform: finishing cannot retry a failed batch or publish its
preceding subset.

The freestanding **WASM ABI 1** exports these exact signatures:

```text
memory                                      32-bit linear memory
hoppin_udf_abi() -> i32                      return 1
alloc(length: i32) -> i32                    input pointer
run(pointer: i32, length: i32) -> i64        (output_pointer << 32) | output_length
dealloc(pointer: i32, length: i32) -> ()
```

Signatures are checked while loading; the ABI version function runs before each
nonempty batch. Hoppin writes UTF-8 request JSON into the input allocation and
reads bounded UTF-8 response JSON from the returned range, then invokes the
deallocator. A result wholly inside the input region is supported for in-place
responses and is freed once through the original allocation; other partially
overlapping ranges fail. The whole instance is dropped after each batch or
failure. Trap, fuel, memory, range, row-count, type, deadline and cancellation
failures withhold deferred outputs. The runtime does not recover a partially
processed dataset or retry guest calls.

### Trusted native plugin lifecycle

`transport = "native"` loads a local shared library into a **dedicated Hoppin
child process**, never the engine process. Specify `module`, mandatory
`module-sha256`, exact `plugin-id` and `plugin-version`. The CLI defaults the host
`program` to itself; library/Python embeddings must set an absolute Hoppin CLI
path. Use self-contained libraries or OS-installed dependencies: adjacent
`$ORIGIN`/loader-relative companion libraries are not copied or pinned.

The artifact is bounded to 64 MiB and copied once to a private temporary file
(read-only on Unix). The host verifies that copy's SHA-256, validates ABI v1 and
metadata before initialization, initializes one context on the first nonempty
batch, processes all ordered batches, releases every returned buffer with the
plugin's allocator, and shuts down before file/database outputs can commit.
No guest code runs while planning; an empty run does not initialize a plugin.
A fresh run gets a new worker and context. There are no automatic retries.

The C-layout definitions are [the C header](native-udf-v1.h) and
[the matching Rust types](../crates/hoppin-cli/src/native_udf/abi.rs).
Export `hoppin_udf_plugin_v1() -> const ApiV1*` using the C calling convention.
The header must report ABI 1 and exactly `sizeof(ApiV1)` for the host's OS,
architecture and pointer size. Every callback is mandatory. `metadata` borrows
UTF-8 JSON (`id`, `version`, at most 4096 bytes); `init` borrows UTF-8 JSON
containing `protocol`, `config`, input `columns` and output name/type `outputs`,
returning a non-null context. `process` borrows the usual JSON batch and returns
`Response {status, data}`. Status zero means success. Each response, including
an error/invalid/oversized response, receives exactly one `release` callback.
`shutdown` destroys the context and returns zero on success. Callbacks must not
unwind across the C ABI and must honor pointer lifetimes. Metadata stays valid
until unload; response bytes stay valid until release. Host code never frees
memory allocated by the plugin. See the dependency-free
[Rust cdylib example](../fixtures/reliability/native-echo.rs).

`plugin-config` is a string containing a JSON object, at most 64 KiB. It and
explicit `environment` values are passed privately and masked from AI/non-admin
views; use parameter references for credentials. The worker inherits no process
environment. Its stdout is reserved for framing; plugin stdout breaks the
protocol, and stderr is discarded. Row payloads never become command arguments.
Initialization framing is limited to 1 MiB; request and response packets obey
`max-bytes`. The first batch's `timeout-ms` includes worker startup and init;
each later batch and normal shutdown has its own deadline. Cancellation or
protocol errors stop the process group/job and discard staged outputs. Normal
host-side failures release owned responses and shut down; engine-side JSON/type
failures attempt graceful cleanup for at most 250 ms. Forced termination, crashes
and hostile callbacks cannot guarantee shutdown. A nonzero or hanging shutdown
also prevents publishing all earlier batches.

Native code remains **trusted code, not an OS sandbox**. It can allocate memory,
access files/network, start detached processes or perform irreversible work;
WASM fuel/memory settings are rejected for native transport. Process isolation
contains ordinary crashes and supports bounded calls, but does not authorize
untrusted libraries. Native UDFs retain immediate-side-effect restrictions in
previews, untrusted editing, quality holds and `fail-on-rejected` runs. The engine
contains no foreign pointer operations; only the small CLI host module opts into
unsafe FFI, with explicit ownership boundaries.

```toml
[[steps]]
name = "custom"
type = "external-udf"
transport = "native"
module = "/opt/etl/echo.dylib" # .so on Linux, .dll on Windows
module-sha256 = "${PLUGIN_SHA256}"
plugin-id = "hoppin.echo"
plugin-version = "1.0.0"
plugin-config = '{}'
columns = ["id"]
outputs = { copied_id = "string" }
batch-size = 256
timeout-ms = 30000
```

## Hierarchies and units

`hierarchy` takes `id` and `parent`. The default `mode = "paths"` appends JSON
`hierarchy_path` and integer `hierarchy_depth` (root = 0), one row per input in
input order. NULL parents are roots. Missing parents, NULL/duplicate IDs,
nonfinite keys, cycles and `max-depth` violations fail the dataset. Depth is a
node-count limit (default 100, at most 10,000), so a root fits `max-depth = 1`.
ID and parent columns must have the same declared type.

`mode = "ancestors"` emits one copy of each input row per ancestor, nearest parent
first, with the original full path/depth plus a typed `hierarchy_ancestor` and
integer `hierarchy_distance`. A direct parent is distance 1. `include-self = true`
adds the node first at distance 0; otherwise roots emit no rows. Set
`ancestor-column` and `distance-column` to rename the two new columns. Input order
and original row positions are retained. `max-rows` (default 1,000,000) bounds the
**total expanded ancestor rows**, including self rows. All parent links, cycles,
depths, memory and expansion counts are checked before releasing the first row.
After any input error, finishing cannot publish a preceding subset. The
[ancestor example](../fixtures/reliability/ancestors.hoppin.toml) emits six rows.

The node/index state remains in memory under `memory`; exceeding it fails, with
no disk-backed index fallback. Serialized ID/parent keys are capped at 64 KiB.
Validation uses linear state and output paths are
constructed lazily, rather than retaining every node's full path. The budget also
accounts for traversal/path and one-output-row scratch estimates. Producing all
ancestor rows still costs time proportional to the requested expansion and full
path text. This expands data, not recursively executing pipelines/workflows.

`unit-convert` takes `column`, `into`, `from` and `to`. Symbols are case-sensitive;
only matching dimensions can convert. NULL remains NULL. The editor's built-in
catalog picker shows compatible pairs and exact definitions; applying a pair
clears custom `factor`/`offset` overrides. The same metadata is available through
`GET /api/unit-catalog` and Rust `reliability::units::CATALOG`.

| Dimension | Built-in symbols |
|---|---|
| Length | nm, um, µm, mm, cm, m, km, in, ft, yd, mi, nmi |
| Mass | ug, µg, mg, g, kg, t, oz, lb |
| Time | ns, us, ms, s, min, h, d, week |
| Area | mm2, cm2, m2, km2, ha, in2, ft2, acre |
| Volume | uL, µL, mL, L, m3, cm3, in3, ft3, US-gal, US-fl-oz, Imp-gal |
| Temperature | K, C, °C, F, °F (absolute temperatures) |
| Pressure | Pa, kPa, MPa, bar, atm, psi |
| Energy | J, kJ, MJ, Wh, kWh |
| Power | W, kW, MW |
| Speed | m/s, km/h, mph, kn |

Definitions follow [NIST SP 811 Appendix B.8](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b8)
and [B.9](https://www.nist.gov/pml/special-publication-811/nist-guide-si-appendix-b-conversion-factors/nist-guide-si-appendix-b9).
Exact derived constants retain their defining digits instead of copying rounded
table displays (US gallon = 231 cubic inches; pound = 16 ounces; psi uses standard
gravity). See also [NASA's unit table](https://caps.gsfc.nasa.gov/simpson/ref/unittbl.pdf).
Length/area customary units use the international foot; oz/lb are avoirdupois
mass, and US volume symbols mean liquid measures. U.S. survey and dry-volume
definitions are not selected implicitly. Bare `gal`, calendar months/years, gauge-pressure offsets and temperature
*differences* are not inferred. C/F mean absolute temperatures, not intervals.
Currency still belongs in dated reference lookups.

Conversions use bounded plain decimal inputs (at most 128 text bytes, 38 digits
and 28 decimal places) and exact integer rational arithmetic, with **one final rounding**.
`scale` chooses output places (0–28, default 18), and the output schema is
`decimal(38, scale)`. `rounding = "half-even"` is the default; `rounding = "error"`
fails if the exact result does not fit the chosen scale. Overflow of the declared
precision fails. NULL and signed values are supported; zero is normalized.
This corrects the former mismatch where a repeating division could produce more
fraction digits than the declared output schema allowed. The
[temperature example](../fixtures/reliability/units.hoppin.toml) converts F to C
without rounding the 5/9 coefficient first. Inputs that are already binary floats
retain their original approximation; this does not recover lost precision.

Custom `factor` and optional `offset` remain available as decimal strings with
`output = input * factor + offset`, using the same final scale/rounding rule.
Their dimensional correctness is the caller's responsibility.

## Quality-review lifecycle

A pending quality decision is stored atomically with the run answer in the
existing history database. Pending decisions survive server restarts and normal
run-history retention. Decisions keep the reviewer, time, reason and resumed
run ID. `GET /api/quality-reviews` lists up to 200 entries, pending first;
`POST /api/quality-reviews/{run_id}` accepts `decision` (`approve` or `reject`),
`reason`, and optional `secrets` name/value pairs. These routes require an
administrator. The UI masks re-entered parameters and keeps them only in memory.
Parameters supplied for the original run are retained by name, never by their
secret values; environment variables, saved defaults or re-entry supply them on
resume. Literal embedded credentials are rejected for reviewable runs because
they cannot be restored safely after a restart.

Resume is a **complete revalidation**, not a mid-stream checkpoint: it re-reads
sources, runs the same resolved definition and computes a content-bound approval
proof from every typed input row, row position, schema and gate configuration.
Changing rows without changing counts, changing output locations, or changing
settings requires another decision. Missing original sources fail without
publishing. Only failed `hold` rules can be waived; `error` rules, precision
failures and other runtime failures cannot be approved away. Multiple gates
require separate decisions as they are encountered. No input row values or
credentials are stored in a review request.

A decision is claimed atomically before starting its continuation. Repeated
approve deliveries return the same continuation; conflicting approve/reject
requests cannot create a second run. Each engine review context is single-use.
A decision interrupted while resuming is marked `interrupted` after restart and
is **not automatically repeated**: inspect destination state and use existing
recovery/reconciliation facilities before starting a new run. Pending review is
not an active worker or a held database transaction. Immediate external side
effects cannot participate; use deferred file/database outputs. The new outcome
also appears in run history and Prometheus metrics as `awaiting-review`.

## Managed reference versions and execution provenance

The **Reference data** page imports CSV, Excel and `.hoppin-ref` snapshots into
immutable `(reference, version)` entries. Identical retries return the original
entry and attribution; different content for an existing version returns HTTP
409. Versions are explicit text identifiers, never an automatically moving
"latest". The newest 200 entries are listed, optionally filtered by exact name;
older entries remain accessible by exact name and version. An administrator can
preview, download or create a pipeline pinned to an entry. The catalog and its
values are administrator-only, including in named-user deployments.

CSV imports use the existing reader and keep string columns, including leading
zeros; NULL follows that reader's configured rules. Excel imports use its
existing bounded type inference and reject later incompatible cells or row
widths. For explicit types or other inputs (DB, JSON, REST, etc.), transform the
stream first and save it with `reference-output`:

```toml
[[steps]]
name = "save-master"
type = "reference-output"
file = "prices-v1.hoppin-ref"
reference = "Prices"
version = "v1"
```

This is a deferred atomic file output. Set `fail-on-rejected = true` if earlier
rejected rows must prevent publishing a partial master. The runnable
[save](../fixtures/reliability/reference-save.hoppin.toml) and
[consume](../fixtures/reliability/reference-use.hoppin.toml) examples preserve
leading-zero codes and exact prices. After a successful run, obtain its digest
with `shasum -a 256 prices-v1.hoppin-ref` (or import it into the catalog). Consume
it with `reference-input` before an ordinary or temporal lookup:

```toml
[[steps]]
name = "master"
type = "reference-input"
file = "prices-v1.hoppin-ref"
reference = "Prices"
version = "v1"
sha256 = "${MASTER_SHA256}"
# Optional expected schema; checked against the typed file header:
columns = [{name="code",type="string"}, {name="price",type="decimal(12,2)"}]
```

Names and versions in the input must match the file header. A SHA-256 pin is
mandatory. These steps use local files; moving a definition also requires moving
its snapshot and retaining its digest. Catalog-generated definitions contain the
relative blob path, exact version, digest and expected schema. Changing a catalog
entry or creating a newer version cannot silently retarget such a pipeline.
They can run through the CLI without a catalog service. `version-column` and
`reference-version` still support selecting a subset within an ordinary master.

The NDJSON snapshot format stores a versioned typed header, source row positions,
string representations of scalar values, explicit NULLs and a required terminal
row count. NULL, empty text and leading zeros remain distinct. Decimal digits,
finite floats, booleans, dates and timestamps retain their declared types. Frame
limits include their newline: 1 MiB for headers and 16 MiB per row. Headers allow
1–2048 distinct bounded column names. Failed or unfinished writers cannot publish.
The input hashes the entire file on the same descriptor **before exposing rows**,
then checks its digest, byte length and terminal row count again as reading ends.
This adds two sequential reads and also applies when opening inputs for a check.
Changes detected during the second read fail the run and withhold deferred
outputs. A cached row substitution cannot replace a pinned reference input.

Pipeline/workflow JSON results and persisted run answers contain `references`:
workflow/child scope, pipeline, input step, reference name, version, digest,
bytes, typed columns, rows consumed, `complete` and `verified`. Entries describe
sources actually opened and started, not row-by-row transformation histories.
Full-input validation is claimed only when **both** booleans are true. An early
failure or cancellation retains incomplete provenance; a failure before an input
starts has no consumed-reference entry. Nested `run-each` and workflow reads are
included. Reusing a caller-owned `ReferenceTrace` accumulates its history while
each run's result contains its own group. A run fails before exceeding 10,000 uses
or the estimated 16 MiB trace budget. The editor/library result view and opened
history entries expose the recorded versions. Column lineage can use declared
reference columns without opening data; their source status remains unverified
until the separate runtime validation succeeds.

The catalog stores metadata in the history SQLite database and content-addressed
blobs in `.hoppin/references/blobs/` under the server root. Back up **both** the
database and this directory. Ordinary run retention does not delete versions.
Private directories reject symlinks; Unix blobs are published without replacing
existing files and restricted to owner read access. Hash validation remains the
integrity check when files are copied or permissions change. Uploads are limited
to 512 MiB; snapshots produced by pipelines can be larger. Preview returns at most
100 rows/2 MiB of text with long cells shortened, but validates the whole file.
Concurrent registration is guarded by the database unique key. A crash or a
conflicting registration after blob publication may leave an unreferenced blob;
there is no automatic blob deletion or master-data editing/distribution service.
