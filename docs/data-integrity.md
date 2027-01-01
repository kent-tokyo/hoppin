# Lost and duplicated rows: what Hoppin does about them

English | [日本語](data-integrity.ja.md)

A load that stops half way, runs twice or meets an unexpected file can leave
rows missing or written twice. This page lists the situations Hoppin handles,
what to use for each, and what was checked with formal methods.

Formal methods here means two things: [TLA+](../formal/tla/README.md) (and,
for two designs, [Quint](../formal/quint/README.md)) model checking of the order of steps (what happens on a stop, two runs at once, a
retry), and [Lean 4](../formal/README.md) proofs of calculations compared with
the program's answers. They check the design of these parts, not the whole
engine. Read [the limits](#limits) with them.

## By situation

| What can go wrong | What to use | Checked by |
|---|---|---|
| An incremental load stops and loses rows, or writes them twice | [`--atomic-incremental`](recoverable-runs.md#atomic-database-incremental-runs) | TLA+ `AtomicIncremental`, Quint [atomic](../formal/quint/README.md) |
| An ordinary [incremental load](pipelines.md#incremental-loads) moves its saved position past rows that were not written | On by default; use an upsert output | TLA+ `Checkpoint` |
| An incremental load reads rows again, or skips rows added later with the same value or a NULL | On by default; give [`incremental-key`](pipelines.md#incremental-loads) to tell equal values apart | Lean 4 [checkpoint](../formal/checkpoint/README.md) |
| Grouping, joins or `unique` count two different keys as one | Pipeline execution | Lean 4 [keys](../formal/keys/README.md) |
| A stopped database load is resumed twice and writes twice | [`--recoverable` and `--resume`](recoverable-runs.md) | TLA+ `Recovery`, Quint [recovery](../formal/quint/README.md) |
| Two people correct the same rejected row and both rows get in | [`rejects replay`](recoverable-runs.md) | Quint [corrections](../formal/quint/README.md) |
| A staged Snowflake replacement stops and leaves half old, half new data | The [staged replacement](hop-snowflake-migration-safety.md) workflow action | TLA+ `SnowflakeReplace` |
| A period replace deletes rows outside the chosen months, or a second run changes the result | [`hoppin replace` / `hoppin db load`](period-replace.md) | Lean 4 [period](../formal/period/README.md) and [replace](../formal/replace/README.md) |
| A month with no file has its data deleted | `--on-missing` (default `skip`) | Lean 4 [missing periods](../formal/missing/README.md) |
| One scheduled time starts twice, or is skipped with no record | `hoppin serve` schedules | TLA+ `Scheduler` |
| A step graph writes some outputs although a step failed | Pipeline execution | TLA+ `Graph` |
| Rounding changes an amount | `round` and related functions | Lean 4 [rounding](../formal/rounding/README.md) |
| A written CSV file reads back differently | Pipeline execution | Lean 4 [CSV](../formal/csv/README.md) |
| A join loses or repeats rows | Pipeline execution | Lean 4 [join](../formal/join/README.md) |
| Loading the same input again adds rows twice | `mode = "upsert"` | Lean 4 [upsert](../formal/upsert/README.md) |
| A rate at the limit is judged wrongly | `quality-gate` | Lean 4 [quality gate](../formal/gate/README.md) |
| Values that differ only far behind the decimal point count as one | Pipeline execution | Lean 4 [decimals](../formal/decimal/README.md) |
| A change dated before the current version leaves a `dimension` history that overlaps | On by default; the row is rejected | Lean 4 [dimension](../formal/dimension/README.md) |
| A grouping too large for memory gives other results than one that fits | Pipeline execution | Lean 4 [spill](../formal/spill/README.md) |

Related checks on who may change what, approval and transfer between
environments are listed in [formal/](../formal/README.md).

Besides these, a period replace checks the files before touching the target
(rows outside the period, months with no rows, totals), loads inside one
transaction and records a load history. [`hoppin run --check`](design-check.md)
warns about designs that add rows twice on a retry.

## Values

What Hoppin does with a value it cannot keep as it is. These are checked by
tests, not proofs.

| Value | What happens |
|---|---|
| A number or result that needs more than 28 digits in arithmetic (`calc`, `sum`, `avg`) | The row is rejected or the run stops; nothing is rounded silently. `/` and `avg` round to the places [pipelines](pipelines.md) describes |
| NULL and an empty text in a `dimension` key or tracked column | Two different values (Oracle stores them as one, so they are one there) |
| `"001"` and `"1"` in a text column of a `dimension` | Two different values; number columns compare as numbers |
| A time with more second decimals than the MySQL, PostgreSQL or SQL Server `datetime2` column keeps | The load stops |
| Several rows with the same value and key at the end of an incremental read | The run warns that a later one like them would be missed |
| A SQLite column holding both numbers and text | `hoppin db check --table` warns; a normal run does not |

## How the checks connect to the code

Each check starts from something that must not happen, and is tied to the Rust code it is about:

```mermaid
flowchart LR
    A["A thing that must not happen<br/>lost row, double write, changed value"] --> B["TLA+ model<br/>order of steps"] --> D["Rust tests put the code in each<br/>situation a broken model fails in"] --> F["CI, when the covered code changes"]
    A --> C["Lean 4 proof<br/>calculations"] --> E["Outputs of the Rust code compared<br/>with the proved model"] --> F
```

Where the checks sit on the way of the data:

```mermaid
flowchart LR
    R["<b>Read</b><br/>incremental position: Checkpoint, checkpoint<br/>missing month: missing"] --> T["<b>Transform</b><br/>keys, decimal, join, spill<br/>rounding, dimension, gate<br/>step graph: Graph"] --> W["<b>Write</b><br/>period, replace, upsert, csv<br/>AtomicIncremental, Recovery<br/>SnowflakeReplace"]
    C["<b>Running and control</b><br/>Scheduler, access<br/>Approval, Promote"] -.-> R
```

| Check | Rust code | Tied to the code by |
|---|---|---|
| [TLA+ `AtomicIncremental`](../formal/tla/README.md) | [`hoppin-engine/src/incremental.rs`](../crates/hoppin-engine/src/incremental.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `Checkpoint`](../formal/tla/README.md) | [`hoppin-engine/src/checkpoint.rs`](../crates/hoppin-engine/src/checkpoint.rs), [`hoppin-engine/src/runner.rs`](../crates/hoppin-engine/src/runner.rs), [`hoppin-engine/src/graph.rs`](../crates/hoppin-engine/src/graph.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `Recovery`](../formal/tla/README.md) | [`hoppin-engine/src/recovery.rs`](../crates/hoppin-engine/src/recovery.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [Quint `atomic`](../formal/quint/README.md) | [`hoppin-engine/src/incremental.rs`](../crates/hoppin-engine/src/incremental.rs) | random traces of the model replayed on the `hoppin` command |
| [Quint `recovery`](../formal/quint/README.md) | [`hoppin-engine/src/recovery.rs`](../crates/hoppin-engine/src/recovery.rs) | random traces of the model replayed on the `hoppin` command |
| [Quint `corrections`](../formal/quint/README.md) | [`hoppin-engine/src/recovery.rs`](../crates/hoppin-engine/src/recovery.rs) | random traces of the model replayed on the `hoppin` command |
| [TLA+ `Scheduler`](../formal/tla/README.md) | [`hoppin-server/src/schedule/tick.rs`](../crates/hoppin-server/src/schedule/tick.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `Graph`](../formal/tla/README.md) | [`hoppin-engine/src/graph.rs`](../crates/hoppin-engine/src/graph.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `Approval`](../formal/tla/README.md) | [`hoppin-server/src/approval.rs`](../crates/hoppin-server/src/approval.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `Promote`](../formal/tla/README.md) | [`hoppin-server/src/promote.rs`](../crates/hoppin-server/src/promote.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [TLA+ `SnowflakeReplace`](../formal/tla/README.md) | [`hoppin-engine/src/snowflake_staged_replace.rs`](../crates/hoppin-engine/src/snowflake_staged_replace.rs) | [tests](../formal/tla/tests.txt) for each broken design |
| [Lean 4 `period`](../formal/period/README.md) | [`hoppin-core/src/period.rs`](../crates/hoppin-core/src/period.rs) | comparison with the Rust code |
| [Lean 4 `replace`](../formal/replace/README.md) | [`hoppin-core/src/sql/plan/replace.rs`](../crates/hoppin-core/src/sql/plan/replace.rs) | comparison with the Rust code |
| [Lean 4 `missing`](../formal/missing/README.md) | [`hoppin-cli/src/replace_plan.rs`](../crates/hoppin-cli/src/replace_plan.rs), [`hoppin-snowflake/src/replace.rs`](../crates/hoppin-snowflake/src/replace.rs) | comparison with the Rust code |
| [Lean 4 `checkpoint`](../formal/checkpoint/README.md) | [`hoppin-engine/src/checkpoint.rs`](../crates/hoppin-engine/src/checkpoint.rs), [`hoppin-engine/src/db_step/source.rs`](../crates/hoppin-engine/src/db_step/source.rs) | comparison with the Rust code |
| [Lean 4 `csv`](../formal/csv/README.md) | [`hoppin-csv/src/write.rs`](../crates/hoppin-csv/src/write.rs) | comparison with the Rust code |
| [Lean 4 `keys`](../formal/keys/README.md) | [`hoppin-engine/src/blocking/sort.rs`](../crates/hoppin-engine/src/blocking/sort.rs) | comparison with the Rust code |
| [Lean 4 `decimal`](../formal/decimal/README.md) | [`hoppin-core/src/sql/coerce.rs`](../crates/hoppin-core/src/sql/coerce.rs), [`hoppin-engine/src/expr.rs`](../crates/hoppin-engine/src/expr.rs) | comparison with the Rust code |
| [Lean 4 `join`](../formal/join/README.md) | [`hoppin-engine/src/join/merge.rs`](../crates/hoppin-engine/src/join/merge.rs) | comparison with the Rust code |
| [Lean 4 `spill`](../formal/spill/README.md) | [`hoppin-engine/src/blocking.rs`](../crates/hoppin-engine/src/blocking.rs), [`hoppin-engine/src/spill.rs`](../crates/hoppin-engine/src/spill.rs) | comparison with the Rust code |
| [Lean 4 `rounding`](../formal/rounding/README.md) | [`hoppin-engine/src/funcs.rs`](../crates/hoppin-engine/src/funcs.rs) | comparison with the Rust code |
| [Lean 4 `dimension`](../formal/dimension/README.md) | [`hoppin-engine/src/dimension.rs`](../crates/hoppin-engine/src/dimension.rs) | comparison with the Rust code |
| [Lean 4 `gate`](../formal/gate/README.md) | [`hoppin-engine/src/reliability/gate.rs`](../crates/hoppin-engine/src/reliability/gate.rs) | comparison with the Rust code |
| [Lean 4 `upsert`](../formal/upsert/README.md) | [`hoppin-core/src/sql/plan/merge.rs`](../crates/hoppin-core/src/sql/plan/merge.rs) | comparison with the Rust code |
| [Lean 4 `access`](../formal/access/README.md) | [`hoppin-server/src/users.rs`](../crates/hoppin-server/src/users.rs), [`hoppin-server/src/approval.rs`](../crates/hoppin-server/src/approval.rs) | comparison with the Rust code |

These ties are tests over chosen cases. They do not prove the Rust code.

A few small functions (dates, day numbers, decimal totals, Excel serial
numbers, quoted CSV values) are also checked directly with
[Kani](../formal/kani/README.md), which tries every input within a stated
bound on the Rust code itself.

## Limits

- A model is not the Rust code. Tests and comparisons tie the two together,
  but a proof of a model is not a proof of the program.
- The TLA+ checks cover small cases (a few rows, two or three processes, a few
  failures), not every size.
- The models assume that a database transaction is atomic, a primary key
  rejects a second insert and a renamed state file is whole.
- An ordinary incremental load with an appending output can write rows twice if
  it stops after the output and before the position is saved. Use an upsert
  output or `--atomic-incremental`.
- An incremental load does not read a row added later that sorts before the
  saved position. Use `lookback` for late data.
- An upsert, run again, adds a row with an empty key once more: an empty key
  matches nothing. Filter such rows out or fill the key in.
- Outputs of one pipeline are committed one after another, so a failed commit
  can leave earlier outputs written.
- External effects (REST calls, shell actions, file moves) are not covered.
- A real Snowflake account was not used in testing; Snowflake behavior is
  modeled and tested against a stand-in.

## Try the checks

See [formal/](../formal/README.md) for how to run each one. They run in CI when
the code they cover changes.
