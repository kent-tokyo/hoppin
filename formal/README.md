# Formal verification

Checks of the parts of Hoppin where a mistake would lose, duplicate or change
data, or let the wrong person change a job. What they mean for users, and what
they do not cover, is in [docs/data-integrity.md](../docs/data-integrity.md).

| Directory | Tool | Subject |
|---|---|---|
| [tla/](tla/README.md) | TLA+ (TLC) | Incremental loads, checkpoints, recovery, schedules, the step graph, approval, promotion, staged Snowflake replacement |
| [quint/](quint/README.md) | Quint, Quint Connect | Resuming a stopped run, atomic incremental loads and two corrections of one rejected row, with traces of the models replayed on the `hoppin` command |
| [period/](period/README.md) | Lean 4 | The intervals a period selection covers |
| [replace/](replace/README.md) | Lean 4 | Rows kept and replaced by a period replace |
| [missing/](missing/README.md) | Lean 4 | What happens to a month with no file |
| [checkpoint/](checkpoint/README.md) | Lean 4 | What an incremental load reads next and remembers |
| [keys/](keys/README.md) | Lean 4 | Keys for grouping, joins, lookups and `unique` |
| [decimal/](decimal/README.md) | Lean 4 | Numbers keyed and compared digit by digit |
| [dimension/](dimension/README.md) | Lean 4 | The periods of `dimension` versions |
| [spill/](spill/README.md) | Lean 4 | Grouping that spills to disk |
| [csv/](csv/README.md) | Lean 4 | CSV written and read back |
| [join/](join/README.md) | Lean 4 | How many rows each join type gives |
| [upsert/](upsert/README.md) | Lean 4 | An upsert run twice |
| [gate/](gate/README.md) | Lean 4 | Rate limits of the quality gate |
| [access/](access/README.md) | Lean 4 | Who may view, run, change and approve |
| [rounding/](rounding/README.md) | Lean 4 | The rounding functions of expressions |
| [kani/](kani/README.md) | Kani | The Rust code of dates, totals, 38-digit rounding and sums, quoted CSV values and Excel serial numbers |

Each directory has a `run.sh`. The Lean checks need Rust and elan; the TLA+
check needs Java 11 or later, the Quint check Node.js and Java 17. CI runs them
when the code they cover changes, and the Kani proofs weekly.
