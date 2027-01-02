# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.8.45] - 2027-01-02

**Scripts may need a change:** the `javascript` step runs on another engine.
`with` statements now stop the run, and `**` can give another last digit. See
*Changed* below.

### Added

- [Pure Rust, and what is not](docs/native-code.md): which dependencies still
  contain C or assembly, and why.
- Cargo feature `rust-zstd`, experimental: reads and writes zstd with the Rust
  port of the library instead of the C one.

### Changed

- `.xlsx` and `.xlsm` files are read with elixcee 1.11.0 only: Calamine is no
  longer tried when elixcee can't open a file, and the error you see is
  elixcee's. Both readers gave the same cells on 588 test sheets.
  `xlsx-reader = "calamine"` is still accepted and does nothing, and
  `hop import` no longer writes it. `.xls`, `.xlsb` and `.ods` are still read
  with Calamine.
- The minimum supported Rust version is 1.95 (required by elixcee 1.11.0).
- The library features `csv` and `excel` (crates `hoppin-csv` and
  `hoppin-excel`) are pure Rust, dependencies included: they no longer need
  SQLite. `compare-csv --key` sorts the rows itself instead of through a
  temporary SQLite database, and is about 10x as fast at 1M rows (1.1 s
  instead of 11.9 s). Reports are unchanged.
- One cryptography library instead of two: PostgreSQL, MySQL and SFTP
  connections use AWS-LC, as the other connections do, and `ring` is no longer
  built in.
- The `javascript` step runs on quickjs-oxide, written in Rust, instead of
  QuickJS, and takes about a third less time. `with` statements stop the run,
  the wording of some errors differs, `**` can give another last digit
  (`Math.pow` does not), and building with the feature
  `javascript` needs Rust 1.99.
- The command and the Python package allocate memory with stoolap-jemalloc,
  written in Rust, instead of mimalloc. Speed is the same within the noise, and
  peak memory was between 20% lower and 8% higher.
- The container image no longer installs OpenSSL and SQLite packages, which
  Hoppin did not use.

## [0.8.44] - 2027-01-02

**Outputs change:** some outputs of `hop import` differ from 0.8.43, because they
now match Apache Hop's. See *Changed* below before you compare or load them.

### Added

- The web UI shows the layout of a report-style CSV file and makes a pipeline
  that reads it that way.
- `csv-input` takes `structure`, `header-join` and `skip-total-rows`, so
  pipelines read report-style files.
- `--structure` also reads gzip files, columns lined up with spaces, a space as
  the delimiter, spaces after the delimiter and quotes escaped with `\`.

### Changed

- Faster: a `javascript` step reads its script once instead of at every row
  (about 3x as fast at 1M rows), `join` (about 14% faster) and a `sql` step's
  `ORDER BY` (about 17% faster) hold the rows they sort packed. Outputs are
  unchanged. A script that cannot be read still fails at the first row.
- Faster: a `sql` step runs more queries itself: `row_number`, `rank`,
  `dense_rank`, `lag`, `lead` and `sum`, `count`, `avg`, `min`, `max` over one
  window (also filtered by a query around it, as for the top rows of each
  group), `CASE`, `LIKE`, `CAST` and `HAVING`. At 1M rows, most window
  functions take about 20% less time. Outputs are unchanged.

Outputs of `hop import` now match Apache Hop's in these cases:

- Fixed String lengths count UTF-16 units, as Java does (an emoji takes two).
- String fields added by String Operations, Strings Cut, Number Range and Value
  Mapper get the length Hop gives them in a Text File Output that lists no
  fields.
- A Formula result of `TODAY()` declared as a Number is the spreadsheet day
  number, and a Timestamp constant written `yyyy-MM-dd ...` is accepted. Both
  used to reject the row.

## [0.8.43] - 2027-01-01

**Outputs change:** some outputs of `hop import` differ from 0.8.42, because they
now match Apache Hop's. See *Changed* below before you compare or load them.

### Added

- The web UI lists the tables on an Excel sheet and reads the one chosen.
- `hoppin map-columns --history` remembers accepted column pairs
  (`--accept`, `--remember`) and proposes them first.
- `hoppin synth` writes made-up rows shaped like a CSV file, for tests that
  must not carry the real data. See [docs/synth.md](docs/synth.md).
- `hoppin inspect --structure` and `hoppin convert --structure` for report-style
  CSV files: title lines, headers over several rows or repeated, footnotes and
  total rows. See [docs/csv-structure.md](docs/csv-structure.md).
- `hoppin inspect --tables` lists the tables on an Excel sheet with their ranges.
  See [docs/excel-tables.md](docs/excel-tables.md).
- `hoppin map-columns` proposes which column of a file goes to which column of
  a destination. See [docs/column-mapping.md](docs/column-mapping.md).
- `parquet-input` takes `range = { column, from, to }` on an integer or date
  column and skips the row groups that cannot match.
- `hoppin mutate` writes a copy of a CSV file with known faults, to test checks.
  See [docs/mutate.md](docs/mutate.md).
- Date patterns understand `X`, `XX` and `XXX` (ISO 8601 offsets, `Z` for UTC),
  in the machine's time zone like Java, when reading and writing.
- `parquet-output`: `rows-per-file` splits the output into numbered files
  (`{split}` in `file`). `hop import` uses it for Hop's split size and numbers
  files from 1 as Hop does, where it used to write one file and stop.

### Changed

- Fuzzy matching is faster: `lookup` with `fuzzy-threshold` and `fuzzy-cluster`
  prepare each row once and stop a comparison that cannot reach the threshold,
  and `fuzzy-lookup` stops earlier on texts over 64 characters. Matches and
  scores are unchanged.
- `zbus` (D-Bus, for the Linux keyring) is updated to 6.12.0, which fixes a
  deadlock (RUSTSEC-2026-0752).

Outputs of `hop import` now match Apache Hop's in these cases:

- A Text File Output that lists no fields cuts and pads String fields to the
  length they were declared with.
- A lazy CSV input that names its encoding keeps dates as written also when the
  output lists its fields.
- A field referred to in another letter case is found, and the output header
  keeps the spelling it lists.
- A byte order mark that Hop keeps in the first field's name is written back
  into the header.

## [0.8.42] - 2026-12-31

### Added

- ClickHouse, Elasticsearch, OpenSearch and Trino are tested against real
  servers in their own workflow (when their code changes, and weekly).
- Sample projects for moving a Pentaho transformation and for CP932 Japanese
  business data, a Pentaho migration tutorial, and what to do in the Hop
  tutorial when a file does not import.
- A record of the time from installation to the first run.
- The `Performance history` workflow measures each task 11 times, records the
  fastest and slowest run beside the median, and fails, after recording the
  result, when a task is more than 10% slower than in the release before, also
  when measured again (`compare_builds.py --slower`).
- `parquet-read`: reads the Parquet file each row names; `hop import` uses it
  for Parquet File Input fed by file names.
- `db-query`: `first-row` uses only the first row of a query.
- Importing: Database lookup with `<`, `<=`, `>`, `>=` or `<>`; PostgreSQL
  database sequences; a Table input whose hop only made it wait; Mail actions
  that choose only result files Hop never makes.
- `hop analyze`: notes that do not change the result (sorted merge join inputs,
  canvas note styles, an unused transform without effect, the unquoted-output
  advice) no longer keep a file from being *Ready*.
- Tests after a recovery compare every row and column, not only the count; a
  volume that is really full (Linux CI); several `--resume` of one run at once
  (SQLite, PostgreSQL, MySQL).

### Changed

- Rounding 38-digit values and adding two of them are faster.
- Kani proofs cover 38-digit rounding and addition and the carry of `SUM`.
- A Quint model of two `rejects replay` commands correcting the same row,
  replayed on the program. The check that injected bugs are caught runs weekly
  and when the models change.

### Fixed

- `clickhouse-input` stops when a query fails partway. ClickHouse wrote the
  error as one more row, so a query with one text column ended as a successful,
  shorter result with the message in its last row.
- `clickhouse-output` accepts `nan`, `inf` and `-inf` in float columns.
- `elasticsearch-output` writes objects back into `geo_point`, `object`,
  `nested` and similar fields, which the input reads as JSON text. A
  `geo_point` was refused.
- `/` and `avg` of very large or very small quotients (from about 10^15, depending on the divisor) could keep fewer than 10 places, or be rounded twice; they are now calculated with 38 digits.
- Pentaho import: `${Internal.Entry.Current.Directory}` in a transformation's
  file paths, and it and `${Internal.Job.Filename.Directory}` in any job entry
  setting, no longer stop the run with "no value".

### Internal

- Tests run the Snowflake paths against a local stand-in over TLS (Linux only),
  and cover more Java expressions and multi-file inputs.

## [0.8.41] - 2026-12-31

### Added

- Importing: a REST or HTTP client with no hop leading to it makes its one
  request, as in Hop; unfed blocking, lookup and XML-from-field transforms pass
  no rows.

- `csv-output`: `file-column` writes one file per value of a column (`{value}` in
  `file`); `hop import` reads Text file output's file name from a field.

- `csv-input`: `exclude-files` leaves files of a `*` pattern out; `hop import`
  reads Text file input's exclusion mask.

- Importing: a transform that no hop leads to, and that would do nothing in
  Hop, no longer stops the import.

- Importing: Hop's Java expression (Janino) for common expressions
  (`hop_java`); others still need a rewrite.

- Importing: Hop's Unique rows step that sends duplicates to error handling,
  with the same error fields (`UNR001`).

- `scripts/hop_public_projects.py` measures how many real Hop projects import,
  groups why the rest do not, and ranks what to support next.

- `mail` workflow action (SMTP); `hop import` reads the Mail action when it attaches no files. The run report Hop writes into the message is not sent.
- `csv-input`: `file-name-column` and `refuse-text`.
- `xml-input`: attributes of elements above the row (`../@id`, `/root/@id`) absolute attribute paths outside the rows, and `*[name()='x']` steps.
- `hop import`: Text file input with a short file name column; Text file output with a mask on a string field or a `P;-P` number mask.
- `pipeline-each-row` also runs a workflow once per result row, and `hop import` reads Hop's workflow actions set to run for every row.
- `hop import`: Get file names with several folders, Parquet file names with copy and split numbers (one file; the run stops when Hop would start a second), and Text file input with a file name column or an escape character (the run stops at a value that holds it).

- `hoppin run --memory SIZE` (or `HOPPIN_MEMORY`): the memory that the sort,
  join, group by, lookup, append and diff steps of a pipeline share equally.
- The `Performance history` workflow fails, after recording the result, when a
  task is more than 5% slower than in the release before, also when measured
  again (`compare_builds.py --slower`).

### Changed

- A `sql` `JOIN` or `LEFT JOIN` of two tables on equal columns is run without SQLite, and without `ORDER BY` gives the rows in the order of the first table, each with its matches in the order of the second.
- A `sql` query run without SQLite calculates an expression written for several columns once.

- `sort` holds its rows packed, so it uses less memory and sorts faster.
  Outputs and row order are unchanged. On 4 CPUs, sorting 1,000,000 rows by
  three text columns took 0.77 s instead of 1.15 s with 245 MB instead of
  317 MB, by two numbers and a date 0.67 s instead of 1.70 s, and 10,000,000
  rows 8.6 s instead of 13.2 s. Sorts on decimal or float columns, or
  ignoring case, and the sorting inside joins work as before.

### Fixed

- Importing: a CSV row with more fields than declared is read, as Hop does
  (`ignore-extra-fields`), instead of being rejected.

- Importing: lazily converted CSV numbers are written as Hop writes them
  (`1970.0`), and a number without a format has at most ten decimals.

- Importing: a date changed by Select values is written with its mask.

- Importing: a number cell of an Excel input read as String keeps Hop's decimal
  point (`202501.0`; the `text-columns` key of `excel-input`).

- Importing: a field name that begins with a byte order mark (saved by Hop's
  "Get fields") no longer stops the run with "no column".

- Importing: an Excel input whose sheet has no name reads every sheet, as Hop
  does (only the first sheet was read).

- Importing: a Text File Output number field with a decimal symbol and no
  format is now written with that symbol, as Hop does (it was written with
  `.`). A precision without a length, which Hop ignores, is accepted.

- Importing: XML input fields with a repeated name are numbered `name_1` as in
  Hop, and a pipeline with no hops between its transforms imports as one that
  does nothing.

- `hop import` reads an XML field path written as `<xpath>`, which was taken as empty.

## [0.8.40] - 2026-12-31

### Added

- `hoppin verify-migration --report FILE.md` writes a reconciliation report:
  verdicts, row and difference counts and the SHA-256 of the compared files,
  without row values.
- Tests: a full disk (file outputs, sorting, database and recoverable loads),
  and a connection cut followed by killed resumes.
- [What each connector is tested against](docs/connectors.md), and proposed
  1.0.0 criteria in the [roadmap](ROADMAP.md).

### Changed

- `round` (and its variants), `floor`, `ceil`, `abs`, `to_number`, `to_text` with decimals and `power` with a whole-number exponent keep up to 38 digits (they stopped with an error above 28).

### Fixed

- A `--recoverable` or `--resume` run whose database write failed (a full
  disk, for example) reported "the database side stopped" instead of the
  database's reason.
- `--resume` on a directory whose run stopped before its outputs were captured
  says so and what to do, instead of "No such file or directory".
- A load into SQLite that ran out of disk no longer adds "ROLLBACK failed":
  SQLite had already rolled it back.

## [0.8.39] - 2026-12-31

### Added

- `run --check` says for each `sql` step whether Hoppin runs the query itself or SQLite does, and why (`how` in the JSON output).
- `hoppin run --threads N` (or `HOPPIN_THREADS`) sets how many threads a run
  works with; 1 splits no work up and uses the least memory.
  `--step-memory SIZE` (or `HOPPIN_STEP_MEMORY`) sets what sort, join and
  other holding steps keep in memory before writing temporary files (default
  256 MB). Outputs do not change. With 1,000,000 rows on 4 CPUs, `1g` took a
  sort from 1.52 s to 1.18 s and a join from 1.48 s to 1.05 s, with about 100
  and 220 MB more memory.
- `xml-explode`: one row per XML element found in a column, or in the file it names; `hop import` reads "Get data from XML" with a field as its source.
- `run_started()` in expressions; `hop import` reads "system date (fixed)" of Get system data.
- [Kani](formal/kani/README.md) proofs of the Rust code for dates, periods,
  decimal totals, quoted CSV values and Excel serial numbers, run weekly.
- Quint models of `--recoverable`, `--resume` and `--atomic-incremental`
  (`formal/quint/`), whose traces are replayed on real `hoppin` processes: they
  are stopped and killed at the steps of the model, and files, database and
  exit are compared.

### Changed

- 4,080 pipelines are compared with Apache Hop (759 of them run a script); the compatibility report measures public Hop projects on GitHub.
- A `sql` query with `ORDER BY` and a small `LIMIT` that Hoppin runs itself keeps only the first rows of the order instead of sorting every row.
- `+`, `-`, `*`, `/` and `%` in expressions and in `sql`, and `sum` and `avg` of `group-by` and `sql`, keep up to 38 digits (they stopped with an error above 28). Functions such as `round` still read up to 28.

### Fixed

- `hop_js()` given fewer values than its operator needs now says so instead of
  stopping the program.
- A `sql` `SUM` or `AVG` of very many very large decimals could overflow its running total.
- `hop import` takes a Dummy that no hop leads to: no rows come from it, as in Hop. Before, the converted file could not be read.
- CSV files whose rows end with `\r` alone: with a separator of several
  characters or `quoted-empty`, a quoted value at the start of a row after the
  first was not seen as quoted, so it could be split at a separator inside it,
  or an empty one was not marked.
- A date cell past 9999-12-31 in a workbook with the 1904 date system is no
  longer read as a date in the year 10000 or later.
- `--max-change` no longer fails on the smallest 64-bit total.

### Internal

- Tests for more of the file formats, Hop import, the SQL step, definition
  checks and CLI commands.

## [0.8.38] - 2026-12-31

### Fixed

- On MySQL and MariaDB, a `db-query` step with `transaction = true` now refuses
  to write through a view that reads a table without transactions (MyISAM,
  Aria), instead of leaving its rows behind when the run fails.

### Added

- Sample projects in `examples/`: Excel to MySQL (also built through an AI
  client), Apache Hop migration and data quality checks, with expected results
  that the tests compare.
- The READMEs name the MCP Registry entry and the `.mcpb` download, and show
  recorded `hoppin mcp` tool calls.
- Tests: a load into SQL Server or Oracle whose connection is cut leaves no row
  behind, and a run on several CPUs gives the same files, counts and rejected
  rows as on one.

### Changed

- With three or more CPUs, CSV outputs that cannot reject a row (UTF-8, no
  NULL tokens, trimming or validation) turn rows into text on several
  threads, and `sort` prepares its keys on several threads. Files are
  unchanged. With 1,000,000 rows on 4 CPUs, a sort took 1.55 s instead of
  1.79 s, a join 1.28 s instead of 1.42 s and a plain CSV copy 0.46 s instead
  of 0.50 s; pipelines that write many rows use about 15 MB more memory.

## [0.8.37] - 2026-12-30

### Added

- `profile-trend --require-dataset` refuses a report that names no dataset, and
  `--json` gives each run's `dataset`.
- Tests: a database connection cut while loading leaves no row behind
  (PostgreSQL, MySQL), and `scripts/soak.py` checks weekly that the memory of
  `hoppin serve` does not keep growing.
- After each release, the `Performance history` workflow times it against the
  release before on a GitHub runner and adds the result to the
  `bench-history` branch.
- Releases also publish `hoppin mcp` to the MCP Registry as `io.github.kent-tokyo/hoppin`, so AI clients can find it. `hoppin mcp` accepts `--root=DIR` and `--review-dir=DIR` too.
- Each release has a `hoppin-<version>.mcpb` file, which installs `hoppin mcp` in Claude Desktop and other clients without Rust, on macOS, Windows x64 and Linux x64 ([AI clients](docs/mcp.md#install-without-rust)).
- `concat_distinct()` in `group-by` (each value once, ascending), and `hop import` reads Hop's `CONCAT_DISTINCT`.

### Changed

- On machines with three or more CPUs, the first type conversions,
  calculations and filters after an input run on several threads, and CSV
  rows are built there. Output, row order, counts and rejected rows are
  unchanged. With 1,000,000 rows on 4 CPUs, a `calc` pipeline took 0.45 s
  instead of 0.71 s, `filter` 0.40 s instead of 0.53 s and `distinct`
  0.27 s instead of 0.39 s, using about 20 MB more memory. Sorts, joins and
  windows take about as long as before.
- Docs: the [data integrity guide](docs/data-integrity.md) shows which Rust code each formal check covers, with diagrams.
- `fuzzy-lookup` with `levenshtein` is faster on large lookup tables: names
  that cannot be within `max` edits are passed over by the characters they
  hold, and from 5,000 lookup rows the rest are compared on several CPUs.
  20,000 rows against 100,000 names took 2.6 s instead of 35 s on 4 CPUs,
  with the same output.
- `json-block-output` writes each block's file as the block grows instead of
  holding it in memory: one block of 1,000,000 rows peaked at 22 MB instead
  of 147 MB, with the same files.
- The Hop parity test reads the CSV files as CSV (a comma, quote or line break inside quotes is part of the value) and runs the pipelines side by side; 3,090 pipelines are compared.
- The `sql` step runs simple queries over one table (plain columns, calculations, `WHERE`, `GROUP BY`, `ORDER BY`, `DISTINCT`, `LIMIT`) without SQLite, with the same results. On 1,000,000 rows, grouping and `DISTINCT` took less than half as long; other queries gained less, and sorting or calculating can use more memory.

### Fixed

- MySQL / MariaDB: `db-query` with `transaction = true` now stops before writing
  to a table that cannot roll back (MyISAM, Aria), instead of leaving its rows
  behind after a failure.
- An imported JavaScript step sees the columns as Hop's does (`hop-columns = true`): `0` and empty text are true, `===` with a plain value is false, and date comparisons are false. A translated script finds a column equal to itself.
- The `time-limit` of a `javascript` step was ignored when read from a pipeline file and dropped when one was written.
- `hop import` takes a pipeline with no transforms: it makes one that does nothing, as Hop runs it.
- `concat()` takes a separator that holds a quote, written doubled (`concat(name, """")`), so Hop group-by steps that join with `"` run.
- `hop import` keeps the line breaks and spaces of a filter condition's constant; a condition on a line break matched every row before.
- `replace`, `replace-plan` and `db load` now expand patterns such as
  `'data/sales_*.csv'` themselves, as the other file commands do, so quoted
  patterns and Windows shells work.
- A file whose name contains `[` or `]` is read as a file, not as a pattern.

## [0.8.36] - 2026-12-30

### Added

- Import: a warning names the columns a Hop JavaScript uses as true or false, where Hop counts `0` and empty text as true and Hoppin does not.
- A `json-block-output` step, and the import of Hop's JSON Output into files.
- A `neo4j-csv` step, and the import of Hop's Neo4j Generate CSV when its graph comes straight from a Neo4j Output.
- CI now also fails when a command-line option or an HTTP route disappears, or
  a Python default value or return type changes
  ([compatibility](docs/compatibility.md)).
- The test that kills loads and starts them again also runs against PostgreSQL
  and MySQL, weekly with more scenarios.

### Changed

- The `sql` step keeps decimals of up to 38 digits exactly (it stopped with an error above 15). Quotients and averages have as many places as in `calc`.
- The `sql` step loads rows while the next ones are read, and a plain `SELECT ... LIMIT` loads only the rows it can use.
- pgvector upserts imported from Hop send the statements of 500 rows in one
  round trip (the new `db-query` setting `batch-size`, for
  `transaction = true` on PostgreSQL). The written table and the error for a
  failing row are the same. 3,000 rows took 2.5 s instead of 3.1 s on a local
  server with an HNSW index, and 2.8 s instead of 36 s with about 1 ms of
  delay on the connection.

### Fixed

- `javascript` steps give the same last digit of `Math.sin`, `Math.cos` and `Math.tan`
  on every system (macOS differed, also from Hop).
- A function given a value such as `random()` or `uuid()` and reading it twice (`"diff(x)" = "x - x"`) now calculates the value once; it used to draw a new one for each use.
- In a `sql` step, a `random()` value from a subquery or `WITH` is the same wherever it is read. Using the name of such a value twice in one `SELECT` is now an error that says how to write it, instead of two different values.
- Import: the average of a `BigNumber` in Group by is rounded as Hop rounds it (to as many significant digits as the sum), and Calculator's square root of an Integer is rounded to a whole number. The new `avg_hop` aggregate does the former.

## [0.8.35] - 2026-12-30

### Added

- `db-query` with `transaction = true` also works on MySQL and MariaDB.
  Statements that would commit by themselves are refused.
- `dimension` has `trim = false`, which makes leading and trailing spaces of
  text values count.
- `javascript` step: `time-limit` stops the run when the script has taken that many seconds over all rows.
- Web UI: a Hop file with steps that cannot be converted now opens as a
  drawing that cannot be run, with those steps in red dashed boxes and the
  reason for each. Steps with import remarks carry a warning mark, and the
  remarks are shown in the step's settings. The import notes link to the
  output comparison.
- A JavaScript error names the script line, and the editor shows that line.
- Import: Metadata Injection whose rows the pipeline goes on to use is imported, as are injected Table Input settings, Filter rows targets and conditions.
- Import: Hop's Graph Vector Search for Neo4j, Memgraph and FalkorDB becomes a `neo4j-cypher` step. Its new `keep-unmatched` setting keeps the rows that find nothing.

### Changed

- `fuzzy-lookup` is faster: edits are counted 64 characters at a time, candidates that are too long or too short are passed over, and Soundex codes are looked up in an index (2,000 rows against 20,000 Japanese names: 4.6 to 7 times). Matches, scores and their order are unchanged.
- `json-block` no longer copies the finished block, which lowers its peak memory (1,000,000 rows in one block: 314 to 266 MB). The output is unchanged.
- `profile-trend --json` gives the NULL rate that the text output and the limits
  use (from the counts), with `null_count` and `sampled_rows`.
- Imported Hop layouts whose step cards would cover each other are spread
  apart, keeping the arrangement.

### Fixed

- A build without the `javascript` feature (the default of `cargo install`) ran
  a `javascript` step as if it were not there: the run succeeded without the
  step's columns. It now stops with an error, as for `ldap` and `mongodb`
  steps. The wheels and release binaries include the feature and were not
  affected.
- Import: Metadata Injection keeps the settings of the template's fields that are not injected, and reads injected `0` and `1` switches of Replace in string.
- Import: vectors written to FalkorDB are stored with `vecf32()`, as Hop does; before, its vector index did not see them.
- The workflow's variables now reach the pipelines of a `run-tests` action.
- Upsert, update and delete on MySQL and MariaDB index the staged keys, so a target without a key or index no longer takes quadratic time (200,000 rows ran for over 10 minutes).
- A time with more second decimals than a SQL Server `datetime2` or
  `datetimeoffset` column keeps stops the load instead of being rounded.
- `profile-trend` no longer slows down with the square of the column count.
- Import: Group by leaves the distinct count of a group with no values empty, and Calculator percentages with a Number result stay Numbers (`500.0`), as in Hop.
- Import: Group by after a descending or case-insensitive Sort rows gives its groups in that order, as Hop does (they came out ascending).
- Import: a column listed twice in Hop's Sort rows is compared the way its last entry says, as Hop does. Before, rows could come out in another order.

### Security

- `zbus` 6.11.0, which fixes [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740) (the Linux keyring could be cut off or use up memory on one D-Bus message).

## [0.8.34] - 2026-12-29

### Added

- A `sql` step transforms the rows of the step before with a `SELECT` (grouping, joins with a second step, subqueries, window functions). Decimals stay exact: calculations are those of the `calc` step, and a value with more than 15 significant digits is an error instead of being rounded.
- Functions of your own: a `[functions]` section gives an expression a name, to call from `calc`, `filter`, `repeat` and `sql` steps. `function-files` shares them between pipelines. Both can be edited in the web UI.
- [Lost and duplicated rows](docs/data-integrity.md) now says what happens to
  values that cannot be kept as they are.
- The public Python API of each release is recorded and checked in CI, so a
  removed or renamed function or parameter fails the build.
- A new [Faucet comparison](benchmarks/faucet-2026-12-29.md) with 0.8.33.

## [0.8.33] - 2026-12-29

### Added

- `db check --table` on SQLite warns about columns holding more than one type
  of value (numbers and text).
- Incremental loads warn when the key does not tell the last rows apart, so
  rows added later with the same value and key would be missed.
- Web UI: each step has an icon on the canvas and in the step list, by family
  (text file, table, database, filter, join, aggregate, and so on). The map
  of connections uses the same icons, and the empty canvas shows a picture of
  a flow. All follow the light and dark
  themes.
- Hop JSON Input paths that write a key as `['First name']` are imported.
- `json-block` step and Hop's JSON Output into a field: every block of rows becomes one row with the JSON text, keys ordered and text escaped as Hop writes them. Writing the JSON file is not supported yet.
- `db-query` with `execute` can run all rows in one transaction
  (`transaction = true`, PostgreSQL and SQLite), and `run --check` notes
  when rows written by a `db-query` stay after a failed run.
- Hop import of the CrateDB bulk loader, as an insert per row over CrateDB's PostgreSQL protocol (slower than Hop's bulk load). CrateDB has no transactions, so a failed run leaves the rows already inserted. The Hop 2.20 client has no such transform; loads were checked on a real CrateDB.
- Hop import of pgvector upsert, as SQL run for each row. The Hop 2.20 client has no such transform; the tables were checked on a real pgvector server. All rows are committed together when the run succeeds; deleting a document's chunks first, an id field and extra columns are not supported yet.
- Hop import of Avro File Input, Avro Decode and Avro file output. The released Hop 2.20 client lacks these transforms, so outputs were checked with Hop's own integration test workflow, not against a running Hop. A schema file's names are not written, and Avro Decode does not keep the whole record as a column.
- A `text-chunk` step (by characters, paragraphs or Markdown sections), and Hop import of Text Chunker.
- A `fuzzy-lookup` step (Levenshtein distance or Soundex), and Hop import of Fuzzy match with those algorithms.
- A `javascript` step (cargo feature `javascript`, on in released binaries) that runs a script for each row with QuickJS, limited to 256 MB of memory and 10 seconds per row. Hop import uses it for Modified Java Script Value scripts that cannot be converted to other steps. Hop runs them with Rhino, so results can differ; scripts that call Java or Hop internals stay unsupported.
- Hop import: the Fake transform is converted to `calc` with the new `fake(kind)` function (names, books, companies, phone and random numbers, `en` locale). The values come from Hoppin's own lists, so they differ from Hop's.
- Hop import: the Table exists and Columns exist actions are converted to a `row-count` action that reads the table or the columns.
- Hop import: Metadata Injection into Execute row SQL script, including an injected connection name.
- Hop import: Metadata Injection into MongoDB Input, Insert/Update, Get data from XML and Repeat Fields settings.
- 619 more outputs compared with Apache Hop 2.20 (1,221 in all).

### Changed

- Lean 4 checks added for decimals, `dimension` history, grouping on disk, CSV
  round trips, join row counts, upserts and quality-gate rate limits.

### Fixed

- `dimension`: a NULL natural key and an empty one were taken as the same
  member, and so were `001` and `1` in a text column, so one row could get the
  other's technical key or overwrite it. They are now different (Oracle, which
  stores empty text as NULL, still has one member for both). A table whose text
  keys relied on the old matching gets new members.
- Hop import: the formula `POWER` of a blank field is 0, and the calculator's NVL into a String writes a true/false value as Y or N, as Hop does.
- Hop import: an SQLite connection with an absolute database path became a relative one.
- Loading text into a date and time column with fewer decimal places of a
  second than the value rounded it without saying so (MySQL `DATETIME` made
  `23:59:59.7` the next day). It now stops the load, like a rounded amount.
  SQL Server `datetime2` columns are not checked yet and still round.
- A rejected row no longer shows an empty file name (`at , row 2`).
- `dimension`: a change dated before the current version of its key ended that
  version before it began and added one covering older versions. Such a row is
  now rejected.
- `group-by` on disk, `sort`, `join` and `unique-consecutive` took `-0.0` and
  `0.0` as different values; a grouping larger than `memory` could give one
  group more than a smaller one.
- Hop import: the CheckSum prefix, separator and suffix were left out, so the
  hashes differed from Hop's.
- Hop import: two transforms whose names differ only by a trailing space can be
  imported.
- Hop import: `LEN` and the Calculator's string length count UTF-16 units as Hop
  does (an emoji is 2).
- Hop import: a Text File Output with a header writes it even when no row comes,
  as Hop does.
- Hop import: a whole-word Replace In String treats only ASCII letters and digits as
  words unless the step is set to Unicode, as Hop does.

## [0.8.32] - 2026-12-29

### Added

- `profile` takes `dataset = "name"`; `profile-trend` refuses to compare
  reports of different datasets.
- `hoppin profile-trend --require-complete`.

### Changed

- Docs: a new guide to how Hoppin prevents lost and duplicated rows and what is checked with TLA+ and Lean 4 ([data integrity](docs/data-integrity.md)); the READMEs and package descriptions say so.

### Fixed

- `profile-trend` no longer passes a column it could not check: with no sampled
  rows the NULL rate counts as beyond the limit, and a missing type or a
  repeated column name is an error. NULL rates are shown from the counts.

## [0.8.31] - 2026-12-29

### Fixed

- Incremental loads on SQLite date-time columns written with `T`, with
  `.000` or without seconds read some rows again on every run, and could
  skip rows added later. The condition now reads such values as Hoppin does.
- Incremental loads on floating-point columns read some rows twice when two
  values differed only past the 16th digit.
- Incremental loads with `incremental-key`: when the last row had a NULL key,
  rows added later with the same value were skipped.
- Grouping, joins, lookups and `unique`: text values holding the control
  character U+001F could make two different keys count as one.
- `dimension` and `mask` compare numbers digit by digit: values that differ
  only after 28 decimal places are no longer taken as equal.
- `csv-input` with `quoted-empty` or `blank-row-columns`: after a value
  holding a lone quote (such as `5" pipe`), empty rows were dropped and `""`
  was not recognised.

## [0.8.30] - 2026-12-29

### Added

- `quality-gate` can pin its rules file with `rules-sha256`, and the report
  carries the digest.
- `hoppin profile-trend --fail-on-type-change`, and a warning for sampled
  reports.

### Fixed

- `profile-trend --max-null-increase` no longer reports a rise equal to the
  limit (for example 30% to 40% with 0.1); rates are compared from the counts.
  A report without NULL counts, or a file with several reports, is an error
  instead of counting as 0% or reading only the first.

## [0.8.29] - 2026-12-29

### Added

- `hoppin profile-trend` compares `profile` reports from several runs and can
  fail on a rising NULL rate, a row-count jump or a missing column.
- Docs: a tested pipeline that lists the rows a master change affects.
- `quality-gate` can take its rules from a file (`rules-file`) shared between
  pipelines; the file has a `version`, `rules-version` pins it, and the report
  shows it.
- `hoppin run` counts the rejected rows of each step by column and kind of problem (`reasons` in `--json`).

### Changed

- Tests: Bolt, FTP, Cassandra and Firebird values; DBF, Avro and LZH reading; versions, approvals, promotion, reference data and quality reviews over the Web API; `lineage`, `serve`, `hop audit` and the native plugin host.

### Fixed

- `dbf-input`, `shapefile-input` and `spss-input` stop with an error, instead of leaving rows out, when a file holds more records than its header says.

## [0.8.28] - 2026-12-28

### Fixed

- `geopackage-input` silently lost rows when a table had a column named `rowid` (empty or repeated values) or a key of -9223372036854775808. The table is now read with one query, whatever its columns and keys, and the run fails if the rows read differ from the table's row count.

### Changed

- Tests: Elasticsearch, ClickHouse, Trino, DynamoDB and FalkorDB against local stand-in servers, and the import of Hop's Neo4j, MongoDB and LDAP transforms.

## [0.8.27] - 2026-12-28

### Added

- `fixed-width-input` can take its layout from a COBOL copybook (`copybook`, `record`).
- `geojson-input` and `geopackage-input`: properties as columns, shapes as WKT.
- `ltsv-input` and `ltsv-output`.
- `dbf-output` (dBASE III) and `ods-output` (OpenDocument spreadsheets).

### Changed

- Tests: the KNIME and Talend conversions and the reading back of service and database steps are covered.

## [0.8.26] - 2026-12-28

### Added

- Quality gates of a server run can wait for review: another administrator approves or rejects with a reason, and the approved run checks its inputs again before publishing.
- CSV and Excel file checks can save a versioned structure of a delivery and compare later ones with it, and create a `schema-contract` step from it.
- `profile` can sample the whole input reproducibly and show distribution charts in the Web UI.
- `db-output` can check row counts and `sum-columns` before and after committing a replacement, and `reconcile` reports explained exclusions.
- `lookup.block-by` restricts fuzzy matching to groups, and a `fuzzy-cluster` step marks groups of likely duplicates.
- `reference-input` and `reference-output` pin versioned master data by checksum; the Web UI keeps a reference catalog and records what each run read.
- `hierarchy` can output one row per ancestor, and `unit-convert` covers ten kinds of units with exact arithmetic and explicit rounding.
- `external-udf` can run a checksum-pinned WebAssembly module without imports (no files or network), or a trusted native plugin in a separate process. Native code is not sandboxed: it needs the same permission as a shell action.

### Changed

- Credential stores are opened through `keyring-core`, with a patched `zbus` on Linux (RUSTSEC-2026-0724). Saved passwords and keys are read as before.

### Fixed

- CI: the nightly macOS and Windows run no longer cancels the run of a merge into main, and the weekly benchmark neither compares a release with itself nor fails on a single noisy measurement.

## [0.8.25] - 2026-12-27

### Added

- `lookup` can return all matches, their number or a JSON list, stop on ambiguous or missing keys, match by period (`as-of`, `valid-from`, `valid-to`) and match similar text (`fuzzy-threshold`).
- New steps: `quality-gate`, `schema-contract`, `profile`, `reconcile`, `unit-convert`, `hierarchy`, and `external-udf`, which sends batches of rows to a web service or a program. See [docs/generic-reliability.md](docs/generic-reliability.md).
- Web UI: CSV and Excel previews show a profile of the sampled rows (types, empty values, possible keys, suspicious values).

### Changed

- CSV input is parsed by Hoppin's own reader instead of the `csv` crate (about 1.2x for `inspect`, about 1.1x for converting to CP932, at about 1 MB more memory). Rows and line numbers are read as before.

## [0.8.24] - 2026-12-27

### Added

- The `hoppin` crate is now also a library: `hoppin::pipeline` and `hoppin::workflow` run definition files (or collect a step's rows in memory), `hoppin::hop` analyzes and imports Apache Hop files, and `hoppin::csv`, `hoppin::excel` and `hoppin::db` read files and databases. Add it with `default-features = false` and the features you need; `cargo install hoppin` is unchanged. [Using Hoppin from Rust](docs/rust.md)

### Changed

- Loading into a SQLite file (`db load`, `db-output`) is faster: the rows are written on a connection of their own, without the async driver (a CSV of 200,000 rows: about 1.5x). Stored values, types and error messages are unchanged.
- The crates.io descriptions of `hoppin` and the `hoppin-*` crates say what each crate does and what it supports.
- The crates.io page of `hoppin` starts with a pipeline to copy and run and an example of loading a file into Snowflake.
- Large `.xlsx` sheets (over 256 MiB of XML, about 400,000 rows of 8 columns) are read by the fast reader as well: 500,000 rows took 1.4 s instead of 2.6 s. The values are the same.

## [0.8.23] - 2026-12-27

### Added

- `hoppin kettle import --draft`, `hoppin talend import --draft` and `hoppin knime import --draft` write what converts of a file that does not: the rest is a `todo` step with the reason, and a draft does not run while it has one. `hoppin migrate --out` writes these drafts and starts its report with the most common reasons.
- Pentaho import: the File exists step and the message box job entry; a file run by several job entries is converted once.
- Talend import: a `tJava` that only prints fixed text becomes a log action.
- Inputs inside `.7z`, `.tar` (also `.tar.gz`, `.tbz2`, `.tar.xz`, `.tar.zst`) and `.lzh` archives, `.bz2` and `.xz` files, and password-protected zip and 7z files (password in `HOPPIN_ARCHIVE_PASSWORD`).
- Amazon DynamoDB: `dynamodb-input` and `dynamodb-output` (writes by primary key).
- Cassandra and ScyllaDB: `cassandra-input` and `cassandra-output` (writes by primary key).
- Firebird 3 and later: `firebird-input` and `firebird-output` (appends in one transaction).
- `shapefile-input`: the attributes of a shapefile and its shapes as WKT.
- `spss-input` (`.sav`, `.zsav`) and `stata-input` (`.dta`).
- `fixed-width-input` reads host (mainframe) files: EBCDIC `ibm037`, `ibm1047`, `ibm930`, `ibm939`, and packed, zoned and binary number fields.
- Web UI: the period replace page can run the load after the review, on the server with its `HOPPIN_SNOWFLAKE_*` settings. It stops when the files or the plan changed since the review, one load runs at a time, only administrators can run it where users are set up, and the audit log records it. [Snowflake](docs/snowflake.md#running-from-the-web-ui)
- `--stage` loads can go through external stages on Azure Blob Storage (`--stage-url az://…`) and Google Cloud Storage (`gs://…`), in `hoppin replace`, `snowflake-check` and pipelines.
- The pipeline editor adds Snowflake connections (`snowflake://` or `snowflake://NAME`), and their connection test lists the tables.
- `--connection NAME` for `hoppin replace`, `snowflake-schema` and `snowflake-copy`, and `connection = "NAME"` for the `snowflake-warehouse` and `snowflake-replace-staged` workflow actions.
- The `row-count` workflow action and `hoppin db export` accept `snowflake://` URLs.

### Changed

- Building from source needs Rust 1.94 or later. `Cargo.toml` said 1.89, but a dependency already needed 1.94.
- `hoppin kettle analyze` and `hoppin migrate` say which step, entry or setting stops a Pentaho file instead of "unsupported type or setting". Quoted values and addresses are left out.

### Internal

- The long functions that read each step type and convert each Apache Hop and Pentaho step are split into one function per type, and the Hop conversion into stages. No behavior changes: importing 2,234 sample Hop files gives the same output as before.
- Unit tests live in each crate's `tests/unit/` instead of inside the source files, so coverage counts product code only.

## [0.8.22] - 2026-12-27

### Added

- Web UI: a step that reads a column as `float` recommends `decimal` (Hop's BigNumber) for amounts, and a `check-table` with `max-decrease` but no `min-rows` says that a count that stays low passes from the next run.
- `hoppin hop audit` lists the definitions converted from Hop files that a new import would write differently, with the steps concerned, and `hoppin hop reimport` converts them again (`--dry-run`, `--backup`, `--force`). Imports now record the Hoppin version and a mark of what they wrote, so that edits by hand are not overwritten. Definitions converted earlier have no mark and are only rewritten with a backup. [Guide](docs/hop-migration.md)
- `hoppin snowflake-schema --offline` prints `CREATE TABLE` without connecting to Snowflake, and `--check` lists the values of the `--from` file that do not fit the column types. It also names the columns that need double quotes in SQL. [Snowflake](docs/snowflake.md#inspecting-and-extending-a-table-schema)
- Memgraph (`bolt://`), FalkorDB (`falkordb://`) and Apache AGE (`age://`) in the `neo4j-cypher` step and in `sql` / `check-db` workflow actions, and their Hop connections are imported. [Pipelines](docs/pipelines.md)
- `neo4j-cypher`: `name-columns` takes labels and relationship types from columns, and `param-types` takes `list` and `vector`.
- Hop import: Neo4j Output labels from fields, array and vector properties, Graph Output labels chosen by a value, indexes and constraints for Memgraph and FalkorDB, and Rest transforms that use a REST connection.
- KNIME import: `replace()` and `substr()` in String Manipulation; `if`, `mod`, `pow`, `round`, `floor`, `ceil` and comparisons in Math Formula.
- KNIME import: the nodes inside metanodes and components, Rule Engine, Rule-based Row Filter, Column Resorter, Number To String, String To Number, and Concatenate of tables with different columns.
- Talend import: tDenormalize, tNormalize, tExtractDelimitedFields, tFileInputFullRow, tHashOutput and tHashInput; tMap variables, reject outputs, computed lookup keys and `true`, `false`, `startsWith` and `TalendDate.getPartOfDate` (year and day of month); reject connections of text files.
- Talend import: the table actions "create if not exists" and "drop and create" are converted with a note that the table must exist.
- `hoppin migrate --out <new folder> <folder>` converts every file it can into a copy of the folder and lists what is left to do by hand.
- Input steps read `.zip`, `.gz` and `.zst` files; `archive.zip!name` picks a file in a zip.
- Arrow / Feather files (`arrow-input`, `arrow-output`), SAS data sets (`sas-input`) and text split by a regular expression (`regex-input`).
- Files on FTP and FTPS servers (`ftp://`, `ftps://`).
- Elasticsearch and OpenSearch (`elasticsearch-input`, `elasticsearch-output`) and Trino (`trino-input`).

### Changed

- A CSV file with a quoted value that is never closed stops the run (before: the rest of the file was one value).
- A first line `sep=;` (also `,`, tab or `|`) in a CSV file sets the separator instead of being read as the header.
- `parquet-input` reads lists, structs and maps as JSON text, binary as `0x...`, and 32-bit floats in their shortest form. A second column of the same name is called `name_1`.
- A `regex_replace` replacement naming a group the pattern does not have is an error (write `$$` for a dollar sign).
- Loads (`replace`, `db load`) and `snowflake-schema --from` keep the leading zeros of Excel codes stored as numbers with a format such as `000000`: a text column now gets `000012` where it got `12`.
- `hop analyze` counts a file as importable only when the definition written for it can be read again.

### Fixed

- Two loads replacing rows of the same table at the same time could leave every row twice without an error: on PostgreSQL (`truncate`, `upsert` and `insert-new` without a unique key, period replace), Oracle and SQL Server (`upsert` without a key; Oracle also `insert-new`). On MySQL such loads ended in deadlocks. These loads now take turns. [Loads at the same time](docs/pipelines.md#loads-at-the-same-time)
- A `csv-input` reading many files (`*`) kept them all open: 2,000 files of 150 kB took 970 MiB of memory and two threads each. With more than 16 files, they are now opened one at a time (24 MiB).
- A count or position such as `2.0` in `left`, `substr` and the other functions is read as 2 instead of giving an empty value.
- `regex_replace` reads `$1x` as group 1 followed by `x`.
- `json-input` warns when a key first seen after the first 1000 rows is left out of the columns.
- `xml-output` stops on a control character XML cannot carry, and keeps tabs and line breaks in attributes.
- `.5` is read as a number, and `1.0` can be cast to `integer`.
- PostgreSQL to PostgreSQL copies no longer stop on `infinity`, `NaN`, years outside 1 to 9999 or range columns.
- MySQL `GEOMETRY` columns can be copied.
- PostgreSQL error messages no longer end with a line number of the server's source code.
- Hop import: Neo4j Output's `relationship` names a field that holds the relationship type. Earlier imports wrote the field name itself as the type; import those pipelines again.
- Hop import: results that differed from Apache Hop. Calculator: a Number added to, taken from or multiplied with an Integer is rounded first, and `ROUND` with an Integer result writes a whole number. Formula: `LEN`, `YEAR`, `MONTH` and `DAY` of a blank field give 0, 1900, 1 and 0. A sequence counting down no longer stays at its start value. A file output after a Select values that drops a date field no longer fails.
- Hop import: a table output that writes one field to several columns produced a definition that could not be read.
- Hop import: a parameter passed to a child workflow or pipeline that never names it no longer stops the run.
- Import of Pentaho transformations, checked against the output of Pentaho itself:
  - Get data from XML read the whole loop node into every field.
  - A Windows path after `${Internal.Transformation.Filename.Directory}` was not found on Linux and macOS, so an optional input gave no rows.
  - A backslash in a regular expression replacement is taken as Java takes it.
  - Data Grid and Generate Rows read whole numbers with leading zeros and numbers with their own decimal symbol.
  - Notes now name shared sequence counters, the checksum compatibility mode and YAML lists; `getVariable` of a Java system property is not translated.
- Import of KNIME workflows, checked against the output of KNIME itself:
  - A missing join key matched another missing key.
  - A Constant Value Column that replaces a column appended one; `INT`, `STRING` and `DOUBLE` constants of the old node were refused.
  - `join()` of String Manipulation and conditions of Math Formula took missing values as values; comparisons gave `true` / `false` instead of 1 / 0.
  - GroupBy column names lacked KNIME's `*`, and `Mean_V4.6`, `Concatenate_V2.4` and standard deviation were refused.
  - The current Sorter format was read as sorting by row ID.
- Talend import:
  - A tMap with several outputs gave each the columns of the last one.
  - An inner join in tMap could write a definition with a duplicate key.

### Internal

- Code written twice is now in one place: the `WHERE` clause of a period replace (Snowflake and the other databases), keyed CSV comparison setup, the rows shown by the two file previews in the web UI, preview and cached-replay outputs, `--param` / `--env-file` parsing and a few small helpers. No behavior changes.

## [0.8.21] - 2026-12-26

### Added

- The audit log records commands that change or start something (`run`, `users`, `db load`, `replace --execute` and others), without their values. [Audit log](docs/audit.md#commands)
- Audit entries can be sent outside: `HOPPIN_AUDIT_JSONL` appends them to a file of JSON lines and `HOPPIN_AUDIT_WEBHOOK` posts them. [Audit log](docs/audit.md#send-entries-elsewhere)
- `hoppin run --strict` without `--check`: nothing runs (exit status 3) when the strict check would fail.
- `hoppin run --check --update-approvals` gives `accept-findings` entries without a content mark one, in the file. Entries whose content has changed are not rewritten.
- `hoppin hop analyze` also counts the files that work only with databases and files (no graph or NoSQL database, queue, Beam / Spark, cloud application or AI model), so their migration rate can be read on its own.
- `file-list`: `hop-columns = true` gives every column of Apache Hop's Get File Names, and Hop's Get File Names is imported with it (also `exists`, `ishidden`, `isreadable`, `iswriteable`, `uri` and `rooturi`).
- `hoppin talend analyze` and `hoppin talend import` for Talend Studio jobs
  (`*.item`): delimited, Excel and database input and output, `tMap`, `tJoin`,
  filter, sort, aggregate, unique and a few job actions. Components without an
  exact equivalent are named and nothing is written. On 128 sample jobs from two
  published books 29 convert; their outputs have not been compared with Talend.
- `hoppin knime analyze` and `hoppin knime import` for KNIME workflow folders
  and `.knwf` exports: CSV and Excel reading and writing, column and row
  filters, GroupBy, joins, sorting, concatenation, formulas and a few more.
  Workflows with other nodes, metanodes or flow variables are refused by name.
  Of 183 public example workflows, mostly analytics, 2 convert.
- `hoppin migrate <folder>` checks the Apache Hop, Pentaho, Talend and KNIME
  files of a folder in one report. With `--json` the report opens on the web
  UI's migration screen.
- Guides for moving from Talend Studio and KNIME, one overview of the four
  tools, and a table by current tool near the top of the READMEs.
- `hoppin kettle import` converts many more Pentaho steps and job entries, including joins, lookups, calculations, scripts, value mapping, pivots, text / Excel / JSON / XML files, database lookups and updates, error routes and dummy start entries. Of the 406 sample files in Pentaho's source, 150 now convert (before: 32); their outputs have not been compared with Pentaho.
- Fixed-width text files (`fixed-width-input`, `fixed-width-output`), with field widths in bytes of the file's encoding, and Avro files (`avro-input`, `avro-output`).
- Read DBF (dBase, Visual FoxPro) and Access (`.mdb`, `.accdb`) tables (`dbf-input`, `access-input`).
- CockroachDB, YugabyteDB and TiDB connections (`cockroachdb://`, `yugabytedb://`, `tidb://`). [Compatible databases](docs/databases.md#compatible-databases)
- ClickHouse: `clickhouse-input`, and `clickhouse-output`, which appends the rows in one request after the run succeeds.
- Files in Azure Blob Storage (`az://`) and Google Cloud Storage (`gs://`).

### Changed

- Applying a bundle that holds a file needing approval now keeps the whole bundle for one approval, which writes all of it or nothing. Before, the other files were written at once.
- `--strict` also fails on a definition whose JavaScript brackets were dropped by the import of 0.8.16 or earlier, and the warning about it now covers pipelines run through child workflows and `run-each` steps.
- MySQL and SQLite binary columns are always read as `0x...` text (before: as text when the bytes were valid text), and written back as bytes. To read text kept in such a column, cast it in the query. PostgreSQL `bytea` accepts the same form.
- MySQL `BIT` columns are read as numbers.
- A cron schedule whose hour is `*` runs in both hours when summer time ends.
- Releases build and test every Python wheel, profile-guided as published, before the version is tagged. When GitHub has no macOS runner, the Linux and Windows wheels reach PyPI first; the macOS wheels and then the source distribution follow under the same version. A release needs one Apple silicon runner instead of six.

### Fixed

- `hop import --diff`, `hoppin run` and `--strict` see again that a definition converted by 0.8.16 or earlier lost brackets of JavaScript arithmetic. 0.8.20 changed how the import writes these formulas, and the comparison of texts no longer matched them.
- Importing Hop JavaScript with a long chain of operators, such as twenty or more fields joined with `+`, no longer takes minutes or never ends (since 0.8.20), and long joined texts convert.
- An `ldaps://` connection (`ldap-input`, `ldap-output`) stopped the program with a panic instead of connecting.
- An LDAP server that stopped answering was waited for without limit; each answer now has 60 seconds.
- MongoDB errors are a sentence instead of the driver's internal dump, and a refused document names its row.
- The step name was written twice in the message of a `mongodb-*`, `ldap-output` or `neo4j-cypher` step that could not start.
- Hop import: a child pipeline or workflow run without "pass all parameters" got the parent's value for parameters that were not listed. It now gets its own default, as in Hop. Import such workflows again.
- `hoppin kettle analyze` crashed on a transformation with two steps of the same name; it now says so.
- `rest-input` no longer stops paging at a `Link` header with a comma in the URL, an unquoted `rel` or several header lines; a relative next page is resolved against the address that answered.
- `rest-input` and `http`: `Retry-After: 0` waits like a missing header, a cut-off answer to a `GET` is retried, and answers in other character sets are decoded.
- Incremental loads on a PostgreSQL `real` or MySQL `float` column no longer read the last row again.
- A JSON number outside the range of a float is kept as text instead of becoming `NaN` or `0`.
- Parquet output takes the scale of a database `NUMERIC` without one from the first batch of rows, and says how to cast an integer too large for 64 bits.
- Time zone rules are from tzdata 2026f (before: 2025b).
- `zoned_time()` reads `+00` and `+0900` offsets, and a failed `cast` to `timestamp` of such a value says how to convert it.
- S3 files with Japanese or other non-ASCII names are read and written under their own names. Earlier versions percent-encoded them, so an object that was written that way now has to be named as it is stored (`%E5%A3%B2...`).

### Security

- Very deeply nested expressions, formulas and XML files are now refused with an
  error instead of ending the process.
- Run history and views for non-administrators hide more forms of passwords.
- Preview treats more database statements as writes, and a new audit file is
  readable by its owner only.
- The PyPI release publishes only what this repository's release run built.

## [0.8.20] - 2026-12-26

### Added

- Hop import: Filter Rows conditions `LIKE`, `REGEXP` and `XOR`.
- Design check: a note when an incremental input is appended to a table, as a stop before the position is saved adds those rows again.
- Lean 4 proofs of the access rules of `hoppin serve` and of the rounding functions of expressions, compared with the program in CI (`formal/access/`, `formal/rounding/`).
- Snowflake sign-in with a programmatic access token, an MFA passcode or the private key's text, and a custom host (PrivateLink). Several connections: `snowflake://NAME`. [Snowflake](docs/snowflake.md)
- `hoppin snowflake-check` checks the connection, a table and a stage without changing anything; `check-db` works with Snowflake. Sessions carry a query tag, and connecting is retried when Snowflake cannot be reached.
- Snowflake `db-query` returns lookup rows and row counts.
- `db-output` `replace-by` (Snowflake): replaces the rows that have the same values in the chosen columns as the incoming rows.
- `hoppin snowflake-schema --from FILE` takes columns and types from a CSV or Excel file.
- `hoppin replace` on Snowflake: `--decimal`, `--date-order` and `--locale`, and JSON and binary columns.
- Hop import: Snowflake Bulk Loader becomes `db-output`.
- Workflow action `check-table`: fails when a table has too few or too many rows, when its row count fell or grew too much since the last run, or when its newest date is old, optionally only for the rows a `where` condition picks, so a `failure` hop to `notify` can report it. [Watching a table](docs/workflows.md#watching-a-table)
- Web UI: a filter's condition can be built from rows of column, comparison and value, and the totals of a group-by and the order of a sort from rows too. An expression the rows cannot show is left as typed.
- Web UI: column names are read when a step is picked, if only local files are read for it, and are offered for the keys of a join or lookup.
- Web UI: the library shows the next scheduled runs, and a file can be scheduled from its row.

### Changed

- Excel files are read and written with elixcee 1.4.0. Writing `.xlsx` reports a failure in a compression thread as an error instead of possibly hanging or leaving a damaged file.
- `.xlsx` files whose path is not UTF-8, or with sheet names that differ only in case, are read with the faster reader too.
- Hop JavaScript is now computed with JavaScript's rules instead of SQL-like ones: `+` joins text when either side is text, an empty field is `null` (0 in sums, `null` in text), Integer fields drop the fraction, `Math.round` rounds `.5` up, `==` between two fields is false unless both are empty, `replace()` takes a regular expression, and `num2str` / `str2num` / `parseInt` / `parseFloat` behave as in Hop. A result that is not a number is rejected with the reason. Convert your pipelines again to use this.
- The crates.io and PyPI pages and the READMEs link to the website, [hoppin-data.com](https://hoppin-data.com/), and `hoppin-hop` and `hoppin-excel` have keywords and categories on crates.io.
- Snowflake loads (`replace` and `db-output`) convert text to the target column's type first. A value Snowflake would have rounded or cut without an error, such as extra decimal places, now stops the load.
- `hoppin replace --stage` stops before writing anything when `--stage-url` is not where the stage points.
- Reading Oracle `TIMESTAMP WITH TIME ZONE` no longer converts the value to UTC and drops the offset: it reads `2026-12-26 17:00:00+09:00` as stored (before: `2026-12-26 08:00:00`). `WITH LOCAL TIME ZONE` reads as UTC with `+00:00`. Loading such a value into a `TIMESTAMP` or `DATETIME` column without a time zone now stops the load (SQL Server `datetime2` keeps the clock time instead), so convert in the query to the time zone you want. [Databases](docs/databases.md)
- Web UI: a missing or unknown setting is said in the interface language, with the engine's message under "Details".
- Web UI: the map is shrunk to the width of the page, down to half size.

### Fixed

- Hop import: a filter compares a String field as text with a number; Calculator subtracts two dates into milliseconds and copies a date or BigNumber into a String the way Hop writes it.
- Hop import: a filter condition against empty text also matches empty values; Calculator text `ADD` is empty when either side is empty; Select Values reads Booleans as Hop does (`Y`, `TRUE`, `YES`, `1`, non-zero numbers) and keeps a BigNumber's value whatever its length and precision; If Null's `Date` replacement applies to dates with a time of day.
- `round`, `round_up` and the other rounding functions with negative places: a very large number stopped Hoppin with a crash and is now an error; places below -18 rounded to -18 instead (`round(123456789012345678901, -19)`); and a number with very many decimals could be rounded twice.
- Incremental loads on an Oracle column with a time zone compare by time; before, the database compared text in a different form from the saved value, so rows could be missed or read again. A saved value from an earlier version is read as UTC.
- Oracle `TIMESTAMP WITH LOCAL TIME ZONE` columns take values with an offset.

## [0.8.19] - 2026-12-26

0.8.18 is on crates.io and GitHub, but not on PyPI: building its Linux wheels failed.

### Fixed

- Python on Linux: `import hoppin` could fail with "cannot allocate memory in static TLS block".

## [0.8.18] - 2026-12-26

If you converted Hop pipelines with 0.8.16 or earlier, `hoppin hop import --diff` shows which formulas lost brackets and what a new import would change.

### Added

- Change approval: with users, changes made in the Web UI to chosen folders wait until another administrator approves them. [Change approval](docs/approvals.md)
- Move between environments: the Web UI puts chosen definitions and the files they run into a bundle, and on another server shows the differences, the missing values and the design check before writing, keeping that server's parameter values. [Moving between environments](docs/promote.md)
- Schedules: time limits per schedule, "finish by" a time of day or "within" a number of minutes. A run that has not finished in time is shown in the list and sent to the failure webhook, also while it is still running. [Notifications](docs/notifications.md)
- Versions of definitions: the Web UI keeps each saved version with who saved it, shows what changed by step and line, and restores one. Passwords are not stored. [Versions](docs/versions.md)
- Audit log: who signed in, ran, saved, moved, restored or changed what in the Web UI, searchable and downloadable as CSV. [Audit log](docs/audit.md)
- Map page in the Web UI and `hoppin lineage`: the tables and files each pipeline and workflow reads and writes, what runs what, and the schedules, with what a change would affect and a column followed back across files. Nothing is run to find this. [Lineage and dependencies](docs/lineage.md)
- `hoppin hop import --diff` shows what a new import would change in definitions converted earlier, and names the lines where 0.8.16 or earlier dropped brackets of JavaScript arithmetic. `hoppin run` warns about such a definition when its `.hpl` is beside it.
- MongoDB: `mongodb-input`, `mongodb-output` and `mongodb-delete` steps, and import of Hop's MongoDB Input, Output and Delete. Built with the `mongodb` cargo feature.
- Released binaries, the Docker image and the Python wheels include the `ldap` and `mongodb` features; `cargo install hoppin` needs `--features ldap,mongodb` for them. `hop analyze` counts a file that needs a missing feature as partial.
- LDAP: `ldap-input` and `ldap-output` steps (search; insert, upsert, update, add, delete, remove attribute, rename), and import of Hop's LDAP Input and LDAP Output. Built with the `ldap` cargo feature.
- Neo4j: a `neo4j-cypher` step runs a Cypher statement per row (or per batch with `unwind`) over HTTP, and `sql` / `check-db` workflow actions accept a `neo4j+http://` address.
- Hop import: the Neo4j Cypher, Cypher Builder, Neo4j Output (static labels and relationship type) and Neo4j Graph Output (fields mapped onto a graph model) transforms and the Cypher script, index, constraint and check connections actions.
- Hop import: Combination Lookup/Update becomes a `dimension` step without history (`valid-from = ""`, `valid-to = ""`).
- Expressions: `if_error(a, b)`; Hop's `IFERROR` formula is imported.
- Hop import: database lookups with `IS NULL` / `IS NOT NULL` conditions, Select Values type changes set to `None`, a Formula transform without formulas, and JSON paths with `.*.` over arrays.
- Hop import: a run configuration that is plainly Hop's local engine is no longer reported.
- Hop import: canvas notes keep their drop shadow, and a note is reported only when it has a setting the web editor does not show.
- Hop import: a Data Grid or Generate Rows without fields sends rows with no columns, as in Hop, instead of an added `row` column.
- Python: the guide has a strict setup for production (rejected rows stop the job).
- A written [compatibility and upgrade policy](docs/compatibility.md), with tests that definitions documented by earlier releases and a 0.6.1 run history are still read.
- Manual tests of a full disk and a lost network (`scripts/qa/fault_tests.py`), and of continuous running (`scripts/qa/soak.py`).
- Schedules: past runs say when the next one should end; a likely overrun is shown and reported at the start.
- Running a past run again first says when it did not finish and which tables would get the same rows again. Nothing is run again by itself.

### Changed

- Faster loads into SQLite (about 1.3x for 200k rows): whole numbers for columns with a declared type are passed as numbers.
- Faster JSON Lines input (about 1.4x for 200k rows): lines are parsed on several threads, at the cost of about 20 MB more memory.
- Faster CSV input and Apache Hop number conversion (group, filter and lookup over 1M rows about 1.1-1.25x).
- Faster type conversion in pipelines imported from Apache Hop: a number column that needs no cleaning is left as read (group-by over 1M rows about 2.8x faster than in 0.8.17).
- Design check: `--check` prints an `accept-findings` entry with a mark of the content (`code@name#3f9a1c07b2de`). When what the action or the pipeline does changes, the finding shows again, fails `--strict` and says that it was accepted before. Entries without a mark still work as in 0.8.17, and `--check` lists them with the marked form. Hoppin 0.8.17 does not match entries with a mark and shows those findings.
- Documentation: an index of all guides (`docs/README.md`), the short Hop notes merged into `docs/hop-transforms.md`, old plans moved to `docs/archive/`, shorter READMEs with new Web UI, MCP and Pentaho guides, and new benchmark records for 0.8.17 and 0.8.18. CI checks documentation links and the index.

### Fixed

- `file-list` given a file instead of a folder lists that file, as Hop's Get File Names does.
- Hop import: found by comparing with Apache Hop 2.20 and fixed: XML Output ignored the fields' format masks and wrote booleans as `true` / `false`; Calculator's string length of an empty value is 0 and `CEIL` / `FLOOR` with an Integer result are whole numbers; a Boolean changed to String or Integer by Select Values is `Y` / `N` or 1 / 0.
- Imported pipelines keep each field's number and date format through more transforms (string operations, Value Mapper, Number Range, Coalesce, Set Value, Analytic Query, JavaScript, lookups, table outputs and others), so a Text File Output writes them as Hop does.
- An imported Calculator division with a Number result is written as a Number (`3.0`), also for two Integer inputs.
- Sorting or grouping far more rows than `memory` holds failed with "Too many open files": temporary files are now merged as they pile up.
- A PostgreSQL, MySQL or SQL Server that does not answer a new connection is given up after 30 seconds instead of waiting for good.
- Writing JSON or Parquet to a full disk names the file.
- A run that cannot be saved in the run history, and a schedule that cannot be read, are reported on the server's error output.
- A definition from a newer format says it needs a newer Hoppin, also when it has settings this release does not know.
- Web UI: the message for a file someone else saved says that your changes are still there and how to keep them.

### Internal

- Tests: the database tests (`db.yml`, now with Kafka too) upload their coverage to Codecov under a `db` flag, so the figure includes the code that only runs against a real server.

## [0.8.17] - 2026-12-26

Import Hop pipelines again if they have a JavaScript step with brackets in its arithmetic: earlier versions dropped the brackets, which can change results without an error.

### Added

- Web pipeline and workflow editor: a new definition can be saved under a name into the folder `hoppin serve` runs in ("Save", or "Save as" for an opened file). An existing file is never overwritten.
- Web pipeline editor: when a step names a column that does not exist, a button puts in the closest column that does; column names can be picked into the settings of a step.
- Web pipeline editor: a run is confirmed in the page, which lists the files and tables it will write.
- Web UI: the pipeline editor and the Library page can be used on a phone screen; on the recovery and migration check pages, server paths can be picked from the folder.
- Web UI: a file can be run from the Library page, with its parameters asked for and the result shown under its row.
- Web UI: the files a run wrote inside the folder `hoppin serve` runs in can be looked at and downloaded.
- Schedules: a taken turn and its run history entry are saved together, so a stop can no longer lose a run without a trace. The list shows runs cut off by a stop and starts skipped because the previous run was still going, and the failure webhook reports cut-off runs after a restart.
- Python: run results have a `status` (`success`, `rejected_rows`, `failed`), rejected rows raise a `RejectedRowsWarning` by default, and `on_rejected="raise"` turns them into an error. Workflow results also report rejected rows.
- Design check: rows added by a single `INSERT ... VALUES` in a `sql` action are reported as a note when a retry or a rerun would add them again.
- `accept-findings = ["code@name"]` in a pipeline or workflow file accepts a finding that is meant. Files with it cannot be read by 0.8.16 or earlier.
- `hoppin run --check --strict` (or `--strict=notes`) exits with status 3 when findings are left.
- Hop import: the XML Output transform becomes an `xml-output` step.
- Each deliberately broken design of the TLA+ models is now tied to a Rust test that puts the code in the same situation (`formal/tla/tests.txt`), and CI fails when a case has no test. New tests cover two resumes at once, a join fed twice from one input, and that what `hoppin run --check` warns about does happen. The models also check three workers at once.

### Changed

- Web UI: every step and action has a name in all five UI languages, the cache and pause tools of a step are folded under one heading, and the recovery and output comparison pages look like the other pages.
- Web UI: it starts on the Library page when the folder has files; the recovery, output comparison and Hop migration pages are under "More"; a definition is shown whole when opened; a failed run is one box; the browser tab says what is running or ran.
- A decimal division or average whose result is too small for 28 decimal places is now an error (a rejected row where rows can be rejected) instead of a silent 0.
- Faster database loads (about 1.2x into SQLite for 200k rows): the next batch of rows is prepared while the database inserts the current one.
- Faster JSON Lines input (about 1.3-1.5x) for flat records, and XML input (about 1.2-1.4x) for rows of like elements.

### Fixed

- Hop import: brackets in a JavaScript step's arithmetic were dropped, so `(a + b) * 2` was imported as `a + b * 2`. Pipelines with bracketed scripts should be imported again. `+=`, `-=`, `*=` and `/=` on a variable the script set are now translated.
- Imported lazy-conversion CSV inputs are typed again when any step reads their fields, so sorting, filtering, calculations, aggregates and lookups no longer compare numbers as text.
- Imported JSON and XML inputs convert the declared types, date formats and trimming, and JSON, XML and Excel inputs pass their number and date formats on to outputs.
- Imported Concat Fields steps write each value with the format it was read with, and Booleans as `Y`/`N`.
- Dates with a one-digit month, day or time part are read where a separator keeps them unambiguous.
- BigNumber values without a format are written like Hop writes them (`7.0`, `2.5`).
- A Row Denormaliser count with no matching rows is 0, not empty.
- Hop import: a connection with a manual PostgreSQL, MySQL or MariaDB JDBC URL takes its host, port and database from the URL, as Hop does; a "Generic database" connection with such a URL is imported.

## [0.8.16] - 2026-12-26

### Added

- Web pipeline editor: step settings are named in the UI language, with the less used ones under "More settings"; the toolbar fits on one row; files for a step can be picked from the folder `hoppin serve` runs in; a checked CSV or Excel file can start a pipeline.
- Web pipeline editor: the canvas can be zoomed and panned, several steps can be selected, copied, pasted and duplicated, a step dropped on a connection goes into it, and `?` lists the keys.
- Web pipeline editor: a `.toml` file opened from the folder can be saved back (Ctrl+S), with a mark for unsaved changes and a question before they would be lost. A file changed by someone else in the meantime is not overwritten.
- Web UI: the header has a theme switch (follow the computer, light or dark), which is remembered.

### Fixed

- Excel output writes whole numbers longer than 15 digits as text, so Excel does not round them.
- The last instant of 9999-12-31 is read back from Excel as a date, not a serial number.
- SQLite `NUMERIC` values with an exponent (`1e-08`) are read as numbers, not text.
- Imported Hop workflows keep leading and trailing spaces in Set variables values and in Simple evaluation's compare value.
- Importing a Simple evaluation that orders dates with a mask that does not start with the year (`dd/MM/yyyy`) now stops with an error. The dates were compared as text and could give the wrong result.

## [0.8.15] - 2026-12-25

### Added

- TLA+ models of incremental loads, recovery, schedules, the step graph and Snowflake staged replacement in `formal/tla/`, checked in CI together with deliberately broken designs.
- Design check: `hoppin run --check` and the web editor warn about likely mistakes in how a pipeline or workflow is put together, such as a failure that the workflow's result hides, rows that a retry adds twice, parallel actions that write the same place, and joins or actions that never run. The Schedules panel warns about runs that take longer than the time between starts, and about two schedules that write the same place at the same time. See [Design check](docs/design-check.md).
- `hoppin run --check --json` prints its result as JSON.
- The web editor's palette has the `join` workflow action.
- Users and roles for `hoppin serve`: people sign in with a user name and a password, and roles say which pipelines, workflows and folders they may view, run and edit, each switched on and off separately. People who are not administrators get a Workflows page with their files only. Off until the first user is added with `hoppin users add NAME --admin`; nothing changes without users. See [Users and roles](docs/users.md).
- The run history shows who started a run (`started_by` in the CSV and JSON exports).
- Web UI: a Library page lists every pipeline and workflow in the folder `hoppin serve` was started in. Search by name, description, tag, step or folder; filter by folder, tags, kind and last run result; sort by name, last run or change date. See [Library](docs/library.md).
- Tags: `tags = ["monthly", "sales"]` at the top of a pipeline or workflow, set in the file, in the editor or on the Library page (which keeps the rest of the file, comments included). They do not change what runs. Hoppin 0.8.14 and earlier refuse files with `tags`.
- The Library page moves a file to another folder with its incremental state file. It never overwrites, and first shows the files that name it and the relative paths in it.
- Workflow files can have a `description`, as pipelines can.
- Screenshots of the Web UI in the READMEs, and `npm run screenshots` in `web/` to take them again.

### Changed

- Faster reading: `.xml` input about 1.4x, `json-input` (JSON Lines) about 1.3x and SQLite `db-input` about 1.2x on 200k-row tests. Outputs are unchanged.
- Faster: CSV output in a non-UTF-8 encoding such as CP932 (about 1.1x), and `group-by` and join pipelines (up to about 1.05x). Outputs are unchanged.
- Imported Apache Hop pipelines keep a field's number or date format up to Text File Output (and when Select values turns it into text), so dates and numbers are written as Hop writes them. A Date without a format is written as `yyyy/MM/dd HH:mm:ss.SSS`.
- Imported CSV File Input and Constant steps read typed values (numbers, booleans, dates) with their format instead of keeping text.

### Fixed

- A workflow with a description typed in the web editor could not be checked, saved or run.
- `hoppin serve` no longer starts the same scheduled turn twice when it cannot save the schedule, stops right after starting the run, or two servers share one history file.
- Opening a definition in the web editor no longer drops `fail-on-rejected = true` (pipelines) or `keep-failures = true` (workflows).
- Imported Hop pipelines: two-digit years, checksum of non-text values, value mapping of booleans and numbers, Field Splitter trimming and types, and dates with `hh` and `a` now match Apache Hop.

### Internal

- Split workflow parsing and TOML writing by task; behavior is unchanged.
- Move option parsing for `run` and `compare-csv` into their own functions; behavior is unchanged.
- Split the web server's request handlers and schedules into modules; behavior is unchanged.
- Split the engine's aggregation, JSON, join, per-row query and unit test code into modules; behavior is unchanged.
- Split the Hop script translation, Snowflake staged loading, load plan SQL and CSV comparison into modules, and broke up `replace-plan`, `hop import` and `hop analyze` into smaller functions; behavior is unchanged.

### Security

- The AI chat refuses a change that copies a line holding a secret, and marks proposals that add programs or remove files for review.
- Temporary files of SFTP uploads have random names.

## [0.8.14] - 2026-12-25

### Added

- `check-site` workflow action: checks that web sites answer with the expected HTTP status and that their TLS certificates are not about to expire. With a failure hop to `notify`, a webhook is told what is wrong.
- `sftp-upload` step: sends each row's file to an SFTP server, optionally deleting or moving it afterwards. Hop's SFTP Put transform is imported.
- Workflow action `pipeline-each-row`: runs a pipeline once for each result row, taking parameters from the row's columns. Hop's "execute for every result row" on pipeline actions is imported.
- Workflow action `file-fresh`: fails when a file has not been changed for `max-age` (`"24h"`, `"2d"`) or longer, so a `failure` hop to `notify` can report a file that stopped being updated. [Notify when a file is old](docs/workflows.md#notify-when-a-file-is-old).
- Schedules can start at several times of a day, or repeat every N minutes or hours between two times (for example every 2 hours from 09:00 to 18:00; the end may be after midnight). This works for every day, chosen weekdays and a day of the month. Nothing new starts after the end time, missed starts included. Existing schedules keep working unchanged. A schedule saved with several times or hours is not shown by 0.8.13 or earlier.
- The web UI's "every few minutes" interval can also be given in hours.
- `shell` actions take a `timeout` in seconds: the program or batch file is stopped with everything it started, and the action fails. Cancelling a run now stops a running `shell` action too.
- Workflow action `check-system`: fails when the CPU, memory or disk use of the computer running Hoppin reaches a limit, so a `failure` hop to `notify` can report it with the measured numbers. [Notify when the computer is overloaded](docs/workflows.md#notify-when-the-computer-is-overloaded).
- AI chat on the pipeline page of the Web UI: Claude or OpenAI explains the open pipeline or workflow and proposes changes, shown as a diff to apply or discard. The model is chosen in the chat; API keys are set on the new Settings page and kept in the credential store. Data rows are not sent, and secrets written into the definition are hidden. `hoppin serve --no-ai` turns it off. See [AI chat](docs/ai-chat.md).
- Schedules take cron expressions (`minute hour day month weekday`, with lists, ranges, steps, month and weekday names, `@daily` and friends, `L` for the last day, `5L` for the last Friday and `1#2` for the second Monday). A mistake names the field and what it accepts.
- Monthly schedules can run on several days, on the nth or last weekday, and in chosen months only.
- The schedule form shows the next 5 starts before saving (`POST /api/schedules/preview`), has example cron expressions and labels each part, and turns the chosen times into a cron expression when one can say them. Schedules using these new settings are not shown by 0.8.13 or earlier.
- `dimension` steps can make the technical key from a UUID (`technical-key = "uuid"`) or take it from a row column (`key-from`), and Hop's Dimension lookup / update with those key creation methods is imported.
- Apache Hop Metadata Injection is imported for more targets (checksum, analytic query, coalesce, string cut, replace in string, field splitter, flattener, row denormaliser, merge rows, get variables, set constant value, group by, data grid, constants, database lookup, combination lookup, Excel input and writer, JSON output settings). Injected values may also be constants or Generate rows values, and the template may hand rows to a Dummy.

### Changed

- Pipelines that write a UTF-8 CSV, JSON, Parquet or XML file now write it on a second thread, using a few MB more memory; output is unchanged (on 1M-row tests: CSV about 1.2-1.4x as fast, JSON 1.5x, Parquet 1.6x, XML 1.8x).
- Somewhat faster pipelines imported from Apache Hop (Hop-format CSV writing, calculations and whole-number comparisons); output is unchanged.
- Faster: `sort` orders large inputs on several CPUs (about 1.1–1.2x for the whole run at 1M rows), column steps that keep every column in place pass rows through (about 1.1x for imported group, lookup and filter pipelines), and `.xlsx` files are read with elixcee 1.3.0 (`inspect` about 1.2x). Outputs are unchanged.

### Fixed

- The web editor writes the `urls` setting of `check-db` as a list.
- More results match Apache Hop 2.20, each saved as a test:
  - Select values writes numbers with the step's mask (`#,##0.00`, `000000`), and Concat fields applies number and date formats (a `Number` without one is `7.0`).
  - Hop-compatible CSV output writes booleans as `Y` / `N`.
  - Replace in string with `$1` in the replacement no longer fails as a missing parameter. `${1}` is now always a regular expression group, never a parameter.
  - InitCap and digit extraction (also full-width digits) follow Hop.
  - Text such as `2026/1/5` with `yyyy/MM/dd`, and `1,234.50` with a grouped number mask, are read instead of rejected.
  - A `#` mask writes `0` for zero instead of nothing.
  - Date masks with month and weekday names (`dd-MMM-yyyy`, `EEE`), day of year, `hh`, `kk`, `KK` and `a` are applied. `MMM` wrote the month number before.
  - Formula compares as Hop does: text without letter case, numbers before text, and an empty field equal to empty text but to no number. `MOD` takes the divisor's sign, `ROUND`, `ABS`, `INT`, `MOD` and `LEN` read an empty field as zero, and a `Number` result is a number with decimals (`7.0`).
  - The median of whole numbers in Group by is a number with decimals (`7.0`).
- Two outputs of one run that write to the same Oracle table (such as `db-sync`) no longer fail now and then with ORA-00955 because both picked the same stage table name.
- Output of `shell` actions that is not UTF-8, such as the CP932 output of batch files on Japanese Windows, is no longer garbled. `encoding` sets the encoding when it is not recognized.
- Hop's Microsoft Excel input names its columns by position from the step's field list, as Hop does, instead of using the sheet's header texts. `excel-input` has a new `columns` setting for this.

### Security

- The AI chat also keeps webhook addresses and passphrases from the AI service.

## [0.8.13] - 2026-12-24

Some results differ from 0.8.12 because they now match Apache Hop or are exact. Compare the outputs of important pipelines after upgrading.

### Fixed

- Results checked against Apache Hop 2.20, now with its output saved as tests:
  - Dates, timestamps and booleans compare by value, not by their text.
  - Imported Hop Filter Rows keep rows with NULL values the way Hop does.
  - Imported Hop Calculator divides integers without a fraction, rounds a half up in ROUND, and counts working days as Hop does.
  - Imported Hop type changes to Integer and to a formatted date string follow Hop.
  - Hop-compatible CSV output writes `Number` values as Hop does (`7.0`, `0.3`).
- Decimals are no longer silently rounded: a result beyond 28 digits is an error.
- `/` and `avg` keep the digits of small results, and `percentile_nearest` picks the correct rank.

### Changed

- Faster `cast` of text values, and faster writing of integers to CSV (pipelines with typed columns about 1.1-1.6x as fast on a 200k-row test).
- Faster layout scan of `.xlsx` sheets (merged cells, hidden rows), so `inspect` on large workbooks is about 1.25x as fast on a 200k-row test. Output is unchanged.

## [0.8.12] - 2026-12-24

### Added

- The web UI runs `verify-migration` checks files (Compare outputs page).
- Apache Hop Dimension Lookup without update is imported as a database lookup of the rows valid now (the current time as the date, key 0 when not found).
- `http` step: `form-columns` sends columns as a form-encoded body. Apache Hop HTTP Post body parameters are imported with it.
- Apache Hop Metadata Injection is imported when the injected settings come from Data Grid rows and the template runs in place (Select values, Calculator, Add sequence, Generate rows, Abort and Sorted merge settings).
- Apache Hop Generate Rows with a variable as the row limit (`${COUNT}`); the value is read when the pipeline runs.
- `validate` rules gain `not-pattern`. Apache Hop Data Validator "regular expression not allowed" is imported into it.
- Apache Hop Text File Output with the transform number in the file name (one copy: `name_0.csv`).
- Separators of several characters now work together with an enclosure, in pipeline definitions and in Apache Hop Text File Input: a separator inside a quoted value is part of the value.
- Importing a Hop pipeline now warns when a field named like an amount (price, total, 金額, ...) is a Hop `Number`, which is floating point; use `BigNumber` / `decimal` for exact amounts.
- `verify-migration` compares Excel outputs sheet by sheet and cell by cell
  (`[[excel]]` checks).
- `hoppin verify-migration` compares database tables or queries by key (`[[db]]`), treating NULL and an empty string as different.
- Benchmarks of 0.8.11 with charts: the same `.hpl` files in Apache Hop 2.20 and in Hoppin, exports against Faucet 1.19.0, start-up, idle server memory and a 10 GB conversion, with the scripts to repeat them. [Benchmarks](benchmarks/README.md).

### Changed

- The Windows ZIP, the container image and the Python wheels (except Intel macOS) are built with profile-guided optimization, so they run faster with the same output. `cargo install` builds are unchanged; `python3 scripts/pgo_build.py build` makes a profile-guided build from a clone.
- The fixed Apache Hop output cases now also cover Set field value and file-pattern inputs in subfolders (112 cases).
- Imported Apache Hop pipelines that write text files run faster (Hop-compatible CSV output and the field steps no longer copy each value). Output is unchanged.
- Hop-compatible CSV output searches each value once, and CSV NULL checks skip trimming values without surrounding space, for about 10% faster imported conversions.

### Fixed

- The Python package release builds with maturin 1.16.0: maturin 1.17.0 filled the disk while packing the source distribution, so 0.8.11 did not reach PyPI at first.

### Internal

- Split the incremental load engine (`incremental.rs`) into checks, reconciliation and commit ledger modules; behavior is unchanged.
- Split the row transforms (`transform.rs`), the graph executor (`graph.rs`) and the database steps (`db_step.rs`) into modules; behavior is unchanged.
- Split the MCP server (`mcp.rs`) into its tool table and the tools that answer in process; behavior is unchanged.
- Split the Apache Hop pipeline import (`import.rs`) into modules by kind of step; imports are unchanged.
- Split the rest of the Apache Hop import (`import_std.rs`, `import_wf.rs`) into modules; imports are unchanged.
- The editor's Find, Tests, Schedules and History panels are components under `web/src/lib/editor/`; the screen is unchanged.
- Split the web server's running and previewing (`run.rs`) into modules; behavior is unchanged.

### Security

- `hoppin serve` asks for an access token when it listens beyond loopback (printed in the URL at start, or `HOPPIN_SERVE_TOKEN`; `--no-auth` turns it off). The container image needs it too, and so does a `/metrics` scraper.
- The web server refuses cross-site state-changing requests and framing by other pages.
- HTTP, REST and download steps no longer send their headers or body to another origin after a redirect. REST pagination stops with an error rather than send them to another origin.
- `hoppin mcp --root` checks more of the files and databases a definition names.
- Temporary files are private with random names, and the run history is readable only by its owner and keeps no literal secret parameters.
- Download errors no longer show passwords from URLs or proxies.
- Updated rusqlite and tiberius for advisories in their dependencies; the header of an encrypted workbook is size-limited; CI runs `cargo audit`, gives write access only to the jobs that need it and pins third-party actions to commit SHAs.

## [0.8.11] - 2026-12-22

### Added

- `hoppin verify-migration` runs the execution-report comparison and every listed CSV comparison and gives one verdict, so equal row counts with different values fail. [Migration verification](docs/verify-migration.md).
- Apache Hop Text File Input: separators of several characters (without an enclosure), blank lines kept (`noempty=N`) and row numbers that restart in each file. Pipeline definitions gain the `csv-input` settings `blank-row-columns` and `file-row-number`.
- Apache Hop Text File Output with GZip compression.
- Apache Hop Text File Output number masks made of `#`, `0`, `,` and a decimal point, such as `0.00`, `#,##0.00` and `0.0#`. Pipeline expressions gain `hop_number_format`.

### Fixed

- Apache Hop Text File Input drops the CR of a CR LF inside an enclosed value, as Hop does outside Unix-format files.
- Apache Hop Concat Fields without forced enclosure joins values as they are.
- Apache Hop Group By without a group writes no row for no input unless "always give back a result row" is set.
- Apache Hop Text File Input with `null_if_not_enclosed` keeps `""` as an empty string. `csv-input` gains `quoted-empty`.

### Changed

- `csv-output` writes gzip when the file name ends in `.gz`.
- A release job that GitHub cancels because no runner took it is run again automatically.
- Converting CSV to `.xlsx` is about 20% faster: less work per row, and the workbook is byte-identical. ([#407])
- Sorting by columns with few different values (store or product names, say) is no longer slower than in 0.8.10: such columns are packed as their rank. 1,000,000 rows by two such columns: 1.8 s in 0.8.10, 1.4 s now. ([#406])
- Reading SQLite is about 10% faster: dates and whole numbers are written with less formatting work. ([#406])
- Writing CP932, CP949, GB18030, Big5 and the other legacy East Asian encodings is faster: encoding_rs now looks characters up in its full tables instead of searching them (`fast-legacy-encode`). 1,000,000 rows to CP932: 2.6 s → 0.9 s, to GB18030: 3.9 s → 1.1 s. Output is unchanged; the binary grows by about 180 KB. ([#402])
- Expressions and functions, grouping, and reading CSV input do less work per row. Output is unchanged. ([#403])
- Sorting by text columns is faster: most comparisons now look at a packed start of the sort key instead of the rows. 1,000,000 rows by two columns: 2.4 s → 1.3 s. ([#403])

### Internal

- Split the pipeline definition code (`definition.rs`) into reading, writing and graph modules, and the runner (`runner.rs`) into capture, preparation, substitution, source and transform modules; behavior is unchanged.
- Benchmark documents are reorganized: `benchmarks/README.md` (now also in Japanese) summarizes the results, targets and how to repeat them, and links to one record per measurement. `benchmarks/compare_builds.py` times several Hoppin builds in alternating order and checks that their outputs are identical. ([#405])
- Expression functions are split into modules by kind under `crates/hoppin-engine/src/funcs/`.
- The CLI integration tests for incremental loads, recovery and reconciliation are split into modules under `crates/hoppin-cli/tests/incremental/`, and the helpers that run the binary are shared.
- The web UI's dictionaries are one file per language under `web/src/lib/i18n/`.
- The workflow engine is split into modules under `crates/hoppin-engine/src/workflow/`.
- The pipeline editor's folder search, unit tests and schedules moved into `web/src/lib/editor/`.

## [0.8.10] - 2026-12-22

### Fixed

- Hop Text File Input fields of type Integer, Number, Date, Timestamp and Boolean are converted again, with their format mask and grouping and decimal symbols. String fields with currency or separator settings are no longer rejected. Masks that cannot be reproduced still stop the import.
- Hop Text File Output fields with number, date and Boolean format masks are written as Hop writes them, and String field lengths cut and pad values as Hop does.
- Hop Text File Input row numbers, row limits and gzip input are imported again, and a Start action is accepted whatever its legacy `start` tag says, as in Hop.

### Changed

- The Hop coverage report also runs on pull requests that change the importer or engine, and fails when a file that `main` imports stops importing.

### Hop compatibility check

On the pinned public Hop corpus, 1,082 of 2,522 definitions import (1,008 in 0.8.9, 1,090 in 0.8.8). In the fixed output cohort, 84 of 89 cases match, five cannot be run and none that matched before fails. Eight files that 0.8.8 imported are still rejected: multi-character separators (3), gzip output (1), per-file row numbers and kept blank lines (2 pipelines and their 2 workflows).

## [0.8.9] - 2026-12-22

### Added

- Compare saved pipeline and workflow execution reports with `hoppin compare-runs`. It checks execution order, statuses, and available row counts without rerunning either job. CSV comparison adds explicit encodings, per-column NULL rules, required columns, and report limits. [Execution report comparison](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/compare-runs.md) · [CSV comparison](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/compare-csv.md) ([#371], [#377], [#378]).
- Apply reviewed Hop import policies for guarded CSV inputs, selected fallback workflows, strict date/year checks, and replacement of designated SQL calls with staged Snowflake loads. A CSV manifest can require named files and per-file input counts. [Project import guide (Japanese)](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/hop-project-compatibility.ja.md) ([#368], [#384], [#385], [#391]).
- Validate staged Snowflake COPY results by file, including expected row counts, before committing supported loads. The staged replacement action validates the declared update and carries out the designated changes in one transaction. Confirm uncertain commits before retrying. [Snowflake connector](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/snowflake.md) · [Migration safeguards (Japanese)](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/hop-snowflake-migration-safety.ja.md) ([#386], [#387], [#388], [#389], [#390], [#391]).

### Changed

- Preserve more Apache Hop input and output settings, including CSV quoting, NULL and formatting options, and separate XLSX readers for POI and SAX_POI configurations. Import supported JavaScript string operations, literal regular expressions, and row-status conditions. Unsupported or unverified settings still produce diagnostics. [Hop migration reference](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/hop-migration.md) ([#368], [#369], [#370], [#372], [#373], [#374], [#375], [#376], [#383]).
- Update the packaged CLI guide with examples for the general ETL workflow and links to migration and comparison guides ([#367]).

### Fixed

- Normalize Windows project paths consistently when resolving CSV manifests, year guards, and fallback policies.

### Hop compatibility check

On the pinned public Hop corpus, 1,008 of 2,522 definitions were importable. Compared with the v0.8.3 and v0.8.4 baselines, 82 previously importable definitions became partial. The stricter checks reject configurations such as typed Text File Input fields or output formatting that the importer cannot preserve. In the fixed output cohort, 80 of 89 cases matched and nine could not be run. Four of those nine previously matched and now stop at Text File Input validation. See [the compatibility report](https://github.com/kent-tokyo/hoppin/blob/v0.8.9/docs/compatibility-reports.md#v089-hop-corpus-results).

## [0.8.8] - 2026-12-21

### Added

- Review rejected rows in the Web UI, edit values or import corrections as JSON, and validate a preview before replaying the staged corrections. The server reports progress and uses database recovery markers to recognize corrections it has already committed. [Recovery guide](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/recoverable-runs.md) ([#355]).
- Resume recoverable MySQL writes and atomic incremental loads. PostgreSQL, SQLite and supported MySQL upsert jobs can reread a bounded lookback window and resume the same window after interruption. Reconcile a fixed historical interval without advancing the normal watermark. [Atomic incremental guide](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/recoverable-runs.md#atomic-database-incremental-runs) ([#349], [#350], [#356], [#357], [#360]).
- Compare CSV or TSV outputs by a single or composite key. Use `--sorted` for a streaming merge of inputs already in strict key order. The Web UI can send files to the server for large key comparisons. [CSV comparison guide](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/compare-csv.md) ([#353], [#354], [#359]).
- Run project-wide Apache Hop import, with a dry run and JSON reports for standalone definitions and shared children. The importer detects enabled workflow paths that could invoke the same action twice. [Project migration guide (Japanese)](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/hop-project-compatibility.ja.md) ([#365]).
- Add controls around Snowflake replacements, including opt-in empty-input and rejected-row guards, and staging multiple files before applying them with per-file reconciliation. [Snowflake migration guide (Japanese)](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/hop-snowflake-migration-safety.ja.md) ([#365]).

### Changed

- Import supported Hop Delay actions, child workflow wait modes and timeouts, and more ExecSQL, REST, CSV and external-command settings. Text File Input can skip multiple header and footer records. Timeout handling cancels cooperative child operations. Compatibility analysis still marks configurations with unverified behavior as partial. [Hop migration reference](https://github.com/kent-tokyo/hoppin/blob/v0.8.8/docs/hop-migration.md) ([#352], [#362], [#363], [#364], [#365]).
- Record a versioned Hop dependency baseline, inventory metadata injection mappings, and run pinned Hop and Hoppin cases in isolated directories. These tools report differences for the cases they exercise. ([#351], [#358], [#361]).

### Fixed

- Publish Python packages only from the commit referenced by the release tag.

## [0.8.7] - 2026-12-21

### Added

- Resume recoverable PostgreSQL and SQLite append loads from materialized output. Inspect rejected rows, validate corrections and replay individual rows or batches. Batch replay commits each correction separately and reports failures per ID. [Recovery and replay guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/recoverable-runs.md) ([#338](https://github.com/kent-tokyo/hoppin/pull/338), [#342](https://github.com/kent-tokyo/hoppin/pull/342)).
- Run supported PostgreSQL and SQLite incremental pipelines in batches that commit output and the resume cursor in the same destination transaction. The source must expose new rows in increasing cursor order. [Atomic incremental runs](https://github.com/kent-tokyo/hoppin/blob/main/docs/recoverable-runs.md#atomic-database-incremental-runs) ([#339](https://github.com/kent-tokyo/hoppin/pull/339)).
- Build a local non-root Docker image with the CLI and embedded Web UI. CI builds, exercises and scans the image. [Container guide](https://github.com/kent-tokyo/hoppin/blob/main/packaging/container/README.md) ([#343](https://github.com/kent-tokyo/hoppin/pull/343)).
- Follow a hands-on Apache Hop migration tutorial in English or Japanese. [Migration tutorial](https://github.com/kent-tokyo/hoppin/blob/main/docs/hop-migration-tutorial.md) ([#336](https://github.com/kent-tokyo/hoppin/pull/336)).

### Changed

- Compare CSV and TSV output records in the browser by an exact, unique, non-empty key column regardless of row order ([#340](https://github.com/kent-tokyo/hoppin/pull/340)).
- Search input columns in the visual editor and select or clear matching columns in bulk for select and remove steps. Existing selections outside the filter and the output order are preserved ([#341](https://github.com/kent-tokyo/hoppin/pull/341)).
- Improve crate descriptions and READMEs on crates.io and add release and package version badges to the repository READMEs ([#337](https://github.com/kent-tokyo/hoppin/pull/337), [#344](https://github.com/kent-tokyo/hoppin/pull/344), [#345](https://github.com/kent-tokyo/hoppin/pull/345)).

## [0.8.6] - 2026-12-20

### Changed

- Publish a dedicated Hoppin CLI guide in the crate package, with installation and command examples and links to the component APIs. Add a library documentation target so docs.rs can build the guide. ([#332](https://github.com/kent-tokyo/hoppin/pull/332))
- Add Ask DeepWiki links to the English, Japanese and Simplified Chinese repository READMEs. ([#333](https://github.com/kent-tokyo/hoppin/pull/333))

## [0.8.5] - 2026-12-20

0.8.5 expands Hop import behavior and migration reporting, improves visual editing and output comparison, and adds operational and MCP tools. Compatibility results are scoped to their documented test corpora; they are not an overall migration or output-equivalence rate.

### Changed

- Web output comparison supports parsed CSV and TSV fields as well as line-by-line text comparison.
- The editor palette searches step and action labels in every supported UI language.

- Hop Select Values timestamp conversion accepts ordinary JDBC timestamps before the configured mask. Java overflow normalization and time-zone behavior are not yet reproduced and are reported on import.
- Web UI: compare two local UTF-8 output files by line, without uploading their contents.
- Imported Hop Select Values error routes retain `SELECT001`, including when the code is the only configured error field. Error-description wording can still differ.
- Web editor: switch between session-only development, test and production parameter overrides for current runs and previews.
- Hop sample standard deviation returns NaN for a single non-null value, matching Hop. Rounding preserves NaN and numeric text formatting writes it as `NaN`; standard JSON output still writes non-finite numbers as null.
- The editor can suggest conservative column renames from a user-provided target list.
- The visual select-step column editor can reorder output columns by dragging or with arrow buttons.

### Added

- `hoppin git status` shows staged, unstaged and untracked definition candidates without modifying the worktree.
- MCP adds safe step previews, a definition catalog and validation, and reviewed, one-time database or Snowflake loads with persistent run status. Execution requires explicit server configuration and an operator review; see [MCP](README.md#ai-clients-mcp).
- Migration reports track import status and dependency impact against fixed Hop and Pentaho corpora. The fixed Hop output cohort separately records matched, failed and not-run cases.
- Hop import adds supported file actions, number-range classification, flattener, field-copying and grouped-row options, plus selected Calculator, validation and string handling improvements. Unsupported settings still stop import or produce warnings.
- Prometheus metrics at `GET /metrics` report server-started run counts, active runs, and outcomes, including scheduled runs. Counters reset when the server restarts.
- Hop Calculator import supports ISO week-year and JD Edwards Julian date conversion for their default result types. Date range, fractional input and time-zone differences are reported on import.
- Web editor: capture a definition and compare it with the current pipeline or workflow as a bounded line diff.
- Web UI: review a monthly Snowflake period replacement, inspect selected files, and copy the dry-run and load commands before execution. ([#29])

- Scheduled run failures can send a best-effort webhook notification configured through `HOPPIN_SCHEDULE_FAILURE_WEBHOOK`.
- `hoppin compare-csv` compares UTF-8 CSV outputs by parsed fields in row order.

### Fixed

- Hop Set Value Constant without configured fields now imports as a step that fails on the first row, matching Hop; runtime metadata injection remains unsupported.
- The web server can emit opt-in, best-effort structured HTTP request logs without request data.

- Hop String Cut import now uses Hop's UTF-16 positions, negative offsets and boundary rules. Cuts that split a surrogate pair are reported as errors because Hoppin cannot represent the resulting unpaired surrogate.

### Server readiness

- `GET /api/ready` reports whether configured history tables can be read, with a bounded timeout.

## [0.8.4] - 2026-12-19

### Added

- Snowflake pipeline input and output, staged S3 loading, key-based merge, incremental reads, SQL and warehouse workflow actions, and schema inspection and extension. Eligible projections and aggregates can be pushed down with guarded checks. ([#220], [#221], [#223], [#225], [#228], [#230], [#235], [#240], [#245], [#249], [#250])
- Web editor: visual expression, join and lookup mapping; cached previews and conditional breakpoints; optional step timing; workflow editing; and definition-level column lineage. Column tracing reports unknown dependencies when input schemas or transforms cannot be resolved. ([#199], [#200], [#204], [#209], [#217], [#224], [#239], [#251])
- Pentaho transformation and job import for supported steps, including grouped data and shared SQLite connections. Unsupported settings stop import or are reported; this is not complete Pentaho compatibility. ([#197], [#206], [#218], [#219])
- Hop migration: canvas notes and styles, descriptions, setting notes and XML comments are retained where supported. Added local File exists, SystemInfo date fields, additional Formula date arithmetic, YAML fields and grouped JSON output. ([#211], [#212], [#226], [#227], [#234], [#238], [#241], [#242], [#244], [#246], [#247])

### Changed

- Excel input uses elixcee 1.2.1 for its streaming reader, with Calamine fallback for supported cases. ([#196])
- Standard deviation uses bounded per-group state. Checkpoint comparisons retain exact wide decimals. ([#194], [#229])
- The isolated Hop golden suite covers 73 selected cases from four projects. Two additional examined cases still differ in sample standard deviation and timestamp error details; this selected set does not represent an overall compatibility rate. ([#252])

### Fixed

- Preserve declared Calculator decoded value types and correct Formula rounding and blank handling. ([#231], [#233], [#248])
- Reject duplicate Snowflake merge keys and validate staged file loads; restore workspace test compilation after merging changes. ([#232], [#237], [#252])
- Resolve local Pentaho job dependency paths correctly on Windows, and keep shared SQLite connection URLs explicit on platforms where they cannot be inferred safely.

## [0.8.3] - 2026-12-19

The macOS Python wheel can exchange Arrow batches with PyArrow 24 without terminating the process. The release workflow tests the installed wheels before publishing to PyPI, including macOS ARM64 with Python 3.13 and PyArrow 24.

### Added

- Web editor: labels for the `db-query`, `kafka-input`, `kafka-output` and `mask` steps and the workflow actions `download`, `repeat` and `end-repeat`; `idle-ms`, `max-ms`, `max-rows` and `group-size` are whole numbers; `outer`, `execute`, `keep-input` and `insecure` are yes / no choices. ([#170])
- Python: `hoppin.analyze_hop(folder)` analyses a whole Apache Hop project like `hoppin hop analyze`: each file's status, `counts()`, `rate`, `blockers()` (what stops the most files first), `to_pandas()`, `import_all(save=True)` for every ready file, and a summary table in Jupyter ([#192]).
- Expression functions `workdays_between(from, to)` (Monday to Friday, both days counted), `base64_encode(s)` and `base64_decode(s)`; Hop's Calculator DATE_WORKING_DIFF, BASE64_ENCODE(_PADDED), BASE64_DECODE and Formula NETWORKDAYS import into them ([#191]).
- `mask` step: replaces personal data with a prefix, a running number (or a UUID) and a suffix, the same value always the same masked value with `remember`, also across columns that share a `pattern`; or blanks it (`value = "null"` / `"empty"`). Hop's Mask fields imports into it, with its masking patterns kept in memory or not at all (patterns kept in a database table are not supported yet). Hop transforms unit tests: 80 of 86 pass (from 78) ([#190]).
- Hop import: Data grid / Generate rows whole numbers with a zero-padding format (`000000`) read as numbers (`000042` → 42) ([#190]).

### Changed

- `hoppin hop import`: rows that reach a Hop output transform also go on to the transforms after it (Hop's outputs pass their rows on; Hoppin's end a branch), and a transform whose rows go nowhere gets a `pass` step to drop them, as Hop does. Before, both stopped the import ("writes data, so no hop can start from it", "go nowhere"). 1,051 of the 2,521 files in Hop 2.20's integration tests now import (41.7 %, from 40.1 %) ([#189]).

### Fixed

- macOS Python: collecting Arrow batches could terminate the Python process when another extension bundled its own mimalloc. The extension now uses mimalloc v2 on macOS, where v2 uses thread-local allocator state.
- Python release: when the release workflow could not reach GitHub to look for the version tag, it took the version as untagged and built the wheels without publishing them (0.8.2 had to be published by hand); it now tries again and fails instead. A pull request that changes the packaging no longer replaces a pending release run (they shared one queue) ([#190]).
- SQL Server: reading a table's columns or primary key is retried when SQL Server picks it as a deadlock victim (DDL on other connections at the same time); before, `db-output` could stop with "cannot read the primary key ... chosen as the deadlock victim" ([#188]).

## [0.8.2] - 2026-12-18

Speed: Python gets rows from the engine as Arrow record batches (no temporary files; `iter_batches()`, `collect_arrow()`, `collect_polars()`), `.xlsx` files are read with a streaming reader, and database reads, `group-by`, expressions and CSV output are faster. Also fixes from Apache Hop and Pentaho bug reports checked against Hoppin. The roadmap now lists the order after 0.8.x: 0.9.0 Hop compatibility, 0.9.1 Pentaho `.ktr` / `.kjb` import, 0.9.2 visual column mapping, 0.9.3 step debugging in the GUI, 1.0.0.

**Pull requests:** #152, #183, #184, #185, #186, #187.

### Added

- Python: rows come from the engine as Arrow record batches through the Arrow C stream interface when pyarrow 14 or later is installed: no temporary file and no Python object per value. New `Pipeline.collect_arrow()`, `collect_polars()`, `iter_batches(batch_size)` (batches as the pipeline runs; stopping early stops it) and `arrow_stream()` (for pyarrow, polars, DuckDB or any Arrow library); `Table.to_pandas(dtype_backend="pyarrow")`; a `Table` shows as an HTML table in Jupyter; type hints for the compiled module. Without pyarrow, rows come as Python values as before ([#184]).

### Changed

- Python: `collect()` of one million rows (five columns, from CSV with casts) takes about 0.8 s instead of 1.9 s: Arrow batches are built on their own thread, decimals and dates convert without text, and the extension uses mimalloc (glibc's allocator was slow freeing rows built on the pipeline's threads). The `pandas` extra now installs pyarrow too ([#184]).
- Faster pipelines: `group-by` with `count_distinct`, `concat`, `median`, `percentile` or `stddev` no longer goes through every value already held for its memory estimate on each row (1,000,000 rows, 1,000 groups: 3.5 s → 0.8 s; larger groups gained more). Expressions work out their result type once instead of on every row, keep values without copying them, and `format_date` builds its text without temporary strings (`filter` + 3 `calc` columns on 1,000,000 rows: 1.7 s → 1.4 s). CSV output reuses its text buffers between rows. Outputs are unchanged. ([#186])
- Faster database reads: `db-input` from a SQLite file reads the file directly instead of through the async driver's worker thread, which handed over every row on its own (1,000,000 rows: 17.5 s → 1.2 s; incremental read in the load tests 18.1 s → 1.2 s). Rows between the database thread and the pipeline now cross in batches of 256 for every database (PostgreSQL read of 1,000,000 rows: 2.2 s → 1.0 s). Values are the same text SQLite gives, so outputs don't change; a test compares both ways of reading. ([#185])
- `.xlsx` files are read with elixcee's streaming row reader (elixcee 1.2.0) instead of Calamine's: `convert` of a 300,000-row sheet takes 0.8 s instead of 1.4 s, `inspect` 1.0 s instead of 1.4 s, with the same memory. Output is the same for every Excel fixture and option set; a test reads every `.xlsx` fixture with both readers and compares the cells. Calamine still reads a file elixcee can't open, and a workbook with two sheet names that differ only in case. ([#152])
- Roadmap: after 0.8.x come 0.9.0 Apache Hop compatibility, 0.9.1 Pentaho `.ktr` / `.kjb` import (`hoppin kettle analyze` / `import`), 0.9.2 visual column mapping like Talend tMap, 0.9.3 step debugging and partial runs in the GUI, then 1.0.0 stability and operations ([#187]).

### Fixed

- Several files read as one input (`file = "data/*.csv"`, also JSON and YAML): an empty file among them (0 bytes) stopped the run with “files read together need the same columns”. It now adds no rows and is skipped. A CSV output with no columns is now an empty file instead of a line with `""`. ([#183])
- `cast` to `integer` or `decimal` and `to_number()` read scientific notation (`1e3`, `-1.5E+05`, `2.5e-3`), exactly, as databases, JSON and spreadsheets write floats. Type detection still keeps such values as text, so codes like `1E3` stay codes. ([#183])
- `power(x, n)` is exact when `n` is a whole number written in the expression (0 to 64): `power(0.1, 3)` is `0.001`, not `0.0010000000000000002`. Other exponents (`power(4, 0.5)`, a column) still use floating point.
- [docs/hop-pain-points.md](docs/hop-pain-points.md) lists Apache Hop and Pentaho PDI bug reports checked against Hoppin and the result of each.
- `db-input` from SQLite no longer stops with "invalid utf-8 sequence" on a BLOB (or text) that is not UTF-8; it comes out as hex (`0xFF00`), as for other databases. ([#185])

## [0.8.1] - 2026-12-18

Safety and precision: the web editor's preview no longer runs steps that change data, pandas keeps big integers with NULLs exact (nullable `Int64`), and Python's `collect()` no longer writes a temporary Parquet file. Output match with Apache Hop: 78 of the 86 runnable Hop unit tests of Hop 2.20's `transforms` project give Hop's rows (67 in 0.8.0). A new CI job installs the published wheel from PyPI on 3 OS.

**Pull requests:** #178, #179, #180, #181, #182.

### Fixed

- Snowflake staged loads: two loads in one process could get the same temporary folder (the clock read the same on Windows), and one deleted the other's files ([#182]).
- The web editor's preview no longer runs steps that change data outside the pipeline: a `db-query` whose SQL is not a plain `SELECT` (or that has `execute` or `query-column`), `db-output`, `db-sync`, `dimension`, `kafka-output`, `run-each`, and `http` with a method other than GET / HEAD / OPTIONS. The preview names the step and runs nothing; before, a `db-query` with UPDATE before the previewed step updated the table. ([#179])
- Python: `to_pandas()` keeps integers exact. An integer column becomes pandas' nullable `Int64`, where before a column with an empty value turned into floats and integers above 2^53 changed (9007199254740993 became 9007199254740992). Boolean columns become `boolean`. `to_polars()` and `to_arrow()` now take their column types from Hoppin's types (`Int64`, `Decimal`, `Date`, `Datetime`), and a database decimal column whose scale the database does not report gets a scale wide enough for its values. ([#179])
- Python: `collect()` (and every `read_...`) failed on a database `DECIMAL` column with digits after the point ("has more than 0 digits after the point"). It now takes the rows from the engine in memory instead of through a temporary Parquet file. ([#179])
- Hop unit tests: 78 of the 86 runnable tests of Hop 2.20's `transforms` project now give Hop's rows (67 in 0.8.0) ([#180]). Fixes found by them:
  - `md5()`, `sha1()`, `sha256()`, `sha384()`, `sha512()`, `crc32()` and `adler32()` give NULL when every value is NULL (as Hop's Add a checksum), not the checksum of nothing.
  - YAML input: a `|` block that ends the file without a line break no longer gets one.
  - A pipeline test compares a number exactly before rounding it to the decimals of the column's format, so `0.085` with `#.#` matches `0.085` as written.
  - `hoppin hop import`: the average of an Integer field is truncated to an integer, as in Hop (Group by and Memory group by); Parquet file output names get Hop's codec extension (`.snappy`, `.gz`, `.zstd`, ...); a JavaScript field that replaces a value with a variable the script never sets is left as it is, and a value for an Integer field is rounded as Hop does; CSV input trims and Vector fields come through in one expression; Generate rows without fields no longer leaves the `row` column Hoppin adds in the rows after the next transform; golden data sets for a transform the pipeline does not have are left out with a note (Hop never checks them).

### Added

- Python tests for every type through Python, pandas, Polars and Arrow (each its own test, all installed in CI). A write / read / failed-load / upsert test runs against MySQL, MariaDB and PostgreSQL in the database CI. After each PyPI release, `hoppin` is installed from PyPI on Linux, macOS and Windows and run. ([#179])
- Web UI: preview tables (file check, Excel and step previews) sort by a column when its header is clicked (ascending, descending, back to file order; numbers by value, empty cells last) and can be filtered per column (text, `>1000`-style number comparisons, `=` whole cell, `!` exclude; case and full-width / half-width ignored). Only the rows on screen are sorted and filtered.
- `diff` step `align = true` (Hop's Merge rows "align input layouts"): the inputs may have different columns; the output has the reference's columns and then the compared rows' others, NULL where a row's version lacks one ([#180]).
- `hex_bytes(s)`: hex text as its bytes in decimal joined with `-` (`e3b0` → `227-176`); Hop's Add a checksum with the result as a string imports to it ([#180]).
- Pipeline tests: `types = { column = "text" }` lets an empty field match NULL or empty text, as Hop writes both; Hop unit tests set it for String fields ([#180]).
- `hoppin hop import` converts Hop's Data set output to a `csv-output` on the data set's CSV file, its fields in order ([#180]).

## [0.8.0] - 2026-12-18

Hoppin from Python: `pip install hoppin` gives one wheel per OS (Python 3.9 or later) that runs pipelines and workflows, imports Apache Hop files, reads files into tables for pandas / Polars / Arrow and builds pipelines step by step, all in Hoppin's engine.

**Pull requests:** #162 (reviewed and closed; its work lands here), #177.

### Added

- Python package `hoppin` (crates/hoppin-python, PyO3 + maturin; Python 3.9 or later, one abi3 wheel per OS). `hoppin.run()` runs a pipeline or workflow file and returns what it did; `read_csv` / `read_excel` / `read_json` / `read_parquet` / `read_xml` / `read_db` return a `Table` with typed Python values (`Decimal`, `date`, `datetime`) that converts to pandas, Polars or Arrow; `scan_...` starts a pipeline built step by step (`filter`, `calc`, `cast`, `group_by`, `join`, `lookup`, ..., any step with `step()`), run with `collect()`, `write_csv` / `write_excel` / `write_json` / `write_parquet` / `write_db`, or saved as a definition for `hoppin run`. Runs release the GIL; errors raise `hoppin.HoppinError` with the command line's messages. See docs/python.md. Wheels for Linux (x86_64, aarch64), macOS (Apple silicon, Intel) and Windows are published to PyPI with each release (`release-python.yml`, Trusted Publishing). ([#177])
- `hoppin.import_hop("x.hpl")` converts an Apache Hop pipeline or workflow in memory, like `hoppin hop import` (a workflow brings every file it runs). On the result, `validate()` opens the inputs and checks every step's columns without running anything, `run(params=...)` runs it, `save()` writes the definitions next to the Hop files, and `notes` lists what was not carried over. ([#177])

## [0.7.3] - 2026-12-18

Hop import reaches its goal: 1,009 of the 2,521 pipelines and workflows in Apache Hop 2.20's integration tests import (40.0 %, from 35.0 % in 0.7.0), and 22.0 % import without any warning (goal 20 %). New: Kafka input and output, YAML input, row counts and SQL from each row in `db-query`, median / percentile / standard deviation aggregates, and Hop's JSON normalize input, Simple mapping (placed inline), Execute SQL script, Sorted merge and more. Transforms with a Hoppin equivalent: 80.6 %.

**Pull requests:** #172, #173, #174, #175, #176.

### Added

- `hoppin hop import` converts Hop's JSON normalize input (as `json-input`), Simple mapping (the sub-pipeline's transforms placed inline, with renames for the mapped fields), Mapping input / output in a sub-pipeline imported on its own (`from-result` / `to-result`) and Database lookup's “do not pass the row if the lookup fails”. In Hop 2.20's integration tests 1,009 of 2,521 files import (40.0 %), the 0.7.3 goal. ([#175])

- `group-by` aggregates `median`, `percentile(column, p)` (interpolated, as Hop), `percentile_nearest(column, p)`, `stddev`, `stddev_sample`, `first_value` and `last_value` (empty values included). `db-query` with `execute = true` takes the SQL from each row with `query-column`. `hoppin hop import` converts Hop's Execute row SQL script, Sorted merge, Formula's SUM and Group by's median, percentile, standard deviation and first / last including null. In Hop 2.20's integration tests 993 of 2,521 files import (39.4 %); 80.1 % of transforms have an equivalent. ([#174])

- `db-query` with `execute = true` can count the rows its statements inserted, updated (MERGE included), deleted and read (`inserted`, `updated`, `deleted`, `read`) and may end a branch; statements are split outside quotes and `--` / `/* */` comments. `json-input` reads YAML (`format = "yaml"`, or a `.yaml` / `.yml` file): a list, one mapping or several documents. `hoppin hop import` converts Hop's Execute SQL script run once (with its count fields and SQL from a file), YAML input from a file, Field splitter fields found by an ID, Formula's NA / ISNA / IFNA, and Data grid Binary fields (kept as text). In Hop 2.20's integration tests 984 of 2,521 files import (39.0 %); 21.9 % import without any warning. ([#173])

- Pipeline steps `kafka-input` (read every partition of a Kafka topic until it goes quiet: key, message, topic, partition, offset, timestamp) and `kafka-output` (send rows as records, with a key and a topic per row if wanted), through a Kafka client written in Rust. `hoppin hop import` converts Hop's Kafka consumer (when its sub-pipeline only passes the records on), Kafka producer and Get records from stream. In Hop 2.20's integration tests 971 of 2,521 files import (38.5 %). Opt-in broker test: `HOPPIN_TEST_KAFKA_SERVERS`. ([#172])

### Fixed

- `hoppin hop import` read `${PROJECT_HOME}` files from a doubled path when the pipeline was given as a relative path. ([#175])
- `hoppin hop import` left out a rename made on Select values' meta-data tab, and wrote settings into the `[[input]]` data sets of imported Hop unit tests that `hoppin test` then refused. ([#175])

## [0.7.2] - 2026-12-18

Output match with Apache Hop reaches its goal: 58 of 61 runnable Hop unit tests pass on the imported pipelines (95 %, from 51). New: `diff` reports what changed as JSON and keeps columns from either version, `split-rows` handles enclosed parts, `to_text` writes a fixed number of decimals, and `regex_replace` can use its replacement as written.

**Pull requests:** #165, #166, #167, #168, #169, #171. (#166–#171 were merged while the release ran and are part of it.)

### Added

- `run-each` runs once per group of rows (`group`, `group-size`), handing the rows to the child as result rows, and can output what the child hands back (`results`). `hoppin hop import` converts Hop's Pipeline executor with a group size or a group field, and its result rows. ([#171])

- Workflow actions `download` (save what a URL answers to a file, with headers, a proxy and test-server certificates), `repeat` (run a pipeline or workflow until a value is set or an `end-repeat` action runs; `wait`, `max`) and `end-repeat`. `json-input` reads a document that is one object as one row with `path = "$"`. `${HOPPIN_TEMP}` is the system's temporary folder. `hoppin hop import` converts Hop's HTTP, Repeat and End repeat actions, JSON input with the file name in a field fed by Get variables, JSONPaths without `[*]`, and `${java.io.tmpdir}`. In Hop 2.20's integration tests 959 of 2,521 files import (38.0 %). ([#171])

- Pipeline step `db-query`: a query run once per row with `?` filled from the row's columns (adds the result's columns, optionally keeping rows with no match, or only the result), or statements run per row for their effect (`execute = true`). `hoppin hop import` converts Hop's Database join, Table input fed by another transform (`?` values) and Execute SQL script run for each row. In Hop 2.20's integration tests 937 of 2,521 files import (37.2 %). ([#169])

- Pipeline step `repeat` (fill down: carry a value to the following rows when it is empty, only from a group's first row, or when a condition holds) and workflow action `join` (parallel branches meet and what follows runs once; it fails when a branch did not reach it). New function `vector_text`. `hoppin hop import` converts Hop's Repeat fields, the Join action and Select values to Vector. In Hop 2.20's integration tests 925 of 2,521 files import (36.7 %); 63 of 66 runnable Hop unit tests pass. ([#168])

- `run-each` takes `file-column`: each row names the pipeline or workflow to run (a Hop `.hpl` / `.hwf` name runs the `.hoppin.toml` imported next to it). Functions `random()`, `random_int()`, `random_text()` and `uuid()`. `hoppin hop import` converts Pipeline executor with the file name in a field, Generate random value, Vector fields (kept as text such as `[0.1,0.2]`) and CrateDB connections (through the PostgreSQL protocol, with a note that CrateDB has no transactions). In Hop 2.20's integration tests 917 of 2,521 files import (36.4 %). ([#167])

- `${HOPPIN_DIR}`: the folder of the definition being run. `hoppin hop import` writes Hop's `PROJECT_HOME` as `${HOPPIN_DIR}` (or `${HOPPIN_DIR}/..` from a subfolder) instead of a fixed path, so an imported project keeps working when it moves and no longer carries a warning for it; Hop's Data set input imports as a `csv-input` of the data set's file (read by position, with the data set's names and types). In Hop 2.20's integration tests the files that import without any warning go from 13.8 % to 20.0 % (505 of 2,521), the 0.7.3 goal. ([#166])

- `diff` takes `changes` (a column with what changed as JSON, like Hop's merge rows difference field) and `keep` (columns copied from the old or new row, `keep = { old_name = "reference.name" }`); `split-rows` takes `enclosure` (`a,"b, c"` splits into `a` and `b, c`); `to_text(x, decimals)` writes a number with exactly that many decimals (`60.0`); `regex_replace` takes a 4th argument `true` to use the replacement as written. `hoppin hop import` uses them for Hop's Merge rows (diff field, pass-through fields), Split field to rows (enclosure), Select values number-to-text masks and Replace in string without regular expressions. ([#165])

### Fixed

- `hoppin hop import` wrote a wrong relative path to a Hop data set file when one of the folders was reached through a symbolic link (macOS's `/var` is `/private/var`). ([#171])
- Hop unit tests on the imported pipelines: 58 of 61 now pass (95 %, from 51), the 0.7.2 target. Fixes found by them: a Hop data set file is read by position like Hop does (its header names may differ from the field names); `regex_replace` replaces empty matches next to another match as Java and Python do (`\s*` → " " turns `a b` into ` a  b `); Hop data grid values and Replace in string replacements keep their leading and trailing spaces; a number in a condition (`AND(2; 3)` in a Formula) is true unless it is zero; Replace in string with `$` or `\` in a plain (non-regex) replacement no longer reads it as a group. ([#165])

## [0.7.1] - 2026-12-18

Quality fixes from the 0.7.0 review: Hop Formula's unary minus and `%` keep their precedence, joins of large key groups and cross joins stream instead of holding every pair in memory, and pipeline tests read expected files more strictly (NULL rows in one-column files, short rows, unclosed quotes, missing captures and missing columns).

**Pull requests:** #163, #164.

### Fixed

- `hoppin hop import`: Hop Formula's unary minus and `%` lost their precedence: `2 * -3` became `2 * 0 - 3` (−3 instead of −6), `[price] * -[qty]` became `price * 0 - qty` and `10 / 5%` became `10 / 5 / 100`. They are now written in parentheses (`2 * (0 - 3)`, `10 / (5 / 100)`); tests evaluate eleven such formulas. ([#163])
- `join`: a key that repeats many times on both sides, and every `how = "cross"`, built all of its pairs in memory at once (10,000 × 10,000 rows needed about 10 GB). Pairs are now made a batch at a time as they are sent on, and the right rows of one key spill to temporary files beyond half of `memory`, so memory no longer grows with the output. ([#163])
- Pipeline tests: in a one-column expected file an empty line is a NULL row (it was dropped, so one NULL row matched zero rows); a row with fewer or more values than the header and a quote that is never closed are errors (they were read silently); a captured row without one of the file's columns fails instead of counting as NULL; a step whose rows were not captured fails instead of counting as zero rows. ([#163])

## [0.7.0] - 2026-12-18

Apache Hop migration reaches its 0.7.0 file goal: 35.0 % of the pipelines and workflows in Hop 2.20's integration tests import (883 of 2,521, from 30.2 % in 0.6.3), and 51 of 61 runnable Hop unit tests pass on the imported pipelines. New steps and settings: `to-result` / `from-result` (rows passed between workflow actions), `xml-output` (XML from a template), `properties-input`, cross joins, checksum functions, file contents and regular expressions in `file-list`, any HTTP method in `http`; Hop's Formula, Join rows, Advanced XML output, Add a checksum, Properties input, Load file content and SQL Server bulk loader now import. Transforms with a Hoppin equivalent: 78.8 % (goal 80 %); see the [compatibility report](docs/hop-compat-report.md) for what is left. `hoppin hop analyze` now counts roadmap Phases 1–7 as released.

**Pull requests:** #153, #154, #155, #156, #157, #158, #159, #160, #161.

### Added

- `file-list` takes `regex` (a regular expression for the whole file name) instead of `pattern`, and `http` sends a server's own methods such as `LIST`. `hoppin hop import` converts Join rows with three or more inputs (a chain of cross joins), a Merge join without keys (a cross join), Calculator's square root and text addition (joined, as in Hop), and Get file names / Load file content masks that are not simple wildcards. In Hop 2.20's integration tests 10 more files import: 883 of 2,521 (35.0 %), the 0.7.0 target. ([#160])

- Step `properties-input` (rows from a Java `.properties` file) and `content = true` on `file-list` (each file's text as a column). `hoppin hop import` converts Hop's Properties input and Load file content in memory to them, SQL Server bulk loader to `db-output`, and Insert / update without updates to `mode = "insert-new"`. In Hop 2.20's integration tests 19 more files import (34.6 %). ([#159])

- Functions `md5`, `sha1`, `sha256`, `sha384`, `sha512`, `crc32` and `adler32` over one or more values. `hoppin hop import` converts Hop's Add a checksum to them, reads Get data from XML files given as a folder and a mask, and imports fields of type UUID, Internet Address and JSON as text. In Hop 2.20's integration tests 17 more files import (33.9 %). ([#158])

- Step `xml-output`: rows written into an XML document shaped by a template, with `{column}` values and `hoppin:each` on the elements that repeat per row or per group of rows; `<hoppin:xml>` copies XML held in a column. `hoppin hop import` converts Hop's XML Output (Advanced) element tree (loops, group by, attributes, document fragments, number and date formats) to it. In Hop 2.20's integration tests 15 more files import (33.2 %). ([#157])

- `join` takes `how = "cross"`: every left row with every right row, no `keys`. `hoppin hop import` converts Hop's Join rows (cartesian product) to a cross join and its condition to a `filter` after it. In Hop 2.20's integration tests 6 more files import (32.6 %). ([#156])

- `hoppin hop import`: Parquet file input and Text file input that read the files named in incoming rows now import when those rows come from a Get file names (through Select values / Dummy) or a one-row Generate rows: the input reads the files itself and the transforms that only named them are left out. Get rows from result without listed fields takes the columns handed on (`from-result` without `columns`). Workflow action `delete-files` takes `subfolders = true` (Hop's Delete files with subfolders). In Hop 2.20's integration tests 22 more files import (32.4 %). ([#155])

- `hoppin hop import` converts Hop's Formula to `calc` (common spreadsheet functions: IF, AND / OR / NOT, CONCATENATE, `&`, `^`, `%`, LEFT / RIGHT / MID, ROUND, DATE, TODAY, YEAR / MONTH / DAY, ISEVEN / ISODD, ...; a formula naming a field it replaced still works), and reads Text file input files listed the Hop 2 way (`<files>`). New functions `power(a, b)`, `today()`, `now()` and `make_date(year, month, day)`. In Hop 2.20's integration tests 18 more files import (31.5 %). ([#154])

- Steps `to-result` and `from-result`: a pipeline hands its rows to the workflow, and the next pipeline action reads them (columns by name, a missing one NULL; nothing when run on its own). `hoppin hop import` converts Hop's Copy rows to result and Get rows from result (with a `cast` for typed fields). In Hop 2.20's integration tests 15 more files import (30.8 %). ([#153])

### Changed

- `hoppin hop analyze` counts roadmap Phases 1–7 as released: a type that was planned for Phase 6 or 7 and is still missing makes its file partial, not planned. The [compatibility report](docs/hop-compat-report.md) and the roadmap show the 0.7.0 results. ([#161])

### Fixed

- Pipeline tests compare a number with the golden data set's number format: `#.0###` shows at most 4 decimals, so 0.12499924 matches `0.1250` (Hop unit tests import these formats). `hoppin hop import`: a Calculator constant keeps its spaces (`" - "`), and Group by with “ignore aggregate” leaves out the rows whose ignore field is true. Hop 2.20's `transforms` unit tests: 51 of the 61 runnable ones pass. ([#160])

## [0.6.3] - 2026-12-18

Output comparison you can trust for migration checks. Pipeline tests now compare by type: NULL is not empty text, numbers and dates compare by value, and a bug that let different times match (`10:00:00` and `1:00:00`) is fixed. On Hop 2.20's own `transforms` unit tests, 43 of the 51 runnable ones pass under the new `typed` comparison; the 8 that do not are listed in the [compatibility report](docs/hop-compat-report.md). Files from Hop 2.20's integration tests that import: 30.2 % (761 of 2,521).

**Pull requests:** #144, #149.

### Fixed

- Pipeline tests compared times wrongly: `10:00:00` matched `1:00:00` and `01:00:00` matched `0:10:00` (digits were joined without their places), and `01/02/2026` matched both 1 February and 2 January. Times now compare by hour, minute, second and fraction, and a date that can be read two ways only matches when a format names the order. ([#149])
- `hoppin hop import`: a Value mapper target left empty gives NULL as in Hop; Concat fields with a forced enclosure (`force_enclosure`) encloses each value; a data grid number with fixed decimals (`0.00`) keeps them (`2.50`); a Select values change from number to text with a mask such as `#.0` rounds as Hop's rounding type says. ([#149])

### Added

- Pipeline tests: `compare = "typed"` (default), `"strict"` or `"compatible"` on `[[expect]]`. In the expected CSV, an empty field without quotes is NULL and `""` is empty text. `formats` (`{ amount = "#,##0", day = "dd/MM/yyyy" }`) says how the file writes numbers and dates, and `types = { id = "number" }` reads text the step gives as a number. `hoppin hop import` fills both from Hop's data set fields. Hop 2.20's `transforms` unit tests: 43 of 51 pass under `typed`. ([#149])
- Functions `round_up(x[, places])` (away from zero) and `round_down(x[, places])` (toward zero). ([#149])
- JSON arrays into rows: `explode = "lines"` on `json-input` and `rest-input` makes the array inside each record (order lines inside an order) one row per element, repeating the record's other columns (`lines.sku`, `lines.qty`); `explode-index` adds the position, `explode-empty = "drop"` leaves out records with an empty array, and a list (`["lines", "lines.serials"]`) explodes arrays inside arrays. New step `json-explode` does the same for JSON text in a column (`path`, `fields`, `number`, `keep-empty`, `keep`). `hoppin hop import` converts Hop JSON input with paths such as `$.orders[*].lines[*].sku` to `explode`, and JSON input from a field with `$.items[*].sku` paths to `json-explode`. ([#144])
- Web editor: labels for the `json-explode`, `from-result` (an input), `to-result`, `xml-output`, `properties-input` and `repeat` steps and the workflow action `join` (named apart from the `join` step); `json-explode`'s `keep-empty` and `keep`, `xml-output`'s `compact` and `empty-elements`, `properties-input`'s `required` and `file-list`'s `content` are yes / no choices. `diff`'s `keep` is edited as a TOML table. ([#150])

### Changed

- Pipeline tests compare by type by default: NULL no longer matches empty text, and text such as `"001"` no longer matches the number 1 unless the column is listed in `types` or `compare = "compatible"`. A failure shows numbers without quotes and NULL as NULL. ([#149])

## [0.6.2] - 2026-12-17

Phase 5.2: reliability finished, and a large step in Apache Hop migration. Incremental loads with text keys no longer skip or repeat rows under case-, accent- or width-insensitive collations. The web editor shows what each output did when a run fails, catches up on schedules missed while it was stopped, exports run history, and can start with the computer (`hoppin service install`). Hop pipelines import far more often: several files as one input, Hop's own unit tests, JavaScript made of plain assignments, Get data from XML, Pipeline / Workflow executor, and more.

These notes also describe the Phase 7 work from #114–#127 (data grid, abort, log, file list, variables, REST, workflow checks, shell, synchronize after merge, JavaScript to `calc`, XML input, `run-each`, pipeline tests). Up to #123 it already shipped in the 0.6.1 packages, because the 0.6.1 tag was made after those merges, but the 0.6.1 notes did not list it.

**What you can do now**

- Read a month's files as one input:

  ```toml
  [[steps]]
  name = "売上"
  type = "csv-input"
  file = "data/売上_2026*.csv"
  ```

- Test a pipeline against expected rows with `hoppin test`, or from a workflow with the `run-tests` action; Hop unit tests import as such tests.
- See in the web editor whether a failed run wrote nothing, part of its outputs (rerun needed) or was cancelled.
- Start `hoppin serve` with the computer: `hoppin service install --folder ~/etl`.

**Hop 2.20 sample projects:** transforms with an equivalent 76.5 % (89.3 % without plugins Hoppin does not plan to support), actions 90.8 %, files that import 27.1 % (17.4 % at 0.6.1), 41 of 53 Hop unit tests with an importable pipeline pass ([report](docs/hop-compat-report.md)).

**Tests:** text keys in any collation on SQLite, PostgreSQL, MySQL, MariaDB, SQL Server and Oracle. Real Snowflake tests exist now but run only when started by hand with an account; they have not been run yet.

**Known limits**

- Real Snowflake remains untested until the opt-in tests are run on an account.
- A failure of a COMMIT itself can still leave earlier outputs written; the web editor now shows which.
- Hop Partial files: about 250 workflows only because of a child pipeline; JSON input from a field, rows to / from result, set variables and mappings are next ([report](docs/hop-compat-report.md#why-files-are-partial)).

**Pull requests:** #114, #115, #117, #118, #120, #121, #123, #124, #126, #127, #128, #129, #130, #131, #132, #133, #134, #135, #136, #137, #139, #140, #141, #142, #143, #145, #146, #147, #148. (#139–#148 were merged while the release was running on Windows and are in the 0.6.2 packages; the notes published with the release do not list them.)

### Added

- Workflow action `sql` takes `file` instead of `sql`: the statements are read from a `.sql` file when the action runs (`${...}` replaced). `hoppin hop import` converts Hop SQL actions that read their SQL from a file, and reads Hop's `T` / `F` flags in workflow actions. ([#137])
- File inputs read several files: `file = "data/売上_*.csv"` (`*` and `?` in the file name) reads every matching file in name order as one input, with the same columns (whole numbers and decimals mixed become decimals, other differences text). `hoppin hop import` turns Hop text file, Excel and JSON inputs that read a folder with a file mask into it; in Hop 2.20's integration tests 36 more pipelines import. ([#137])
- `hoppin hop import` converts Hop Concat fields (to `calc` with the new `csv_line(separator, enclosure, values...)` function) and Coalesce (to `calc` with `coalesce`), and trims CSV and text input fields that Hop trims. 3 more of Hop's own transform unit tests pass (41 of 53 that import). ([#137])
- Opt-in tests against a real Snowflake account (`HOPPIN_TEST_SNOWFLAKE=1`, `cargo test -p hoppin --test snowflake_live`): period replace of two months with another month left alone, CJK text, a second run with the same result, a rejected file that changes nothing, and the same load through `--stage`; the test table and its history rows are removed afterwards. A workflow runs them on GitHub Actions only when started by hand with the account in repository secrets ([Snowflake](docs/snowflake.md#testing-against-a-real-account)). ([#136])
- `sort` columns take `ignore-case` (`"名前 desc ignore-case"`) to compare text without letter case, and `validate` rules take `message`, the reason given instead of one that names the broken rule. `hoppin hop import` uses them for Sort rows fields that are not case-sensitive and for Data validator error descriptions, carries Hop's error field names over (a transform's error rows get its own names for the number of errors, descriptions, fields and, for a Data validator, error codes instead of `error_step` / `error_column` / `error_reason`), and reads text with Select values date format masks. On Hop's `transforms` sample project, 38 of the 53 unit tests whose pipelines import now pass. ([#130])
- `hoppin hop import` translates Apache Hop JavaScript (Modified JavaScript value) made of plain assignments into a `calc` step: text joins, arithmetic, comparisons, `? :`, common string methods, `Math.round` / `floor` / `ceil` / `abs`, `getVariable`. Other scripts stop the import with the line to rewrite. About half of the JavaScript steps in Hop's own samples now translate, and `hoppin hop analyze` tries them instead of marking every script as a rewrite. ([#123])
- [Apache Hop compatibility report](docs/hop-compat-report.md): how much of Hop 2.20's own sample projects Hoppin covers (transforms 73.4 %, actions 82.1 %; 85.7 % and 87.0 % without plugins Hoppin does not plan to support), file by file status, the largest gaps and how to reproduce it. ([#121])
- Steps `data-grid` (rows written in the definition, sent `repeat` times), `abort` (stops the run with an error, writing nothing, when more than `threshold` rows arrive), `log` (prints rows to standard error and passes them on) and `detect-empty` (one row of NULLs when its input is empty). `hoppin hop import` maps Apache Hop's Data grid, Generate rows, Abort, Write to log, Detect empty stream and Blocking transform to them. On the Hop 2.20 integration-test pipelines, 69.8 % of transforms now have an equivalent (was 44.3 %), and 205 pipelines import as ready (was 17). ([#114])
- Step `file-list`: one row per file or folder that matches a pattern (name, path, type, size, modified time, extension). `hoppin hop import` maps Apache Hop's Get file names (one folder) to it, and Get variables to a one-row `data-grid` or, when rows feed it, a `constant` step. Transforms with an equivalent in the Hop 2.20 integration tests: 72.3 % (4,444 of 6,144). ([#115])
- Step `http`: one web request per row (URL, method, headers, query parameters and body fixed or from columns), adding the response body, status code, time and headers as columns; 429 and 5xx are retried, and a request that cannot be sent rejects the row. `hoppin hop import` maps Apache Hop's REST client to it. Transforms with an equivalent in the Hop 2.20 integration tests: 73.4 % (4,507 of 6,144); 104 pipelines import as ready and 188 as ready with warnings. ([#117])
- Workflow actions `delete-folder`, `compare-files`, `create-file`, `write-file`, `set-variables` (values for the actions after it), `check` (compare a value: equal, less, greater, contains, in, empty, ...), `row-count` (rows of a table or query against a number), `check-db` (connections open) and `shell` (run a command; `${NAME}` filled in, other `${...}` left to the shell). `hoppin hop import` maps Apache Hop's Delete folders, Check files exist, File compare, Create file, Write to file, Set variables, Simple evaluation, Evaluate table content, Check DB connections and Shell to them. Actions with an equivalent in the Hop 2.20 integration tests: 82.1 % (was 73.3 %). ([#118])
- Step `db-sync`: applies the rows of a `diff` to a table by their flag (insert new, update changed, delete deleted; identical rows untouched), so a second run with the same input changes nothing. Tested on SQLite, PostgreSQL, MySQL, SQL Server and Oracle. `hoppin hop import` maps Apache Hop's Synchronize after merge to it. ([#120])

- Step `xml-input`: one row per element that a path finds (`/orders/order`), with columns from paths inside it (`customer`, `address/city`, `@id`); the file is read as a stream. `hoppin hop import` maps Apache Hop's Get data from XML (one file) to it. Transforms with an equivalent in the Hop 2.20 integration tests: 75.0 % (4,609 of 6,144); 121 pipelines import as ready. ([#124])
- Step `run-each`: runs another pipeline or workflow once per row, with parameters from the row's columns (`params`) and fixed values (`values`); a failed child stops the run unless `result` / `errors` / `message` columns are requested. `hoppin hop import` maps Apache Hop's Pipeline executor and Workflow executor (one row per run) to it. Transforms with an equivalent in the Hop 2.20 integration tests: 76.2 % (4,681 of 6,144). ([#126])
- Pipeline tests: a test file (`*.test.toml`) names a pipeline and the rows some of its steps must produce (CSV files, compared by value: `48` = `48.0`, `Y` = `true`, dates either way; optional sort order and column mapping), and can feed input steps from CSV files. `hoppin test` runs test files or folders (PASS / FAIL with the row and column that differ, `--json`), and the workflow action `run-tests` runs them. `hoppin hop import` converts Apache Hop pipeline unit tests with their data sets, and Run pipeline unit tests actions (the workflow import brings the tests and their pipelines). Actions with an equivalent in the Hop 2.20 integration tests: 90.8 % (was 82.1 %); 146 workflows import as ready (was 21). On Hop's `transforms` sample project, 31 of the 53 unit tests whose pipelines import pass (35 after [#129], 38 after [#130]) ([Pipeline tests](docs/tests.md)). ([#127])
- The web editor's **Tests** panel lists the pipeline tests in the folder `hoppin serve` was started in, runs one or all of them and shows the rows and columns that differ; the tested pipeline opens from the list. The palette names the `run-tests` action. ([#128])

- Web editor: a failed run says how it ended for what it writes: rolled back (nothing written), partly written (some outputs committed before another failed; each output is listed as written, rolled back or not uploaded, with how a rerun recovers it), or cancelled; a written run whose incremental checkpoint was not saved says so. The history shows the same states and marks a partly written run as recovered once a later run of it finishes. The engine reports what became of each output through `Progress::outputs()`. ([#132])

- Schedules catch up on starts missed while `hoppin serve` was stopped (or the computer slept): each schedule either runs once when it is back (the default) or skips to its next start, and the Schedules panel shows how many starts it missed, when, and the run that caught up. ([#134])
- Run history export: the History panel downloads every kept run as CSV (UTF-8 with BOM for spreadsheets; state, rows, outputs, trigger, problem) or JSON (`GET /api/pipeline/runs/export?format=csv|json`); passwords are never in it. ([#134])

- `hoppin service install|uninstall|status` starts `hoppin serve` with the computer under the current user, so schedules run without anyone starting it: a systemd user unit (Linux), a launchd agent (macOS) or a Task Scheduler task at boot (Windows; Task Scheduler asks for the account's password). `--folder`, `--port`, `--name` and `-- <serve options>` choose what it runs; `--dry-run` shows the file and commands. `hoppin serve --folder DIR` works in DIR. ([#135])
- Function `json_value(json, path)`: one value from JSON text (`$.data.items[0].name`, negative positions count from the end; objects and arrays come back as JSON text). `hoppin hop import` turns Hop JSON input that reads a field into a `calc` with it (one value per path; paths with `[*]` still stop the import); in Hop 2.20's integration tests 20 more pipelines and 16 more workflows import. ([#139])
- File inputs (`csv-input`, `excel-input`, `json-input`, `parquet-input`, `xml-input`) read `file = "https://..."`: the file is downloaded before the run, with optional `headers` (`{ Authorization = "Bearer ${API_TOKEN}" }`), retries on HTTP 429/5xx, and the URL shown without its query. ([#143])
- `hoppin hop import` converts Hop's HTTP client (GET, query parameters from fields) and HTTP post (headers and query parameters from fields, the request body from a field) to `http` steps. ([#141])
- `hoppin mcp` can check and run pipelines and workflows and work with Apache Hop projects: `pipeline_check` (`hoppin run --check`), `hop_analyze` and `hop_import` (new files only), and, with `--allow-execute`, `run_execute` and `test_execute`. With `--root`, the files a pipeline, workflow or test names, and the definitions it runs, must be inside the allowed folders too; workflows with `shell` actions are refused. ([#145])

### Changed

- The [Hop compatibility report](docs/hop-compat-report.md) has new numbers (transforms 76.5 %, files that import 27.1 %, 41 of 53 Hop unit tests pass) and a table of why files are partial. ([#137])
- ROADMAP: 0.6.2 finishes reliability (Phase 5.2), 0.7.0 concentrates on Apache Hop compatibility with measured targets (Phase 7), 0.8.0 brings the Python binding (Phase 8), 0.9.0 → 1.0.0 production operations and distribution (Phase 9); the web GUI ships in every release. ([#136])
- `hoppin hop import`, from differences Hop's own unit tests found: a CSV / text file input without a header row gets Hop's field names (a `rename` from `column_1`, ...; a byte order mark in a name is dropped); a field selected twice under two names in Select values is copied (it wrote an invalid definition before); several changes to one field in one transform (two replacements in Replace in string) become `calc` steps in a row (also an invalid definition before); Data grid and Generate rows dates with a format mask are read with it (`to_date` / `to_timestamp`; a time in the mask makes a timestamp). `hoppin test` also matches numbers with thousands separators (`444,444`) and dates in day-first or month-first order. ([#129])
- `cast` to boolean also reads `Y` and `N`, as Apache Hop writes booleans. ([#127])
- A pipeline run from a workflow now also gets the workflow's values for the `${NAME}`s it uses without declaring them (as Apache Hop variables reach child pipelines), so `set-variables` and workflow parameters reach it. Tests cover defaults, `--param`, action `params`, `set-variables`, child workflows and `--env-file`. ([#121])
- A branch may end at a `pass`, `abort`, `log` or `filter` step; its rows are dropped, as at the end of a branch in Apache Hop. ([#114]) An `http` step may end a branch too. ([#117])
- Web UI looks follow [shadcn/ui](https://ui.shadcn.com/): neutral colors, near-black primary buttons, outline / secondary / ghost / destructive buttons, 36px inputs with a focus ring, a tab list to switch between file check and pipelines, and cards with a light shadow. The vermilion accent stays for the encoding seal and the pipeline's inputs and outputs.
- README (English, Japanese, Chinese) and the `hoppin` crate description now lead with Hoppin as a lightweight, fast ETL tool and Apache Hop migration target, with CJK and multilingual data as one strength instead of the headline; a new "Why Hoppin" section lists the general strengths ([#140])
- Step `set-variables` (`columns = { "合計" = "TOTAL" }`, `defaults`): keeps the values of its one row as variables, which the actions after the pipeline in a workflow get as `${TOTAL}`; more than one row stops the run. `hoppin hop import` converts Hop's Set variables to it. In Hop 2.20's integration tests 14 more pipelines and 7 more workflows import. ([#147])

### Fixed

- Incremental `db-input` with text keys (or a text `incremental` column) under a collation that ignores case, accents, width or kana (MySQL's default `utf8mb4_0900_ai_ci`, SQL Server `CI_AI`, SQLite `NOCASE`, PostgreSQL non-deterministic ICU): the database compared the keys in another order than Hoppin, so the next run could read rows twice or miss them. The condition now makes the database compare in binary order (code points; UTF-16 code units on SQL Server, which Hoppin follows there). Tested on SQLite, PostgreSQL, MySQL, SQL Server and Oracle with `a`/`Z`, `á`, full-width, kana, CJK and characters beyond U+FFFF. When no key tells rows with the same value apart (a table without a primary key, a query without `incremental-key`) and there is no `lookback`, each run prints a warning with the fix. ([#133])
- The repository no longer tracks `.hoppin/history.sqlite` (the run history, schedules and saved connections of a `hoppin serve` started in the checkout; the committed copy was empty) or Playwright's `test-results/`. Both are in `.gitignore`, and CI fails when a file with local state (`.hoppin/`, test results, `*.state.json`, SQLite files) is committed. ([#131])
- Windows: `hoppin hop import` of a Hop unit test (directly or through a workflow's Run pipeline unit tests action) failed with "The filename, directory name, or volume label syntax is incorrect" when reading its data sets. The `hoppin service` tests also pass on Windows now. ([#142])
- Tests that failed on Windows (MCP path checks with a `/folder` path or a Windows path in a TOML string) or now and then on any system (two web inputs into one output arrive in either order), which stopped the 0.6.2 release run. ([#148])



## [0.6.1] - 2026-12-17

Phase 5.1: reliability. Incremental loads no longer miss rows that share a timestamp with the last row read, and they can read late rows again. A pipeline with several database outputs checks all of them before any commits. The web editor can stop a run, download every rejected row, and keeps its run history on disk.

**What you can do now**

- Sync by update time without losing rows written in the same second. The checkpoint keeps the last row's key, which is the table's primary key by default:

  ```toml
  [[steps]]
  name = "注文"
  type = "db-input"
  url = "${SHOP_URL}"
  table = "orders"
  incremental = "更新日時"
  lookback = "10m"        # also read rows written late, up to 10 minutes back
  ```

- Stop a run from the web editor, and download its rejected rows as CSV.
- Pass `--param DB_PASSWORD=…` for a name the pipeline only uses inside a URL.

**Tests** cover the following on SQLite, PostgreSQL, MySQL, SQL Server and Oracle:

- same-time, late and NULL rows;
- upserts run again (with `--full` too), which leave the table unchanged;
- a rerun after a COMMIT that failed in the second of two outputs;
- a damaged checkpoint file.

Snowflake gains seven mock failure cases. Real Snowflake is still untested.

**Performance:** CSV read/convert of 10M rows, re-measured on 0.6.0 on a cloud VM, is 1.3–1.6× faster than the build behind the published Hop comparison (4.0–5.8× Hop on a Mac M4). Peak memory on Linux is back to 12–13 MB.

**Known limits**

- Without `lookback`, a row committed late with a time before the last run is not read.
- Text keys compare by the database's collation.
- A failure of a COMMIT itself (not of loading or checks) can still leave earlier outputs written. The error says which outputs were written, and the next run repairs them when the outputs are upserts.

**Pull requests:** #86, #109, #110, #111.

### Fixed

- Web editor: a stopped pipeline no longer says that nothing was written when outputs in two databases were partly committed, and a cancelled workflow no longer says that nothing was written when actions had finished. ([#132])
- Web editor: the port field of a database connection sat on top of the password field
- Web editor: a run or preview with a database password typed in the page stopped with `unknown parameter <NAME>_PASSWORD`, because the password is only named inside the connection URL
- `hoppin run --param NAME=…` accepts a name the pipeline only uses as `${NAME}` (for example a password inside a URL default) instead of stopping with "unknown parameter". ([#110])
- Linux: peak memory of `hoppin` was about 2.3× higher than needed (28–30 MB instead of 12–13 MB for `inspect` / `convert` of 10M CSV rows, 33 → 14 MB when writing a 200,000-row CSV to `.xlsx`) on systems where transparent huge pages are always on: mimalloc backed its arenas with 2 MB pages. mimalloc is now built without them; speed is unchanged and macOS / Windows are not affected ([#86])
- Incremental loads no longer miss rows that get the same time as the last row read. The checkpoint now saves the last row's key too (`incremental-key`, by default the table's primary key) and reads `updated > t OR (updated = t AND id > k)`. Dates and timestamps are written as typed literals on Oracle. ([#110])
- A pipeline with several database outputs no longer writes the first outputs when a later one fails on a missing table, a duplicate key or a value that does not fit. Every database output now loads and checks its rows before the first one commits. ([#110])

### Added

- Run history on disk: `hoppin serve` keeps every run started from the web editor in `.hoppin/history.sqlite` (in the folder it was started in) for 90 days: start time, result, rows read, written and rejected, time, counts per step, a fingerprint of the definition, and the pipeline to open or run again. Passwords are never stored (a password written into a URL is masked); runs going when the server stopped are marked so. `--history FILE`, `--keep-days N` (0 keeps all) and `--no-history`; `GET /api/pipeline/runs` now answers `{runs, store}`
- Web editor: rows per second for each step while a run goes, next to its row count; the history lists rejected rows and the definition each run ran
- `lookback` on an incremental `db-input` reads again the rows from a window before the last value (`"30m"`, `"2d"`, or a number), for rows written late. `incremental-nulls = "every-run"` reads rows with no value on every run. Both stop with a hint when a `db-output` would add the rows twice. `hoppin db copy` gains `--incremental-key` and `--lookback`. ([#110])
- Tests for same-time, late and NULL rows on five databases, for running upserts again without changes, and for reruns after a partial failure. ([#110])
- CSV benchmarks re-measured on 0.6.0 (10M rows, cloud VM): 1.3–1.6× faster than the build behind the published Hop comparison. See `benchmarks/README.md`. ([#110])
- More Snowflake mock tests for failures: a refused upload, a bad row after files went up, more than 1,000 files (two `COPY` statements), a failed second `COPY`, stage files that cannot be deleted, and a rollback after the copy. Files uploaded before a failure that stops the run ahead of `COPY` are now deleted. Files are kept only when Snowflake has seen them. ([#110])
- Web editor: **Stop** cancels a running pipeline or workflow; it ends after the current batch of rows (a workflow before its next action) and writes nothing. Every row a run rejects (not only the first ones in the report) can be downloaded as CSV (step, file, row, column, reason, then the row's values; UTF-8 with BOM for spreadsheets) from the run's banner or the history. New API `POST /api/pipeline/run/{id}/cancel` and `GET /api/pipeline/runs/{id}/rejected`. Engine: `RunOptions::cancel` and `RunOptions::reject_file`
- Web editor: **Schedules** runs the open pipeline or workflow every N minutes (5–1440), every day, on chosen weekdays or on a day of each month, at a time on the computer's clock, while `hoppin serve` is running. Schedules are kept in the history database (without passwords; password parameters with no value are listed as environment variables `hoppin serve` needs), can be paused, edited, opened and deleted, and the runs they start are marked in the history. New API `GET/POST /api/schedules`, `GET/DELETE /api/schedules/{id}`
- Web editor: database connections can be saved for other pipelines (name and URL, never the password) and picked from **Use a saved connection**. Their passwords can be kept in the computer's credential store (Keychain on macOS, Credential Manager on Windows, Secret Service on Linux) under `<NAME>_PASSWORD`; previews, runs, connection tests and scheduled runs use a kept password when none is typed or set as an environment variable. `hoppin serve --no-keychain` never touches the credential store. New API `GET/POST /api/connections`, `DELETE /api/connections/{name}`
- Web editor: a failed workflow can be resumed from the action that failed (**Resume from …**): the actions that succeeded before it are not run again. New API `POST /api/pipeline/runs/{id}/resume`. Engine: `RunOptions::resume_from` starts a workflow at the named action
- Web editor: **Find** lists the pipelines and workflows in the folder `hoppin serve` was started in (Hoppin `.toml` definitions and Hop `.hpl` files, newest first), searched by name, description, path, step name or step type, and opens them. **New** offers templates in the page's language: clean a CSV file, load Excel into a database, monthly totals by store, join two files, copy a table between databases, and a monthly workflow with a failure notice. New API `GET /api/pipeline/files?q=`, `GET /api/pipeline/file?path=`
- Web editor: the step list has the new steps **Data grid** (an input), **Stop the run**, **Write to log** and **Detect no rows**
- Web editor: labels in 5 languages for the `http` step and the new workflow actions (delete folder, compare files, create / write file, set variables, check a value, check row count, check database connection, run command); yes / no switches for `fail-if-none`, `fail-if-exists` and `append`
- Web editor: the `db-sync` step is listed with the outputs, as **Sync to database** (it was missing from the list of step types, so error messages for an unknown type did not name it either)
- Web editor: the `xml-input` and `run-each` steps are in the step list, as **XML input** and **Run for each row**
- Web editor: CJK input: the step list has a search box, and searches (steps, **Find**) ignore full-width / half-width forms, case, and hiragana vs katakana (`ＣＳＶ` finds CSV, `うりあげ` finds ウリアゲ); a port typed with full-width digits works; connection URLs show database and user names in their own letters instead of `%E5%A3%B2…`

### Changed

- A damaged checkpoint file stops the run with how to recover. `--full` then reads everything and keeps the damaged file as `.json.broken`. Checkpoints are flushed to disk before they replace the old file. ([#110])

## [0.6.0] - 2026-12-17

Roadmap Phase 5: connectors and bulk loads. Snowflake loads large files with `COPY INTO` through an external stage. Hoppin now reads and writes SQL Server, Oracle, JSON, REST APIs, Parquet, Amazon S3 and SFTP. It loads databases in bulk, upserts by key and reads incrementally. The web UI gains a pipeline and workflow editor, which was started early from Phase 6.

![The pipeline editor: a CSV input, a filter with matching and non-matching rows, a group-by and two CSV outputs](https://raw.githubusercontent.com/kent-tokyo/hoppin/main/docs/images/pipeline-editor-0.6.0.png)

**What you can do now**

- Sync a table between databases incrementally, from the command line or from a pipeline:

  ```sh
  hoppin db copy --from "$SHOP_URL" --table orders --to "$DWH_URL" \
                 --mode upsert --incremental updated_at --state orders.state.json
  ```

  `--keys` can be left out when the target has a primary key. Each run reads only the new rows and commits in one transaction. The checkpoint is saved only after the commit.
- Build, preview and run pipelines and workflows in the browser (`hoppin serve`). You can open an Apache Hop `.hpl` file there and download the result as `.hoppin.toml`.
- Read and write `s3://` and `sftp://` paths in every file step. Write Parquet without rounding decimals.

**Performance** (`benchmarks/load/load_tests.py`, cloud VM with 4 vCPU, 1M rows)

Each run loads 1M rows into a table with Chinese column names, CJK text and `DECIMAL(18,4)` amounts, replacing the old rows in one transaction. Every database passed the exact-total, duplicate-key, killed-halfway and incremental checks. 10M rows into PostgreSQL took 49 s at 50 MB.

| Database | Load | Peak memory |
|---|---:|---:|
| SQLite | 2.6 s | 43 MB |
| PostgreSQL | 7.4 s | 49 MB |
| Oracle | 7.7 s | 48 MB |
| SQL Server | 13.2 s | 60 MB |
| MySQL | 13.8 s | 43 MB |

Adding rows to an empty PostgreSQL table now uses `COPY`: 4.5 s → 2.8 s for 1M rows. Details are in `benchmarks/README.md`.

**Apache Hop compatibility** (`hoppin hop analyze` on Hop 2.20's integration tests: 1,570 pipelines, 951 workflows)

- 2,720 of 6,144 transforms (44.3%) have a Hoppin equivalent.
- Pipelines and workflows waiting for this phase fell from 186 / 310 to 5 / 303. The workflows still waiting need Phase 6 (pipeline unit tests).
- The MySQL bulk loader's REPLACE and IGNORE options, Hop's Parquet output, Insert / update, Update and Delete, JSON input, and SQL Server and Oracle connections now convert.

**Known limits**

- Snowflake bulk loads need an external stage on Amazon S3 (`--stage`); internal stages with `PUT` are not supported by the Snowflake driver Hoppin uses. Without `--stage`, rows go in with batched inserts.
- Not converted yet from Hop: XML, Kafka, Google Sheets, BigQuery, FTP and the Oracle, SQL Server and Redshift bulk loaders. `hoppin hop analyze` lists them as "not yet".
- Reading from SQLite is about 7 s per 1M rows. SQLite also adds `DECIMAL` values as floating-point numbers.
- The web editor cannot debug a run step by step yet, and it has no scheduler.

**Pull requests since 0.5.1:** [#84](https://github.com/kent-tokyo/hoppin/pull/84) docs for 0.5.0 · [#85](https://github.com/kent-tokyo/hoppin/pull/85) Excel in the web UI · [#87](https://github.com/kent-tokyo/hoppin/pull/87) visual pipeline editor · [#88](https://github.com/kent-tokyo/hoppin/pull/88) PostgreSQL COPY and direct loads · [#89](https://github.com/kent-tokyo/hoppin/pull/89) upsert, update, delete · [#90](https://github.com/kent-tokyo/hoppin/pull/90) preview and run from the editor · [#91](https://github.com/kent-tokyo/hoppin/pull/91) incremental loads · [#92](https://github.com/kent-tokyo/hoppin/pull/92) live row counts · [#93](https://github.com/kent-tokyo/hoppin/pull/93) database connections in the editor · [#94](https://github.com/kent-tokyo/hoppin/pull/94) `hoppin db copy` · [#95](https://github.com/kent-tokyo/hoppin/pull/95) run history · [#96](https://github.com/kent-tokyo/hoppin/pull/96) JSON / JSON Lines · [#97](https://github.com/kent-tokyo/hoppin/pull/97) REST API input · [#98](https://github.com/kent-tokyo/hoppin/pull/98) workflow editor · [#99](https://github.com/kent-tokyo/hoppin/pull/99) SQL Server · [#100](https://github.com/kent-tokyo/hoppin/pull/100) Oracle · [#101](https://github.com/kent-tokyo/hoppin/pull/101) Parquet · [#102](https://github.com/kent-tokyo/hoppin/pull/102) Amazon S3 · [#103](https://github.com/kent-tokyo/hoppin/pull/103) SFTP · [#104](https://github.com/kent-tokyo/hoppin/pull/104) step rename fix · [#105](https://github.com/kent-tokyo/hoppin/pull/105) column table, undo / redo · [#106](https://github.com/kent-tokyo/hoppin/pull/106) load tests, insert-new · [#107](https://github.com/kent-tokyo/hoppin/pull/107) release notes, copy safety · [#108](https://github.com/kent-tokyo/hoppin/pull/108) Snowflake `COPY INTO`

### Fixed

- `copy-files` / `move-files`: with `if-exists = "fail"`, every target is checked before anything is copied or moved, so a conflict no longer leaves part of the files copied; copying or moving a file onto itself (which emptied it with `overwrite`) and onto a folder now stop with a clear message ([#107])
- `hoppin hop analyze`: steps and connections planned for a released phase but not done yet read "not yet (was planned for Phase 5)" instead of "planned: Phase 5"; an unsupported database connection suggests exporting to CSV or Parquet ([#107])
- Web editor: renaming a step no longer rewrites settings that only happen to hold the same text, such as an output table or file called like the step (an output could have been written to another table). Only hops, the layout and settings that name a step (`left`/`right`, `from`, `head`/`tail`, `reference`/`compare`, a switch's next steps) follow the new name
- `hoppin hop analyze`: a workflow that runs a workflow that runs a file needing changes is now reported as partial however deep the chain, also when workflows run each other ([#106])
- An upsert into MySQL or MariaDB with a key twice in the input now says so and how to fix it, instead of showing the database's duplicate-entry error for the stage table ([#106])

### Security

- `hoppin serve` answers only requests addressed to `localhost` or an IP address, so a web page on another site cannot reach the API by pointing its own name at the computer (DNS rebinding)

### Added

- Snowflake bulk loads: `hoppin replace --execute --stage @DB.SCHEMA.STAGE --stage-url s3://bucket/folder` writes the rows as gzip CSV files (500,000 rows each, every value quoted, so empty strings, NULLs, line breaks and CJK text arrive unchanged) to a new folder of the run behind an external stage. It loads them into the temporary table with `COPY INTO … ON_ERROR = ABORT_STATEMENT`, checks that every row arrived, and deletes the files. When the copy fails, the files are kept so you can look at them. The exact amount totals, the transaction and the load history work as before. Uploads use the usual `AWS_*` settings. The dry run says which way the rows will be loaded ([#108])
- Load tests (`benchmarks/load/load_tests.py`): 1M rows with Japanese and Chinese table and column names and `DECIMAL(18,4)` amounts into SQLite, PostgreSQL, MySQL, SQL Server and Oracle, checking the exact total, duplicate keys in an upsert, a reload killed halfway, incremental reruns and peak memory; results in `benchmarks/README.md` ([#106])
- `db-output` `mode = "insert-new"` adds only rows whose key is not in the table yet (like `INSERT IGNORE`), and `keys` may be left out to use the table's primary key, also in `hoppin db copy`. `hoppin hop import` converts the MySQL bulk loader's REPLACE (upsert) and IGNORE (insert-new) options instead of stopping ([#106])
- Web editor: a column table for select, remove, rename and cast steps (read the columns coming in, then tick, rename or type them; columns no longer coming in are flagged), the step a run or preview stopped at is marked on the canvas and selected, undo / redo (buttons, Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y; one drag is one step) and **Arrange** to lay the steps out along the hops. Parquet steps get their names in every UI language
- Tests for the web editor: unit tests (`npm test`), a check that opening and saving every Hop sample in the editor keeps what the engine reads, and browser tests (`npm run e2e`, Playwright) for renaming, TOML download and reopen, preview, runs and workflows, run in CI when the web UI or its server changes
- SFTP: every file step reads and writes `sftp://user@host[:port]/path` (`/~/` for the home folder). The host key must be in known_hosts (an unknown key stops with its fingerprint and the `ssh-keyscan` line; a changed key always stops); sign in with a password (URL or `HOPPIN_SFTP_PASSWORD`) or a private key (`HOPPIN_SFTP_KEY` or `~/.ssh/id_*`). Uploads go to a temporary name and are renamed into place; missing folders are created. `hoppin hop import` keeps `sftp://` file names but drops their passwords ([#103])
- Amazon S3: every file step reads and writes `s3://bucket/key` (CSV, Excel, JSON, Parquet). Inputs are downloaded before the run; outputs are uploaded only after every output has committed. Credentials and region come from the usual AWS environment variables; `AWS_ENDPOINT_URL` points at MinIO or other S3-compatible storage; large files go up in parts ([#102])
- Apache Parquet: `parquet-input` (pick `columns`; `DECIMAL`, integers, dates and timestamps keep their types and digits) and `parquet-output` (`compression` = `snappy`, `zstd` or `none`; types from the rows, decimals never rounded). 1M rows convert from CSV in about 1.2 s. `hoppin hop import` converts Hop's Parquet output ([#101])
- Oracle (19c or later, 23ai): `oracle://user:password@host:1521/SERVICE_NAME` works everywhere a database URL does: `db-input`, `db-output` (append, truncate, upsert, update, delete via `MERGE`), incremental reads, `db-lookup`, `hoppin db check / export / load / copy`. Hoppin talks to the server directly, with no Oracle Client to install. Lower-case unquoted names (`sales`) find the upper-case tables Oracle made from them; `--create` makes `VARCHAR2(n CHAR)` columns so CJK text fits by characters; `hoppin db check` warns about non-`AL32UTF8` databases and byte-sized columns; `NUMBER(14,2)` values read as `1234.50`. Loads send 10,000 rows per array insert (1M rows in about 21 s). `hoppin hop import` converts Hop's Oracle connections (by service name) ([#100])
- SQL Server (2016 or later, Azure SQL): `sqlserver://user:password@host:1433/database` works everywhere a database URL does: `db-input`, `db-output` (append, truncate, upsert, update, delete), incremental reads, `db-lookup`, `hoppin db check / export / load / copy` (`--create` makes `nvarchar` columns). Text goes as Unicode; `hoppin db check --table` warns about `varchar` columns that would turn CJK text into `?`. Loads send 20,000 rows per statement (1M rows in about 8 s). `hoppin hop import` converts Hop's MSSQL connections ([#99])
- REST APIs: `rest-input` reads rows from a JSON web API page by page (next-page URL or cursor in the response, page numbers, or the `Link` header), with request headers such as `Authorization = "Bearer ${API_TOKEN}"`, GET or POST, and retries on HTTP 429 / 5xx. URLs in messages leave out the query, and headers are never shown ([#97])
- JSON and JSON Lines: `json-input` (an array, found with `path = "data.items"` if nested, or one object per line; nested objects become `a.b` columns, numbers keep their exact digits) and `json-output` (`lines` or `array`). `hoppin hop import` converts Hop's JSON input when its JSONPaths read one array (`$.data.items[*].name`) ([#96])
- `hoppin db copy`: copy a table or query from one database to another (PostgreSQL, MySQL, MariaDB, SQLite) in one transaction; `--create` creates a missing target table with types mapped for the target database (exact decimals, text lengths, `--keys` as primary key); upsert, truncate and incremental options as in pipelines ([#94])
- Incremental loads from databases: `db-input` `incremental = "<column>"` reads only rows above the highest value of the last successful run, kept in `<definition>.state.json` and saved only after every output has committed; `hoppin run --full` reads everything; `--json` lists the checkpoints ([#91])
- Upsert, update and delete by key: `db-output` `mode = "upsert"`, `"update"` or `"delete"` with `keys` and optional `update` columns, on PostgreSQL, MySQL, MariaDB and SQLite (no unique index needed; a key twice in the input stops the load). `hoppin hop import` converts Hop's Insert / update, Update and Delete ([#89])
- Pipeline editor in the web UI (roadmap Phase 6): build a pipeline on a canvas by adding steps from a list (all step types), dragging them into place and connecting them; set each hop's rows (all, rows that match, rows that do not match, error rows) and each step's settings; open a pipeline file or an Apache Hop `.hpl` pipeline (drawn where Hop drew it, with what was not carried over listed) and download the result as a `.hoppin.toml` file for `hoppin run`. Every change is checked with Hoppin's own parser and the step or hop at fault is highlighted. New API under `/api/pipeline/`
- Pipeline files: an optional `[layout]` section keeps where the editor draws each step (filled from the Hop canvas by `hoppin hop import`, ignored when running), and `excel-input` takes `range = "B3:F200"`
- Pipeline editor: **Preview rows** runs the selected step and the steps before it (nothing is written; later steps are replaced by temporary CSV files) and shows the first 100 rows on each of its hops with column types; **Run** runs the whole pipeline. Both show the rows through each step on the canvas, and run problems point at the step. New API `POST /api/pipeline/preview` and `POST /api/pipeline/run`
- Pipeline editor: rows through each step count up live on the canvas while a run goes on, with the time so far. `POST /api/pipeline/run` now starts the run and answers its id; `GET /api/pipeline/run/{id}` gives the counts so far and, once done, how it ended. In the engine, `RunOptions::progress` takes a `runner::Progress` that is updated after every batch of 1024 rows
- Pipeline editor: database connections (PostgreSQL, MySQL, MariaDB, SQLite) under the pipeline's settings, with a connection test that lists the tables. A connection is saved as a `NAME_URL` parameter with the password as `${NAME_PASSWORD}`; the password typed in the editor stays in the page and is passed to previews and runs, never written to the file. Database steps pick a connection and suggest table names. New API `POST /api/db/test`
- Pipeline editor: run history (runs since `hoppin serve` started, with result, rows, time and the problem) where a run can be opened or run again, and a **Run again** button after a run stops. New API `GET /api/pipeline/runs`, `GET /api/pipeline/runs/{id}`, `POST /api/pipeline/runs/{id}/again`
- Web UI: labels for the JSON input and output steps in all five languages
- Workflow editor in the web UI: **New** → **Workflow** builds a workflow on the same canvas (actions from a list; hops on success, on failure or always; retries and parallel settings), opens workflow files, checks every change with Hoppin's parser and runs it, showing how each action went. Workflow files take an optional `[layout]` section like pipeline files. The editor also names the JSON and REST API steps in every UI language
- Excel in the web UI (roadmap Phase 6): drop an `.xlsx`, `.xlsm`, `.xlsb`, `.xls` or `.ods` file to see the sheet with row numbers and column letters and the table as Hoppin reads it. Switch sheets with tabs, choose the header row (click a row number) and the number of header rows, and drag over cells to read only that range; errors such as a password-protected workbook are shown in the UI language. New API `POST /api/excel`. `--range B3:F200` reads only part of a sheet in `hoppin inspect`, `convert` and `replace` (`B3:F` to the last row, `A:F` whole columns)
- Bulk loads (roadmap Phase 5): `db-output` loads with `COPY` on PostgreSQL and, when adding rows, straight into the table inside the transaction instead of through a stage table (1M rows: PostgreSQL 4.5 s → 2.8 s, MySQL 8.4 s → 6.3 s). `hoppin hop import` converts Apache Hop's PostgreSQL and MySQL bulk loaders to `db-output` ([#88])

## [0.5.1] - 2026-12-17

Roadmap Phase 4.1: migration accuracy. `hoppin hop analyze` reports what runs with this version, and Hop file copy / move settings carry over.

### Added

- Migration status (roadmap Phase 4.1): `hoppin hop analyze` sorts pipelines and workflows into Ready, Ready with warnings, Partial, Planned and Unsupported for the current version, by converting each file as `hoppin hop import` would, and shows the reasons; the cumulative table is labelled as including planned work. A workflow that runs a file that is not ready is Partial ([#82])
- Copy and move settings: `if-exists` (`fail`, `overwrite`, `skip`, `rename`), `subfolders` and `to-file` for `copy-files` and `move-files`; Hop Copy / Move files keep these settings, and an action with several source folders becomes one action per source ([#82])

### Changed

- Documentation brought up to date with 0.5.0: the READMEs (English, Japanese, Simplified Chinese) describe pipelines and workflows, and the English period replace page gets the row filter, unpivot and `--max-change` sections ([#84])

### Fixed

- `hoppin hop analyze` no longer says that only Phases 1 and 2 are released ([#82])
- Hop Copy files without “replace existing files” now leaves existing files alone, as Hop does, instead of failing ([#82])

## [0.5.0] - 2026-12-17

Roadmap Phase 4: workflows. Workflow files run pipelines, child workflows, SQL and file actions along success / failure / always hops, with retries, parallel branches and webhook notifications; Apache Hop workflows (`.hwf`) are imported with the pipelines they run. Variables follow one documented precedence, `hoppin vars` shows them, and `hoppin run --json` prints results as JSON.

### Added

- Workflow retries, parallel branches and notifications (roadmap Phase 4): any action can have `retries` and `retry-wait`; `parallel = true` runs an action's branches at the same time and waits for all of them; `notify` actions post a message to a webhook. Imported Hop actions marked parallel keep it ([#80])
- Variables (roadmap Phase 4): `--env-file FILE` (`NAME=VALUE` lines) for `hoppin run`, after `--param` and environment variables and before the defaults; `${NAME:-text}` fallbacks; `hoppin vars` lists every value a pipeline or workflow would run with, where it came from and names without a value, masking secrets. `hoppin run --json` prints the result of a pipeline or workflow (or the error) as JSON ([#79])
- Workflow import (roadmap Phase 4): `hoppin hop import` converts Apache Hop workflows (`.hwf`) with Pipeline, Workflow, SQL, File exists, Copy / Move files, Delete file(s), Create folder, Write to log, Wait for, Dummy, Success and Abort actions, and imports every pipeline and workflow they run next to its Hop file. `hoppin hop analyze` counts these actions as supported ([#78])
- Workflows (roadmap Phase 4): workflow files list actions (run a pipeline or child workflow, SQL, check / copy / move / delete files, create folders, log, wait, success, fail) and hops followed on success, failure or always. `hoppin run` runs them, passes parameters to child pipelines and workflows, prints each action and exits with 1 on failure. See [docs/workflows.md](docs/workflows.md) ([#77])

## [0.4.1] - 2026-12-17

Completes roadmap Phase 3 with slowly changing dimensions.

### Added

- Slowly changing dimensions (roadmap Phase 3): `dimension` steps keep a type 2 dimension in a database table: new natural keys get the next technical key, changed columns close the current version and add a new one (or overwrite it), and each row gets its version's technical key. The changes are written in one transaction with the outputs. `hoppin hop import` converts Dimension lookup/update ([#75])

## [0.4.0] - 2026-12-17

Roadmap Phase 3 (standard transforms): joins, lookups, routing, validation, pivots, window functions and change detection, with Apache Hop imports for each. Every step that holds rows keeps within `memory` and spills to temporary files beyond it.

### Added

- Change detection (roadmap Phase 3): `diff` steps compare the rows of two steps on key columns and flag each row `identical`, `changed`, `new` or `deleted`, sorting both inputs within `memory`. `hoppin hop import` converts Merge rows (diff) ([#73])
- Earlier and later rows (roadmap Phase 3): `window` steps add `lag(列, n)` and `lead(列, n)` columns within groups of neighbouring rows, holding only as many rows as the largest offset. `hoppin hop import` converts Analytic query ([#72])
- Pivot and unpivot (roadmap Phase 3): `pivot` steps turn rows into columns (one row per group, a column per key value, values combined with `last`, `sum`, `count` and other aggregates) and `unpivot` steps turn columns into rows (a label column and one or more value columns). `hoppin hop import` converts Row denormaliser and Row normaliser ([#71])
- Sequences and splitting (roadmap Phase 3): `sequence` steps number rows (start, increment, maximum, restart when columns change), `split` steps cut a column into several columns and `split-rows` steps into one row per part, at a separator or a regular expression. `hoppin hop import` converts Add sequence, Add value fields changing sequence, Field splitter and Split field to rows ([#70])
- Database lookups (roadmap Phase 3): `db-lookup` steps add columns from a database table or query, read once at the start (first row per key, as in Apache Hop); `lookup` steps get `keep = "first"`. `hoppin hop import` converts Database lookup ([#69])
- Data validation (roadmap Phase 3): `validate` steps check columns against rules (required, type, minimum / maximum, length, regular expression, allowed values) and reject rows that break one with the column and the reason, to an error route or the report. `hoppin hop import` converts Data validator ([#68])
- Row routing (roadmap Phase 3): `switch` steps send each row to the next step named for its value (with a default, or matching on contained text) and `append` steps pass all rows of one step, then all rows of another. `hoppin hop import` converts Switch / case and Append streams ([#67])
- Joins and lookups (roadmap Phase 3): `join` steps (inner, left, right and full joins on key columns, output sorted by the key, duplicate column names get `_1` as in Apache Hop) and `lookup` steps (add columns from a lookup table, with defaults for rows without a match). Both read their two inputs as rows arrive, so joining a step with itself cannot deadlock, and keep what they hold within `memory`, spilling to temporary files beyond it. `hoppin hop import` converts Merge join and Stream lookup ([#66])

### Fixed

- `hoppin hop analyze` no longer says that Phase 1 is unreleased ([#66])

## [0.3.1] - 2026-12-17

The first published release with the Phase 0–2 work: 0.3.0 was tagged but its crates could not be published (see Fixed), so it is not on crates.io and has no GitHub Release. 0.3.1 also starts roadmap Phase 3.

### Added

- Value transforms (roadmap Phase 3): `calc` steps set columns from expressions (exact arithmetic, `case when`, more than 50 functions for text, numbers, dates, empty values and conversions such as `round`, `trim`, `regex_replace`, `add_months`, `format_date`, `coalesce`); `map` steps replace values by a table; `if-null` steps fill empty values. Filter conditions use the same expressions. `hoppin hop import` converts Calculator, String operations, Replace in string, Strings cut, Set field value to a constant, Null if, Value mapper and If null ([#64])
- Sorting and aggregation (roadmap Phase 3): `sort` steps (several columns, descending, stable), `group-by` steps (`sum`, `avg`, `min`, `max`, `count`, `count_distinct`, `first`, `last`, `concat`, exact decimal sums) and `unique` steps. Sorts and aggregation keep at most `memory` (default 256 MB) and spill to temporary files beyond it, so input larger than memory works. `hoppin hop import` converts Sort rows, Group by, Memory group by, Unique rows and Unique rows (HashSet) ([#65])

### Fixed

- Publishing to crates.io: `hoppin-excel` used `hoppin-engine` in its tests while `hoppin-engine` now depends on `hoppin-excel`, which made `cargo publish` stop before uploading anything. The test-only dependency is no longer published ([#65])

## [0.3.0] - 2026-12-17

Apache Hop catch-up, roadmap Phases 0–2: Hop project analysis, import and comparison, pipeline definition files and the graph engine. Phases 0 and 1 were planned as 0.2.0; they ship together with Phase 2, so there is no 0.2.0.

### Added

- Graph engine (roadmap Phase 2): pipeline definitions can have several inputs and outputs, branches (`send = "copy"` / `"distribute"`), merges, a filter's `when = "false"` route and `when = "error"` routes that get rejected rows with `error_step`, `error_column` and `error_reason`. Steps run in parallel over bounded queues (a plain chain stays on one thread, as fast as before); outputs are committed together at the end, so a failed run writes nothing. `hoppin run` lists each step's rows. `hoppin hop import` converts Hop pipelines with branches, merges, filter true / false targets and error handling ([#61])
- `hoppin hop compare pipeline.hpl`: runs a pipeline with Apache Hop (`--hop` folder or `HOP_HOME`, parameters and extra `hop-run` arguments passed on) or takes the file Hop wrote (`--hop-output`), runs it with Hoppin into a temporary folder, and compares the outputs row by row: equal numbers in different formats match, the first differences are listed with row, column and values, `--ignore-order` sorts first. Exit status 0 same / 2 different ([#60])
- `db-input` / `db-output` pipeline steps (PostgreSQL, MySQL, MariaDB, SQLite): read a query or table; add rows to a table in one transaction, optionally deleting the old rows in the same transaction (`truncate = true`), with values converted to the column types and a stop before the table is changed when one does not fit. `hoppin hop import` converts table input and table output, turning connections into `${NAME_URL}` parameters without copying passwords. Parameter defaults may use other parameters ([#59])
- Pipeline definitions and `hoppin run`: a TOML file lists the steps of a pipeline (CSV / Excel input, select, remove, rename, constant, cast, filter, CSV / Excel output) with `${PARAMETERS}`; `hoppin run [--param NAME=VALUE] [--check] pipeline.toml` runs it, or with `--check` only checks the columns of every step. Filter conditions (`金額 >= 0 and 区分 in ('通常', '返品')`) compare numbers as exact decimals, including business formats in the data (`12,000`, `▲300`), and reject rows that cannot be compared instead of dropping them. Unknown settings, step types, columns and parameters get a “did you mean” hint. See `docs/pipelines.md` ([#58])
- `hoppin hop import pipeline.hpl`: converts an Apache Hop pipeline (one chain: CSV / text / Excel input, Select Values, Filter Rows incl. nested AND / OR / NOT and IN LIST, Add Constants, Dummy, text file output, Excel writer) to a pipeline definition; parameters and the project / environment variables it uses become `[parameters]`. Settings that are not carried over are listed; a pipeline that needs a later roadmap phase stops with the reason ([#58])
- `hoppin hop analyze <project folder | file>`: reads Apache Hop pipelines (`.hpl`), workflows (`.hwf`) and project settings (`project-config.json`, environment files with `--env`, `metadata/rdbms` connections, nested projects) and reports what it takes to move them to Hoppin: transform and action types with Hoppin's support (equivalent today, planned phase, needs a rewrite, not planned), how many pipelines and workflows each roadmap phase covers, and warnings for undefined variables, connections without a definition and pipelines that are run but do not exist. `--json` for the full report. Checked against all 2,982 `.hpl` / `.hwf` files in the Apache Hop 2.20 source release. New crate `hoppin-hop` (now published) ([#57])
- Unpivot reports with one column per month: `--unpivot 2026年4月..2027年3月 --unpivot-to 対象月,金額` turns the month columns (a list, or a range in the file's order) into rows of a name column and a value column, for `hoppin replace` and `hoppin db load`. When the name column is the period column, labels such as `2026年4月`, `令和8年4月`, `2026/04`, `202604` or `2026년 4월` become `202604` (or `2026-04-01` for a date column), and only the months being loaded are kept, so a running report that also shows earlier months replaces just the selected month; the columns left out are listed after the load. Empty cells are left out and counted (`--unpivot-keep-empty` loads them as NULL). Labels without a year (`4月`), unknown columns and ranges written backwards stop with a message that says what to change (`hoppin_core::unpivot`)
- Leave out rows while loading: `--skip-total-rows` drops total and subtotal lines of reports (a cell that is or ends with 合計 / 小計 / 総計 / 計, 合计 / 小计 / 总计 / 總計, 합계 / 소계 / 총계, Total / Subtotal, also `【小計】`, `東京都 小計`, `11月合計`), and `--skip-rows RULE` drops rows by value: `店舗=合計`, `区分=返品|テスト`, `売上番号=` (empty) or `品名~小計` (contains). Rules can use columns that are not loaded; an unknown column names the file, suggests a similar name and lists the columns. Skipped rows are counted and the first few are listed after the load, `--sum-columns` reconciles the rows actually loaded, and the rules are part of the load fingerprint. For `hoppin replace` and `hoppin db load` (replace and append). When a stage has rows with an empty period column, the error now points to these options (`hoppin_core::rowfilter`)
- Change guard for period replace: `--max-change PCT` on `hoppin replace` and `hoppin db load` compares each month (or day) being replaced with the rows already in the target, before anything is deleted, and stops when its row count or a `--sum-columns` total changes by more than PCT percent. A truncated monthly file, a file from another month or a test export has the right month in its name, so every other check passes; this one catches it. The error lists each period with old → new values and the change, says nothing was changed, and gives the `--max-change` value that would let the run through. Periods not in the target yet are not compared. Successful runs print the comparison too. Works on Snowflake, PostgreSQL, MySQL, MariaDB and SQLite (`hoppin_core::sql::change`)
- `--add-column NAME=VALUE` for `hoppin replace` / `replace-plan` and `hoppin db load` (replace and append): load columns that are not in the source files, such as the time of the run in a chosen time zone (`LOADED_AT=now(Asia/Shanghai)`, `now(北京时间)`, `now-tz(+08:00)` with the offset, `today`), the source file name, path or sheet name, the run's load id, or a fixed text (`text:東京支店`). The time is taken once per run, so every row of one run has the same value; `--skip-unchanged` compares the definitions, not the values. Also accepted by `hoppin mcp`. See `docs/columns.md` ([#50])
- Column names and order: `--columns sales_no=売上番号` loads a file column into a target column with another name, `sales_no=#2` reads the file's 2nd column, and `--match-columns position` matches every column by order instead of by header name (the default, which already accepts files with columns in any order). `--sum-columns` and the period column use the target's names. For `hoppin replace` / `replace-plan`, `hoppin db load` and `hoppin mcp` ([#50])
- Before loading, `hoppin replace --execute` (Snowflake) and `hoppin db load --execute` check every target column against the table and stop with the missing names and the table's columns. When only the letter case differs on a case-sensitive database (Snowflake, PostgreSQL), the error names the table's spelling (`"sales_no" (did you mean SALES_NO?)`); a Snowflake table that is not found is reported before the load too. `hoppin_core::sql::check_columns`, `hoppin_snowflake::check_target_columns` and `Executor::query_strings` ([#50])
- European number and date formats: `--decimal comma` reads `1.234,56`, `1 234,56` and `12 500 Ft` (`.`, space, no-break space or `'` between thousands; `€`, `Ft`, `zł`, `Kč` after the amount), `--date-order dmy|mdy` reads `16.12.2026` / `16/12/2026` / `12/16/2026`, and `--locale hu|de|fr|pl|en-GB|en-US|...` sets both. Used by `hoppin inspect` (column types, `--type` checks) and `hoppin db load` (values converted by target column type, with the same exactness checks: more decimals than the column keeps is an error, never rounded). Never guessed: without these options `1.234,56` stays text and a load into a number column stops. Hungarian dates `2026.12.16.` and `2026. 12. 16.` (year first, unambiguous) are read in every format. `hoppin replace` (Snowflake) refuses these options for now, since it does not read the target's column types yet. `hoppin_core::locale::ValueFormat`, `number::parse_number_with`, `date::parse_date_with` ([#51])
- European encodings: Windows-1250 (Hungarian, Polish, Czech, Slovak, Slovenian, Croatian, Romanian), ISO-8859-2, Windows-1252 (`latin1` / `iso-8859-1` read as Windows-1252, as browsers and Excel do), ISO-8859-15, Windows-1251 (Cyrillic), Windows-1253 (Greek), Windows-1254 (Turkish) and Windows-1257 (Baltic), for reading (`--encoding`) and writing (`convert --to`). Auto-detection picks them from character statistics when no CJK hint is given, and `--lang` accepts European languages (`hu`, `pl`, `cs`, `de`, `fr`, `ru`, `el`, `tr`, `lt`, ...) or regions (`central-eu`, `western-eu`, `cyrillic`, `baltic`). Hungarian `ő` / `ű`, which Windows-1252 would read as `õ` / `û`, select Windows-1250 even in short samples. Detection of CJK files is unchanged: all CJK fixtures and 645 short / truncated CJK samples give the same result as before ([#48])
- Simplified Chinese `README_zh-Hans.md`; the English `README.md` no longer uses Japanese text in its examples
- English versions of the period replace, Snowflake and notification docs (`docs/period-replace.md`, `docs/snowflake.md`, `docs/notifications.md`)

### Changed

- The `hoppin` binary uses mimalloc: pipeline steps on several threads pass rows to each other, and the system allocator spent most of the time on locks (a 1M-row pipeline with a branch: 4.5 s → 0.9 s) ([#61])
- Docs brought up to date with 0.1.3: README (Excel, Snowflake and database loads), ROADMAP status and checkboxes (Snowflake execution, webhooks, web UI preview), `docs/` (period replace, notifications, Excel output), `context.md`

### Changed

- `hoppin inspect` infers column types on up to 4 threads (columns are dealt out round-robin, so every column still sees its values in file order and the report is the same on any number of threads): about 1.4–1.7× faster on 10 million rows (4-CPU Linux VM), at about 2 MB more memory. Reports on the fixtures, damaged files, 10M-row files and every inspect option were compared byte for byte with the previous build ([#55])
- Faster CSV reading, second pass, with the same results: on 10 million rows `hoppin convert` is about 1.5× and `hoppin inspect` about 1.2–1.3× faster than after [#39] (4-CPU Linux VM, UTF-8 and CP932). Decoded text is validated as UTF-8 once per batch with SIMD (`simdutf8`) instead of once per row, number parsing rejects text with other characters before copying it, the mojibake check skips text without its lead bytes, type inference and date parsing trim values only when they start or end with whitespace, and dates are read without `str::parse`. Outputs, reject files and `inspect --json` reports were compared byte for byte with the previous build ([#47])

### Changed

- Roadmap reordered to catch up with Apache Hop first: Phase 0 Hop file analysis (`hoppin hop analyze / import / compare`), Phase 1 shared pipeline definition and `.hpl` execution, Phase 2 graph engine, Phase 3 standard transforms (joins, aggregation, sort, dedup, lookups, validation), Phase 4 workflows and `.hwf`, Phase 5 connectors and incremental loads, Phase 6 Web GUI and pipeline tests, Phase 7 migration validation. Snowflake bulk loading continues as a parallel track; advanced Python bindings, more MCP features, distributed execution and streaming are deferred. Gap analysis and parity criteria in `docs/hop-parity.md` ([#52])

### Fixed

- Windows: `hoppin hop analyze` found no connections and reported existing pipelines as missing (paths written with `/` under a `\\?\` path); reports now write file paths with `/` on every platform ([#63])

## [0.1.3] - 2026-12-17

Exact high-precision amounts. 0.1.2 rounded decimals of more than 15 significant digits to 15 when they had more decimal places than the column keeps, so `12345678901234.560` was loaded as `12345678901234.6` and `12345678901234.567` was loaded instead of refused, and `--sum-columns` still passed (its total was taken after the rounding). Also: `hoppin convert a.csv b.xlsx` writes a real workbook, period replace by day (`today`, `yesterday`, `last-N-days`), `hoppin mcp` for AI clients, real date cells in `.xlsx` output, and faster reading (CSV 2–2.8×, Excel 2.3–2.8×).

### Fixed

- `hoppin db load`: amounts from CSV / TSV files keep every digit. Only trailing zeros past the column's scale are dropped (`12345678901234.560` and `10000000000000.010` load as `.56` and `.01` into `DECIMAL(16,2)`); a value with more significant decimals is refused, however many digits it has (`12345678901234.567`, and `0.30000000000000004` in a CSV file). Excel number cells are unchanged: they are read as Excel shows them (15 significant digits) before conversion. The converted value is also compared with the value read, so a later change cannot round silently ([#43])
- `hoppin db load` into SQLite: SQLite keeps `DECIMAL` / `NUMERIC` columns as binary doubles (REAL), which change some values (`99999999999999.99` is read back as `99999999999999.98`). Such values are now refused with the row and column, instead of stored changed ([#43])
- `hoppin convert a.csv b.xlsx` exited successfully but wrote CSV text into `b.xlsx`. A CSV / TSV input with an `.xlsx` output is now written as a workbook: plain numbers (`1234.50`, `-234`) become number cells when Excel holds them exactly, codes with leading zeros, formatted amounts and longer numbers stay text; `--all-text` keeps every value as text. Spreadsheet outputs Hoppin cannot write (`.xls`, `.xlsb`, `.ods`, ...) are an error for CSV and Excel inputs alike, instead of a CSV file with a spreadsheet's name ([#43])

### Added

- `hoppin_core::sql::canonical` (a decimal without insignificant zeros) and `check_binary_float` (whether a decimal survives a binary double) ([#43])
- Regression tests from the 0.1.2 review: high-precision amounts with trailing zeros, extra digits and float noise on SQLite (CLI) and on PostgreSQL 17 / MySQL 8.4 / MariaDB 11 (Databases workflow); CSV → XLSX → CSV round trip ([#43])
- Period replace by day: `--period 20261216`, `2026-12-16`, `today`, `yesterday` or `last-N-days` replaces single days from daily files named with `YYYYMMDD` (for example `売上_20261216.csv`), with `hoppin replace` / `replace-plan` on Snowflake and `hoppin db load` on PostgreSQL / MySQL / MariaDB / SQLite. The safety rules are the same as for months: a day with no file is left unchanged (`--on-missing skip`), a file name with no day or with several days stops the run, and the delete and insert run in one transaction after the stage checks. Days need `--date-column` (a `YYYYMM` text column cannot tell days apart), cannot be mixed with months in one `--period`, and `--period-from-name pattern:` takes `{YYYYMMDD}`. `--today` also accepts `YYYYMMDD` ([#44])
- Time zones by name for relative periods: `--tz Asia/Tokyo` (or `HOPPIN_TZ`) accepts IANA names (any case), unambiguous abbreviations (`JST`, `KST`, `HKT`, `SGT`, `UTC`) and Japanese / Chinese / Korean names (`日本時間`, `北京时间`, `台灣`, `한국`), as well as offsets (`+09:00`). Zones with daylight saving time use the offset at the run time. Ambiguous abbreviations (`CST`, `IST`, `BST`) stop with a hint. `--tz-offset` / `HOPPIN_TZ_OFFSET` accept the same values, and `hoppin doctor` checks the setting ([#49])
- `hoppin_core::period`: `Period::Day`, `Granularity`, `PeriodSpec::resolve_on`, `current_date`, `period_from_name`, `days_in_name` ([#44])
- `hoppin mcp`: a Model Context Protocol server (standard input / output) so Claude and other AI clients can call Hoppin. Tools: `doctor`, `inspect` (JSON), `convert`, `replace_plan`, `db_check`, `db_load_plan`; `replace_execute` and `db_load_execute` only when started with `--allow-execute`. Each call runs the `hoppin` command with options checked against a list per tool (no `--execute`, `--url` or unknown options), patterns are expanded and every file checked against `--root DIR`, `convert` refuses existing output and reject files, and connection settings come only from the server's environment ([#45])

### Changed

- `.xlsx` output (elixcee 1.0.21): dates and timestamps are real date cells instead of ISO text; the header row is bold, frozen and filtered; columns are sized to their names (CJK characters count double); the sheet keeps its source name; `--lang` or kana / Hangul in the column names picks the workbook font (Yu Gothic, DengXian, Microsoft JhengHei, Malgun Gothic). `hoppin_excel::XlsxOptions` and `XlsxSink::create_with` ([#42])
- Benchmarks: on the Mac M4 baseline, 10M-row CSV reading is now 4.0–5.8× and converting 5.0–5.3× faster than Apache Hop 2.20 (the 3× target is met), at about 9 MiB ([#41])
- Faster Excel reading, with the same results: on a 300,000-row `.xlsx`, `hoppin convert` is about 2.3–2.4× and `hoppin inspect` about 2.5× faster. The worksheet thread now hands rows over in batches of 128 instead of one at a time (the two threads woke each other for every row), and `inspect` scans the sheet layout alongside the rows instead of afterwards. Memory is unchanged: the reader stays at most 256 rows ahead ([#40])
- `hoppin db load` / `hoppin replace` read CSV files on background threads too (decoding and the source hash included): about 1.5× faster on a 700,000-row SQLite load of CSV, gzip and `.xlsx` files, with the same rows, totals, source hashes and fingerprint ([#40])
- Faster CSV / TSV reading, with the same results: `hoppin inspect` is about 2.8× and `hoppin convert` about 2.1–2.4× faster on 10 million rows (4-CPU Linux VM, UTF-8 and CP932). Files are decoded, parsed and processed on three threads with bounded buffers, so memory stays flat (about 7 MB instead of 5.5 MB). `inspect` and `convert` no longer allocate every field, numbers are measured without copies, and U+FFFD is found with one search per row. All outputs, reject files and reports were compared byte for byte with 0.1.2 on the CJK fixtures, damaged and invalid rows, and four target encodings ([#39])
- `CsvReader::open` reads on background threads; `CsvReader::from_reader` still reads on the calling thread, `CsvReader::from_reader_threaded` is new. `CsvReader::for_each_borrowed` hands out rows without allocating their fields ([#39])

## [0.1.2] - 2026-12-17

Data accuracy for loads. Amounts written as `1,234.00` or `▲234` could be loaded into SQLite as text and summed as `1`, and the load still succeeded, because the totals were compared between the stage and the target, which held the same wrong values. Loads now convert values to the target's column types, refuse values that do not fit, and compare each sum column's total with the exact total read from the files. Also included: Excel output and password-protected `.xls` files.

### Fixed

- `hoppin db load` passed every value as text, so SQLite stored `1,234.00` and `▲234` as text and `SUM` read them as `1` and `0` (1,234.00 + -234 loaded as -233, `1,234.00` + `▲234` as 1), and the totals check passed. Values are now converted to the target column's type before loading: business amounts (`1,234.00`, `▲234`, `△5`, `(234)`, `¥1,234`, `1234-`) become numbers, dates (`2026/11/04`, `20261104`, `令和8年11月4日`, `R8.11.4`) become dates. A value that does not fit its column stops the load with its file, row and column, before the target is touched: text that is not a number or a date, more decimal places than the column keeps (`1.005` into `DECIMAL(16,2)`, which PostgreSQL and MySQL would round), or more digits than the column holds. Floating point noise from spreadsheets (`0.30000000000000004`) is rounded to 15 significant digits, as Excel shows it ([#38])
- `--sum-columns` now reconciles three ways: the exact total read from the files (128-bit decimal, never floating point) must equal the stage total before the transaction, and the target total after the insert, on every database and on Snowflake. In sum columns, amounts such as `1,234` load as plain numbers (Snowflake would reject them) and any other text stops the load ([#38])
- Release workflow: crates.io publishing stopped on the web UI files built in CI (`hoppin-server` packages `ui-dist/`, which is not in git). They are now allowed, only when git sees no other change. A version that is tagged but not on crates.io is finished from the tagged commit on the next run ([#37])

### Added

- `hoppin_core::sql::ColumnType` / `coerce` (convert source text for a column type, with `DECIMAL(p,s)` precision and scale checks), `hoppin_core::number::DecimalTotal` (exact totals), `Step::ExpectSourceTotal` in the SQL and Snowflake plans, and `hoppin_db::Db::column_types` (PostgreSQL / MySQL / MariaDB `information_schema`, SQLite `pragma_table_info`) ([#38])
- `--encoding ENC` and `--null VALUE` for `hoppin replace`, `replace-plan` and `db load` (CSV / TSV input), as in `inspect` and `convert`; both are part of the load fingerprint ([#38])
- `hoppin db load --mode append --sum-columns A,B`: the stage total must equal the files' total ([#38])
- The same amount scenarios (`1,234.00` / `▲234`, text in an amount column, a value the database rounds) run on SQLite in every PR and on PostgreSQL 17 / MySQL 8.4 / MariaDB 11 in the Databases workflow ([#38])
- `.xlsb` files from Excel 2007 Beta 2 (an extra field in the sheet records, which Calamine rejects with "Unrecognized sheet relationship id") are repaired in memory and read ([#35])
- Real-world file check: `HOPPIN_REAL_FIXTURES=1 cargo test -p hoppin-excel --test real_world` downloads the files in `fixtures/excel/real-world.toml`, checks their SHA-256 and reads every sheet ([#35])
- `.xlsx` output: `hoppin_excel::XlsxSink` (a `RecordSink` for the engine, streamed with elixcee's writer, written to a temporary file and renamed) and `hoppin convert book.xls out.xlsx`; numbers stay numbers, decimals beyond 15 digits are kept exactly as text, dates are ISO text for now ([#33])
- Password-protected `.xls` workbooks: RC4 (Excel 97/2000, LibreOffice) and RC4 CryptoAPI (Excel 2002 and later), with `--password-env VAR`; files protected with Excel's default password open without one; XOR obfuscation gives a clear error ([#33])

### Changed

- Databases workflow pulls the official PostgreSQL / MySQL / MariaDB images from the ECR Public mirror (Docker Hub rate-limited the runners) ([#38])
- `hoppin doctor` lists Excel, `hoppin db load` with SQLite, the load checks and `hoppin serve` ([#38])

## [0.1.1] - 2026-12-16

Safety fixes for period replace and `convert`, plus Excel input and PostgreSQL / MySQL / MariaDB / SQLite loads. `hoppin convert` can no longer overwrite its input; `--skip-unchanged` compares a fingerprint of the whole load, so a run that must delete data is never skipped. Excel workbooks (including files Apache POI cannot read) can be inspected, converted and loaded into Snowflake or a database, and `hoppin serve` opens a first local web UI. New crates on crates.io: `hoppin-excel`, `hoppin-db`, `hoppin-engine`, `hoppin-server`.

### Fixed

- `--skip-unchanged` could skip a run that had to delete data: the same files with `--on-missing skip` and then `--on-missing delete` looked unchanged. The check now compares a load fingerprint (`fingerprint` column in the load history) of the target, period column, columns, sum columns, months loaded, months deleted, file paths and hashes, and read settings. `hoppin-core`: `fingerprint::LoadFingerprint` for every planner. Load history tables created by 0.1.0 get the new column automatically ([#28])
- `hoppin convert` no longer destroys its input when `--reject` (or the output) names the input file. Input, output and reject paths are checked against each other, including relative / absolute spellings, symlinks, hard links and letter case, and outputs are written to a temporary file that replaces the target only when the run succeeds. `hoppin db export --output` also writes through a temporary file, so a failed export keeps the previous file. New `hoppin_core::output` (`check_paths`, `OutputFile`) for other writers ([#27])
- A column listed twice in `--columns` or `--sum-columns` is rejected instead of producing `INSERT INTO t ("金額", "金額")`. The Snowflake planner checks this too (`PlanError::DuplicateColumn`) ([#23])

### Added

- Excel input for `hoppin replace --execute` and `hoppin db load`: `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`, also mixed with CSV files. Columns are matched by header name; `--sheet`, `--header-row`, `--header-rows`, `--data-start`, `--merged`, `--skip-hidden`, `--xls-codepage`, `--password-env` work as in `hoppin inspect` and are part of the load fingerprint. Date cells load as `YYYY-MM-DD`; an Excel error cell (`#N/A`) stops the load ([#30])
- Password-protected `.xlsx` / `.xlsm` / `.xlsb` workbooks (agile and standard encryption): `hoppin inspect --password-env VAR`; a wrong password gives a clear error ([#20])
- `hoppin_excel::ExcelSource`: a worksheet as a `RecordSource`, with column types inferred from the first 1,000 rows; numbers become integers or exact decimals, never floats; values that don't fit their column are rejected rows, not dropped ([#20])
- `hoppin-excel`: Excel reader on Calamine for `.xlsx` / `.xlsm` / `.xlsb` / `.xls` / `.ods`, streaming for `.xlsx` and `.xlsb`; reads Strict OOXML, Excel 95 (BIFF5) and files POI rejects as zip bombs ([#20])
- `.xls` files that are really HTML tables, SpreadsheetML 2003 or CSV (any CJK encoding) are detected from their content and read; password-protected and Excel 2–4 files give a clear error ([#20])
- Date detection for Japanese era (`ggge`, `[$-411]`, `[$-1030411]`), `[DBNum]`, Chinese and Korean number formats, the 1904 date system, and per-cell formats of `.xls` files ([#20])
- Sheet (`--sheet`) and header-row (`--header-row auto|N|none`) selection; the header is found below title rows; CJK column names kept, blanks and duplicates renamed ([#20])
- `hoppin inspect` for spreadsheets: format, sheets, header row, rows and inferred column types; `--xls-codepage` for old `.xls` files and `--max-cells` limit ([#20])
- Excel fixtures (`fixtures/excel/`) with their provenance, and tests for every file ([#20])
- `hoppin convert` from Excel to CSV: typed values (ISO dates, exact decimals), any output encoding, rejected rows to `--reject FILE`; the output and reject files can never be the input (also through `..`, symlinks or hard links) and are written to a temporary file that is renamed into place only when the run succeeds ([#20])
- Several sheets in one run: `--sheet all` or `--sheet 2026-10,2026-11` (same columns required) with `--sheet-column NAME` to add each row's sheet name; `hoppin_excel::ExcelSource::open_sheets` ([#20])
- Excel layout options: `--header-rows N` (multi-row headers joined as `売上_数量`), `--data-start N`, `--merged fill` (fill merged ranges), `--skip-hidden` (hidden rows and columns of `.xlsx` / `.xls`) ([#20])
- `hoppin inspect` shows merged ranges, hidden rows and columns, and formula cells saved without a value ([#20])
- `--max-memory SIZE` (default 2G): `.xls`, `.ods` and encrypted workbooks, which are read whole, are refused with a clear message when they would need more ([#20])
- `hoppin replace --execute` reads gzip files (`.csv.gz`, `.tsv.gz`), like `inspect` and `convert` ([#28])
- `hoppin-engine`: pipelines of one reader, transforms and one writer, row by row in constant memory; every row is counted as written, skipped or rejected, rejected rows keep file / row / column and can go to a reject handler ([#24])
- Transforms: `Cast` (exact, no rounding; business number formats and Japanese era dates accepted), `Select`, `Rename`, `AddConstant` (e.g. the `年月` period column), `Filter`, `NormalizeWidth` ([#24])
- `hoppin_csv::CsvSource` / `CsvSink`: CSV files in any supported encoding as pipeline reader and writer ([#24])
- Web UI (first screen): `hoppin serve [--port N] [--open]` serves a local UI on `127.0.0.1:4580`. Drop a CSV / TSV file to see the detected encoding with its confidence and reason, the delimiter, column types, rows set aside, suspected mojibake and the first 200 rows, and change the encoding or delimiter on the page. UI in ja / en / zh-Hans / zh-Hant / ko; data is shown with the glyphs of its language ([#25])
- `hoppin-server`: Axum API (`GET /api/health`, `POST /api/inspect`) over `hoppin-csv`, with the Svelte 5 UI from `web/` embedded in the binary ([#25])
- Windows: `start-hoppin.bat` launcher and a `hoppin-<version>-windows-x64.zip` asset on each GitHub Release ([#25])
- Web UI: warnings, isolated rows and suspected mojibake are shown in the UI language. `POST /api/inspect` returns them as `issues` (`code`, `params`, English `text`) ([#26])
- Windows zip is smoke-tested on Windows before release: unzipped into a path with Japanese characters and spaces, started through `start-hoppin.bat`, UI and API checked, port-in-use exit status checked (`.github/workflows/windows-package.yml`, also runnable by hand for a zip of any branch) ([#26])
- `--period-from-name strict|first|last|pattern:<name>` for file names with more than one month (`売上_202610_修正202611.csv`). The default `strict` stops and lists those files; `pattern:売上_{YYYYMM}_*.csv` reads the month from a fixed place. `hoppin-core`: `NameRule`, `month_from_name`, `months_in_name`, `select_files_by` ([#23])
- Dry runs that exclude files (`--skip-unrecognized`) and delete months without new data (`--on-missing delete`) print a "CHECK BEFORE RUNNING" summary of both lists; `--execute` then also needs `--allow-delete-all` ([#23])
- PostgreSQL / MySQL / MariaDB / SQLite support ([#21]): `hoppin_core::sql` builds period replace and append plans for each SQL dialect (quoting, temporary stage tables, month expressions, reconciliation, load history) and runs them with one set of safety rules; new `hoppin-db` crate connects with `postgres://`, `mysql://`, `mariadb://` or `sqlite:`, loads through those plans and streams tables or queries into any writer with exact decimals; `hoppin db check` reports CJK pitfalls (non-UTF-8 encodings, `utf8mb3` columns, loose collations, non-InnoDB tables) and `hoppin db export` writes UTF-8 CSV. The same 10 load scenarios run on SQLite in every PR and on real PostgreSQL 17 / MySQL 8.4 / MariaDB 11 in the Databases workflow
- `hoppin db load`: load CSV files into PostgreSQL / MySQL / MariaDB / SQLite by period replace (same options as `hoppin replace`, incl. `--skip-unchanged` and webhooks) or `--mode append`; the dry run prints the database's own SQL. The shared load history records `source_hashes` and the load `fingerprint` from #28 ([#21])

### Changed

- `hoppin convert` from Excel uses the shared `hoppin_core::output` path check and temporary-file writer, like CSV `convert` ([#31])
- Minimum supported Rust version is now 1.89 (required by Calamine 0.40) ([#20])
- `hoppin-excel` is now published to crates.io ([#20])
- File hashes are computed while the files are read for loading, so a load reads each file once; only `--skip-unchanged` hashes them beforehand ([#28])
- Stage `INSERT` batches are limited by bound values (16,000) and Snowflake's 16,384-row `VALUES` limit instead of 1,000 rows: 8 columns now load 2,000 rows per statement ([#28])
- `--execute` runs compute file hashes; dry runs no longer read every file ([#23])

### Documentation

- Apache Hop comparison on the Mac M4 baseline: 1M-row CSV read / convert to UTF-8 (UTF-8, CP932, GB18030) is 2.6–3.6× faster than Hop 2.20 with under 2 % of its memory, outputs byte-identical (`benchmarks/README.md`) ([#34])
- 10M-row Apache Hop comparison: convert 1.5–1.8× faster, read 1.0–1.4×, so the 3× target at 10M rows is not met yet; memory stays under 2 % of Hop. Results and target status in `benchmarks/README.md` and the roadmap ([#36])

## [0.1.0] - 2026-12-16

CSV files and CJK encodings: read, inspect and re-encode Japanese, Chinese and Korean CSV files without mojibake, with exact numbers and clear reports of anything that cannot be read. New crates on crates.io: `hoppin-encoding`, `hoppin-csv`. Also includes a first version of Snowflake execution for the period replace (`hoppin replace --execute`); Excel input follows in 0.2.0.

### Added

- `hoppin-encoding`: UTF-8 (with / without BOM), UTF-16 LE / BE, CP932 (Shift_JIS), EUC-JP, GBK, GB18030, Big5, CP949 (EUC-KR) with common aliases; streaming decoder that reports the line and byte offset of invalid bytes; strict encoder that reports unmappable characters with line and column ([#10])
- Encoding auto-detection: BOM, UTF-16 pattern, UTF-8, then legacy CJK encodings checked for invalid bytes and ranked by character statistics; `--lang ja|zh-Hans|zh-Hant|ko` hint for short or ambiguous files ([#10])
- Mojibake check for values such as `縺ゅ≠` (UTF-8 read as CP932) and `Ã©` (UTF-8 read as Latin-1) ([#10])
- Optional full-width / half-width normalization (`--normalize-width`) and CP932 look-alike mapping for `〜 − ‖ — ¢ £ ¬ ¦` (`--cp932-compat`) ([#10])
- `hoppin-core::date`: dates and timestamps including Japanese eras (`令和8年11月4日`, `令和元年5月1日`, `R8.11.4`) ([#10])
- `hoppin-csv`: streaming CSV / TSV reader with delimiter and header detection, NULL values, isolation of rows with a wrong field count or invalid bytes, and conservative type inference (leading-zero codes stay text) ([#10])
- `hoppin inspect`: encoding, delimiter, header, rows, invalid rows, suspected mojibake, period from the file name and column types; `--json`, `--fail-on-invalid` ([#10])
- `hoppin convert`: re-encode a CSV file; invalid and unconvertible rows go to a `--reject` file, never silently dropped ([#10])
- CJK correctness suite: ja / zh-Hans / zh-Hant / ko fixtures in 7 encodings written by Python's codecs, checked for 100 % value match, detection and round trip ([#10])
- CSV benchmark harness `benchmarks/run.sh` ([#10])
- `docs/hop-pain-points.md` / `docs/hop-pain-points.ja.md`: recurring problems in Apache Hop's issue tracker (4,019 issues, 13 categories, with links) and how Hoppin addresses each ([#11])
- Roadmap items marked “(Hop pain point)” across 0.1.0–1.0.0: locale-independent data and exact decimals, one null rule, encoding honoured by every reader, quoted identifiers and stage handling for Snowflake, secrets handling, variable precedence and `hoppin vars`, exit codes, Docker and logging for production ([#11])
- `docs/excel-compat.md` / `docs/excel-compat.ja.md`: Excel files Apache POI (and so Hop) can't read or reads wrongly, tested with POI 6.0.0 and Calamine 0.40.0, what Hoppin adds on top of Calamine, and a fixtures plan ([#12])
- `ROADMAP.md` / `ROADMAP_ja.md`: Excel compatibility targets under 0.2.0 ([#12])
- `fixtures/excel/real-world.toml`: public real-world Excel files for the compatibility tests (URL, SHA-256, license), starting with a Japanese Excel 95 (BIFF5, CP932) file from the Ministry of Health, Labour and Welfare ([#14])
- gzip input (`.csv.gz`, detected by content) for `hoppin inspect` / `hoppin convert` ([#15])
- File patterns (`'data/*.csv'`) expanded by Hoppin on every OS; a pattern that matches no file is an error unless `--allow-no-match` ([#15])
- `hoppin doctor`: version, OS, supported encodings, readers and connectors ([#15])
- Exact numeric sizes: `max_precision` next to `max_scale` for integer and decimal columns; numbers are never parsed as floats ([#15])
- Golden-file regression tests for `inspect` reports (text and JSON) and `convert` output, including a damaged CP932 file ([#15])
- `hoppin_core::data`: shared record model for readers, transforms and writers (`Value` with exact `Decimal`, `DataType`, `Schema`, `Row`, `Rejected`, `Location` naming file / sheet / row / column, `RecordSource` / `RecordSink` traits) ([#16])
- `hoppin replace --execute`: run the period replace plan on Snowflake. Reads CSV files (columns matched by header name), loads them into the temporary stage table in batches, stops on any failed check, rolls back on any error inside the transaction, and records failed runs in the load history (`status`, `error` columns). Sends the result to `--notify` webhooks ([#17])
- Snowflake connection through `snowflake-connector-rs`: key-pair (recommended), OAuth or password auth, configured with `HOPPIN_SNOWFLAKE_*` environment variables ([#17])
- Reconciliation inside the transaction: the target's row count for the loaded months must equal the source's, and `--sum-columns` totals must match, or the load is rolled back ([#17])
- `docs/snowflake.ja.md`: connection settings, required privileges and the execution flow ([#17])
- Load history records the SHA-256 of each source file (`source_hashes`). `hoppin replace --execute --skip-unchanged` does nothing when the newest successful load into the table replaced the same months from files with the same contents; the webhook result says `unchanged` ([#18])
- Business number formats: thousands separators, accounting negatives `(1,234)`, `▲` / `△`, trailing minus and currency signs are recognized as exact integers / decimals (`hoppin_core::number::parse_number`); `inspect` shows `decimal(p,s)` and how many values were formatted ([#22])
- `hoppin inspect --type COL=TYPE`: fix a column's type and count the values that do not fit, with the first line ([#22])
- `--empty-is-text`: empty fields are empty strings, not NULL ([#22])
- Encoding confidence (`high` / `medium` / `low`) in `inspect`, with a warning when low ([#22])
- `inspect` warnings for duplicate or empty column names (renamed to `金額_2`, `column_4`) ([#22])

### Changed

- Rows with invalid bytes now name the column that contains them ([#15])
- CI: the macOS / Windows test matrix runs nightly and on demand instead of on every push to `main`, so it no longer holds runners that pull requests are waiting for; releases still test on all 3 OS ([#19])
- `replace-plan`: duplicate-file check uses a hash set, linear instead of quadratic in the number of files ([#22])

## [0.0.3] - 2026-12-16

Safety fixes for the period replace plan, ahead of real Snowflake execution.

### Added

- `--allow-delete-all`: a run that would only delete data (every selected month has no file, with `--on-missing delete`) now requires this flag ([#9])
- `--skip-unrecognized`: ignore input files whose name has no `YYYYMM` month ([#9])
- `0.6.0` on the roadmap: load strategies (Append, Replace, Period Replace, Upsert, Merge), incremental sync and schema evolution ([#9])

### Changed

- Releases no longer need a manual tag: merging a version bump to `main` makes the release workflow test on 3 OS, create the `v<version>` tag, publish to crates.io and create the GitHub Release ([#9])
- The default run id (`--load-id`) is now unique per run (`hoppin-<periods>-<UTC time>-<random>`), so the stage table and load history never collide between runs ([#9])
- `ROADMAP.md` / `ROADMAP_ja.md` updated to the released state ([#9])

### Fixed

- A file whose month can't be read from its name is no longer treated like a missing month, which could have deleted that month's rows; the run stops instead, and always stops when no input file has a readable month ([#9])
- The same file given twice (including different spellings of the same path) is loaded once instead of being counted twice ([#9])
- Plan generation fails when the period column is not among the loaded columns ([#9])

## [0.0.2] - 2026-12-16

First published release (`hoppin` (CLI, `cargo install hoppin`), `hoppin-core`, `hoppin-snowflake` on crates.io). Early development: the period replace plan is a dry run only; CSV / Excel reading and Snowflake execution are not implemented yet.

### Added

- Release workflow: pushing a `v*` tag runs the tests on Linux / macOS / Windows, then publishes the crates to crates.io and creates a GitHub Release ([#7])
- Rust workspace with stub crates: `hoppin-core`, `-engine`, `-hop`, `-excel`, `-csv`, `-encoding`, `-snowflake`, `-server`, `-cli` (`hoppin` binary), `-python` ([#1])
- Repository layout: `web/`, `benchmarks/`, `fixtures/`, `docs/`, `context.md`; Apache-2.0 license ([#1])
- GitHub Actions CI: fmt + clippy on Linux, tests on Linux / macOS / Windows ([#1])
- Period replace plan for Snowflake loads (Quick Import): `hoppin replace-plan` dry run with `--period` (month, year, `this-month`, `last-month`, `last-N-months`, `this-year`, `last-year`), `--tz-offset`, `--month-column` / `--date-column`, and `--on-missing skip|error|delete` for months without files ([#2])
- English `README.md` and Japanese `README_ja.md` ([#3])
- `ROADMAP.md` (English) and `ROADMAP_ja.md` ([#5])
- Success / failure webhook notifications: `--notify`, `--notify-success`, `--notify-failure`; JSON payload with a Slack / Teams compatible `text` field; up to 3 retries, URL redacted in logs, never affects the job result; `hoppin notify-test` ([#4])
- `--same-month all|error`: several files for one month (e.g. one per store) are loaded together by default, or stop the run ([#7])
- SQL generation regression tests (golden files) with Japanese, Simplified and Traditional Chinese identifiers; time-zone month-boundary tests ([#7])

### Changed

- Roadmap reordered: 0.0.2 fixes → 0.1.0 CSV and encodings → 0.2.0 Excel and Snowflake execution (first usable release) → 0.3.0 Python → 0.4.0 Web UI → 0.5.0+ Hop compatibility; benchmark targets added ([#6])
- README and roadmap now position Hoppin as a CJK-first ETL tool; Korean encodings (EUC-KR / CP949) added to the 0.1.0 plan; Korean added as a UI language (`Locale::Ko`) ([#6])
- Relative periods (`this-month`, …) now use this computer's time zone by default instead of UTC; `--tz-offset` / `HOPPIN_TZ_OFFSET` still override it ([#7])
- Removed unused dependencies between stub crates ([#7])

### Fixed

- `--on-missing delete`: months with no file are now deleted without being required in the stage checks, so the run no longer aborts; a run where every month is cleared skips the stage entirely. Cleared months are recorded in the new `cleared_periods` history column ([#7])

[Unreleased]: https://github.com/kent-tokyo/hoppin/compare/v0.8.45...HEAD
[0.8.45]: https://github.com/kent-tokyo/hoppin/compare/v0.8.44...v0.8.45
[0.8.44]: https://github.com/kent-tokyo/hoppin/compare/v0.8.43...v0.8.44
[0.8.43]: https://github.com/kent-tokyo/hoppin/compare/v0.8.42...v0.8.43
[0.8.42]: https://github.com/kent-tokyo/hoppin/compare/v0.8.41...v0.8.42
[0.8.41]: https://github.com/kent-tokyo/hoppin/compare/v0.8.40...v0.8.41
[0.8.40]: https://github.com/kent-tokyo/hoppin/compare/v0.8.39...v0.8.40
[0.8.39]: https://github.com/kent-tokyo/hoppin/compare/v0.8.38...v0.8.39
[0.8.38]: https://github.com/kent-tokyo/hoppin/compare/v0.8.37...v0.8.38
[0.8.37]: https://github.com/kent-tokyo/hoppin/compare/v0.8.36...v0.8.37
[0.8.36]: https://github.com/kent-tokyo/hoppin/compare/v0.8.35...v0.8.36
[0.8.35]: https://github.com/kent-tokyo/hoppin/compare/v0.8.34...v0.8.35
[0.8.34]: https://github.com/kent-tokyo/hoppin/compare/v0.8.33...v0.8.34
[0.8.33]: https://github.com/kent-tokyo/hoppin/compare/v0.8.32...v0.8.33
[0.8.32]: https://github.com/kent-tokyo/hoppin/compare/v0.8.31...v0.8.32
[0.8.31]: https://github.com/kent-tokyo/hoppin/compare/v0.8.30...v0.8.31
[0.8.30]: https://github.com/kent-tokyo/hoppin/compare/v0.8.29...v0.8.30
[0.8.29]: https://github.com/kent-tokyo/hoppin/compare/v0.8.28...v0.8.29
[0.8.28]: https://github.com/kent-tokyo/hoppin/compare/v0.8.27...v0.8.28
[0.8.27]: https://github.com/kent-tokyo/hoppin/compare/v0.8.26...v0.8.27
[0.8.26]: https://github.com/kent-tokyo/hoppin/compare/v0.8.25...v0.8.26
[0.8.25]: https://github.com/kent-tokyo/hoppin/compare/v0.8.24...v0.8.25
[0.8.24]: https://github.com/kent-tokyo/hoppin/compare/v0.8.23...v0.8.24
[0.8.23]: https://github.com/kent-tokyo/hoppin/compare/v0.8.22...v0.8.23
[0.8.22]: https://github.com/kent-tokyo/hoppin/compare/v0.8.21...v0.8.22
[0.8.21]: https://github.com/kent-tokyo/hoppin/compare/v0.8.20...v0.8.21
[0.8.20]: https://github.com/kent-tokyo/hoppin/compare/v0.8.19...v0.8.20
[0.8.19]: https://github.com/kent-tokyo/hoppin/compare/v0.8.18...v0.8.19
[0.8.18]: https://github.com/kent-tokyo/hoppin/compare/v0.8.17...v0.8.18
[0.8.17]: https://github.com/kent-tokyo/hoppin/compare/v0.8.16...v0.8.17
[0.8.16]: https://github.com/kent-tokyo/hoppin/compare/v0.8.15...v0.8.16
[0.8.15]: https://github.com/kent-tokyo/hoppin/compare/v0.8.14...v0.8.15
[0.8.14]: https://github.com/kent-tokyo/hoppin/compare/v0.8.13...v0.8.14
[0.8.13]: https://github.com/kent-tokyo/hoppin/compare/v0.8.12...v0.8.13
[0.8.12]: https://github.com/kent-tokyo/hoppin/compare/v0.8.11...v0.8.12
[0.8.11]: https://github.com/kent-tokyo/hoppin/compare/v0.8.10...v0.8.11
[0.8.10]: https://github.com/kent-tokyo/hoppin/compare/v0.8.9...v0.8.10
[0.8.9]: https://github.com/kent-tokyo/hoppin/compare/v0.8.8...v0.8.9
[0.8.8]: https://github.com/kent-tokyo/hoppin/compare/v0.8.7...v0.8.8
[0.8.7]: https://github.com/kent-tokyo/hoppin/compare/v0.8.6...v0.8.7
[0.8.4]: https://github.com/kent-tokyo/hoppin/compare/v0.8.3...v0.8.4
[0.8.3]: https://github.com/kent-tokyo/hoppin/compare/v0.8.2...v0.8.3
[0.8.2]: https://github.com/kent-tokyo/hoppin/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/kent-tokyo/hoppin/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/kent-tokyo/hoppin/compare/v0.7.3...v0.8.0
[0.7.3]: https://github.com/kent-tokyo/hoppin/compare/v0.7.2...v0.7.3
[0.7.2]: https://github.com/kent-tokyo/hoppin/compare/v0.7.1...v0.7.2
[0.7.1]: https://github.com/kent-tokyo/hoppin/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/kent-tokyo/hoppin/compare/v0.6.3...v0.7.0
[0.6.3]: https://github.com/kent-tokyo/hoppin/compare/v0.6.2...v0.6.3
[0.6.2]: https://github.com/kent-tokyo/hoppin/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/kent-tokyo/hoppin/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/kent-tokyo/hoppin/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/kent-tokyo/hoppin/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/kent-tokyo/hoppin/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/kent-tokyo/hoppin/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/kent-tokyo/hoppin/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/kent-tokyo/hoppin/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/kent-tokyo/hoppin/compare/v0.1.3...v0.3.0
[0.1.3]: https://github.com/kent-tokyo/hoppin/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/kent-tokyo/hoppin/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/kent-tokyo/hoppin/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/kent-tokyo/hoppin/releases/tag/v0.1.0
[0.0.3]: https://github.com/kent-tokyo/hoppin/releases/tag/v0.0.3
[0.0.2]: https://github.com/kent-tokyo/hoppin/releases/tag/v0.0.2
[#252]: https://github.com/kent-tokyo/hoppin/pull/252
[#251]: https://github.com/kent-tokyo/hoppin/pull/251
[#250]: https://github.com/kent-tokyo/hoppin/pull/250
[#249]: https://github.com/kent-tokyo/hoppin/pull/249
[#248]: https://github.com/kent-tokyo/hoppin/pull/248
[#247]: https://github.com/kent-tokyo/hoppin/pull/247
[#246]: https://github.com/kent-tokyo/hoppin/pull/246
[#245]: https://github.com/kent-tokyo/hoppin/pull/245
[#244]: https://github.com/kent-tokyo/hoppin/pull/244
[#242]: https://github.com/kent-tokyo/hoppin/pull/242
[#241]: https://github.com/kent-tokyo/hoppin/pull/241
[#240]: https://github.com/kent-tokyo/hoppin/pull/240
[#239]: https://github.com/kent-tokyo/hoppin/pull/239
[#238]: https://github.com/kent-tokyo/hoppin/pull/238
[#237]: https://github.com/kent-tokyo/hoppin/pull/237
[#235]: https://github.com/kent-tokyo/hoppin/pull/235
[#234]: https://github.com/kent-tokyo/hoppin/pull/234
[#233]: https://github.com/kent-tokyo/hoppin/pull/233
[#232]: https://github.com/kent-tokyo/hoppin/pull/232
[#231]: https://github.com/kent-tokyo/hoppin/pull/231
[#230]: https://github.com/kent-tokyo/hoppin/pull/230
[#229]: https://github.com/kent-tokyo/hoppin/pull/229
[#228]: https://github.com/kent-tokyo/hoppin/pull/228
[#227]: https://github.com/kent-tokyo/hoppin/pull/227
[#226]: https://github.com/kent-tokyo/hoppin/pull/226
[#225]: https://github.com/kent-tokyo/hoppin/pull/225
[#224]: https://github.com/kent-tokyo/hoppin/pull/224
[#223]: https://github.com/kent-tokyo/hoppin/pull/223
[#221]: https://github.com/kent-tokyo/hoppin/pull/221
[#220]: https://github.com/kent-tokyo/hoppin/pull/220
[#219]: https://github.com/kent-tokyo/hoppin/pull/219
[#218]: https://github.com/kent-tokyo/hoppin/pull/218
[#217]: https://github.com/kent-tokyo/hoppin/pull/217
[#212]: https://github.com/kent-tokyo/hoppin/pull/212
[#211]: https://github.com/kent-tokyo/hoppin/pull/211
[#209]: https://github.com/kent-tokyo/hoppin/pull/209
[#206]: https://github.com/kent-tokyo/hoppin/pull/206
[#204]: https://github.com/kent-tokyo/hoppin/pull/204
[#200]: https://github.com/kent-tokyo/hoppin/pull/200
[#199]: https://github.com/kent-tokyo/hoppin/pull/199
[#197]: https://github.com/kent-tokyo/hoppin/pull/197
[#196]: https://github.com/kent-tokyo/hoppin/pull/196
[#194]: https://github.com/kent-tokyo/hoppin/pull/194
[#170]: https://github.com/kent-tokyo/hoppin/pull/170
[#150]: https://github.com/kent-tokyo/hoppin/pull/150
[#1]: https://github.com/kent-tokyo/hoppin/pull/1
[#2]: https://github.com/kent-tokyo/hoppin/pull/2
[#3]: https://github.com/kent-tokyo/hoppin/pull/3
[#4]: https://github.com/kent-tokyo/hoppin/pull/4
[#5]: https://github.com/kent-tokyo/hoppin/pull/5
[#6]: https://github.com/kent-tokyo/hoppin/pull/6
[#7]: https://github.com/kent-tokyo/hoppin/pull/7
[#9]: https://github.com/kent-tokyo/hoppin/pull/9
[#10]: https://github.com/kent-tokyo/hoppin/pull/10
[#11]: https://github.com/kent-tokyo/hoppin/pull/11
[#12]: https://github.com/kent-tokyo/hoppin/pull/12
[#14]: https://github.com/kent-tokyo/hoppin/pull/14
[#15]: https://github.com/kent-tokyo/hoppin/pull/15
[#16]: https://github.com/kent-tokyo/hoppin/pull/16
[#17]: https://github.com/kent-tokyo/hoppin/pull/17
[#18]: https://github.com/kent-tokyo/hoppin/pull/18
[#19]: https://github.com/kent-tokyo/hoppin/pull/19
[#20]: https://github.com/kent-tokyo/hoppin/pull/20
[#21]: https://github.com/kent-tokyo/hoppin/pull/21
[#22]: https://github.com/kent-tokyo/hoppin/pull/22
[#23]: https://github.com/kent-tokyo/hoppin/pull/23
[#24]: https://github.com/kent-tokyo/hoppin/pull/24
[#25]: https://github.com/kent-tokyo/hoppin/pull/25
[#26]: https://github.com/kent-tokyo/hoppin/pull/26
[#27]: https://github.com/kent-tokyo/hoppin/pull/27
[#28]: https://github.com/kent-tokyo/hoppin/pull/28
[#30]: https://github.com/kent-tokyo/hoppin/pull/30
[#31]: https://github.com/kent-tokyo/hoppin/pull/31
[#33]: https://github.com/kent-tokyo/hoppin/pull/33
[#34]: https://github.com/kent-tokyo/hoppin/pull/34
[#35]: https://github.com/kent-tokyo/hoppin/pull/35
[#36]: https://github.com/kent-tokyo/hoppin/pull/36
[#37]: https://github.com/kent-tokyo/hoppin/pull/37
[#38]: https://github.com/kent-tokyo/hoppin/pull/38
[#39]: https://github.com/kent-tokyo/hoppin/pull/39
[#40]: https://github.com/kent-tokyo/hoppin/pull/40
[#41]: https://github.com/kent-tokyo/hoppin/pull/41
[#42]: https://github.com/kent-tokyo/hoppin/pull/42
[#43]: https://github.com/kent-tokyo/hoppin/pull/43
[#44]: https://github.com/kent-tokyo/hoppin/pull/44
[#45]: https://github.com/kent-tokyo/hoppin/pull/45
[#47]: https://github.com/kent-tokyo/hoppin/pull/47
[#55]: https://github.com/kent-tokyo/hoppin/pull/55
[#48]: https://github.com/kent-tokyo/hoppin/pull/48
[#49]: https://github.com/kent-tokyo/hoppin/pull/49
[#50]: https://github.com/kent-tokyo/hoppin/pull/50
[#51]: https://github.com/kent-tokyo/hoppin/pull/51
[#52]: https://github.com/kent-tokyo/hoppin/pull/52
[#69]: https://github.com/kent-tokyo/hoppin/pull/69
[#70]: https://github.com/kent-tokyo/hoppin/pull/70
[#71]: https://github.com/kent-tokyo/hoppin/pull/71
[#72]: https://github.com/kent-tokyo/hoppin/pull/72
[#73]: https://github.com/kent-tokyo/hoppin/pull/73
[#142]: https://github.com/kent-tokyo/hoppin/pull/142
[#141]: https://github.com/kent-tokyo/hoppin/pull/141
[#160]: https://github.com/kent-tokyo/hoppin/pull/160
[#161]: https://github.com/kent-tokyo/hoppin/pull/161
[#163]: https://github.com/kent-tokyo/hoppin/pull/163
[#165]: https://github.com/kent-tokyo/hoppin/pull/165
[#166]: https://github.com/kent-tokyo/hoppin/pull/166
[#167]: https://github.com/kent-tokyo/hoppin/pull/167
[#168]: https://github.com/kent-tokyo/hoppin/pull/168
[#169]: https://github.com/kent-tokyo/hoppin/pull/169
[#171]: https://github.com/kent-tokyo/hoppin/pull/171
[#172]: https://github.com/kent-tokyo/hoppin/pull/172
[#173]: https://github.com/kent-tokyo/hoppin/pull/173
[#174]: https://github.com/kent-tokyo/hoppin/pull/174
[#175]: https://github.com/kent-tokyo/hoppin/pull/175
[#176]: https://github.com/kent-tokyo/hoppin/pull/176
[#177]: https://github.com/kent-tokyo/hoppin/pull/177
[#179]: https://github.com/kent-tokyo/hoppin/pull/179
[#180]: https://github.com/kent-tokyo/hoppin/pull/180
[#182]: https://github.com/kent-tokyo/hoppin/pull/182
[#184]: https://github.com/kent-tokyo/hoppin/pull/184
[#185]: https://github.com/kent-tokyo/hoppin/pull/185
[#186]: https://github.com/kent-tokyo/hoppin/pull/186
[#407]: https://github.com/kent-tokyo/hoppin/pull/407
[#406]: https://github.com/kent-tokyo/hoppin/pull/406
[#405]: https://github.com/kent-tokyo/hoppin/pull/405
[#403]: https://github.com/kent-tokyo/hoppin/pull/403
[#402]: https://github.com/kent-tokyo/hoppin/pull/402
[#187]: https://github.com/kent-tokyo/hoppin/pull/187
[#188]: https://github.com/kent-tokyo/hoppin/pull/188
[#189]: https://github.com/kent-tokyo/hoppin/pull/189
[#190]: https://github.com/kent-tokyo/hoppin/pull/190
[#191]: https://github.com/kent-tokyo/hoppin/pull/191
[#192]: https://github.com/kent-tokyo/hoppin/pull/192
[#159]: https://github.com/kent-tokyo/hoppin/pull/159
[#158]: https://github.com/kent-tokyo/hoppin/pull/158
[#157]: https://github.com/kent-tokyo/hoppin/pull/157
[#156]: https://github.com/kent-tokyo/hoppin/pull/156
[#155]: https://github.com/kent-tokyo/hoppin/pull/155
[#154]: https://github.com/kent-tokyo/hoppin/pull/154
[#152]: https://github.com/kent-tokyo/hoppin/pull/152
[#183]: https://github.com/kent-tokyo/hoppin/pull/183
[#153]: https://github.com/kent-tokyo/hoppin/pull/153
[#149]: https://github.com/kent-tokyo/hoppin/pull/149
[#148]: https://github.com/kent-tokyo/hoppin/pull/148
[#147]: https://github.com/kent-tokyo/hoppin/pull/147
[#144]: https://github.com/kent-tokyo/hoppin/pull/144
[#145]: https://github.com/kent-tokyo/hoppin/pull/145
[#143]: https://github.com/kent-tokyo/hoppin/pull/143
[#139]: https://github.com/kent-tokyo/hoppin/pull/139
[#137]: https://github.com/kent-tokyo/hoppin/pull/137
[#136]: https://github.com/kent-tokyo/hoppin/pull/136
[#133]: https://github.com/kent-tokyo/hoppin/pull/133
[#131]: https://github.com/kent-tokyo/hoppin/pull/131
[#130]: https://github.com/kent-tokyo/hoppin/pull/130
[#129]: https://github.com/kent-tokyo/hoppin/pull/129
[#127]: https://github.com/kent-tokyo/hoppin/pull/127
[#128]: https://github.com/kent-tokyo/hoppin/pull/128
[#132]: https://github.com/kent-tokyo/hoppin/pull/132
[#134]: https://github.com/kent-tokyo/hoppin/pull/134
[#135]: https://github.com/kent-tokyo/hoppin/pull/135
[#140]: https://github.com/kent-tokyo/hoppin/pull/140
[#126]: https://github.com/kent-tokyo/hoppin/pull/126
[#124]: https://github.com/kent-tokyo/hoppin/pull/124
[#123]: https://github.com/kent-tokyo/hoppin/pull/123
[#121]: https://github.com/kent-tokyo/hoppin/pull/121
[#120]: https://github.com/kent-tokyo/hoppin/pull/120
[#118]: https://github.com/kent-tokyo/hoppin/pull/118
[#117]: https://github.com/kent-tokyo/hoppin/pull/117
[#115]: https://github.com/kent-tokyo/hoppin/pull/115
[#114]: https://github.com/kent-tokyo/hoppin/pull/114
[#110]: https://github.com/kent-tokyo/hoppin/pull/110
[#108]: https://github.com/kent-tokyo/hoppin/pull/108
[#107]: https://github.com/kent-tokyo/hoppin/pull/107
[#106]: https://github.com/kent-tokyo/hoppin/pull/106
[#103]: https://github.com/kent-tokyo/hoppin/pull/103
[#102]: https://github.com/kent-tokyo/hoppin/pull/102
[#101]: https://github.com/kent-tokyo/hoppin/pull/101
[#100]: https://github.com/kent-tokyo/hoppin/pull/100
[#99]: https://github.com/kent-tokyo/hoppin/pull/99
[#97]: https://github.com/kent-tokyo/hoppin/pull/97
[#96]: https://github.com/kent-tokyo/hoppin/pull/96
[#94]: https://github.com/kent-tokyo/hoppin/pull/94
[#91]: https://github.com/kent-tokyo/hoppin/pull/91
[#89]: https://github.com/kent-tokyo/hoppin/pull/89
[#88]: https://github.com/kent-tokyo/hoppin/pull/88
[#84]: https://github.com/kent-tokyo/hoppin/pull/84
[#82]: https://github.com/kent-tokyo/hoppin/pull/82
[#80]: https://github.com/kent-tokyo/hoppin/pull/80
[#86]: https://github.com/kent-tokyo/hoppin/pull/86
[#79]: https://github.com/kent-tokyo/hoppin/pull/79
[#78]: https://github.com/kent-tokyo/hoppin/pull/78
[#77]: https://github.com/kent-tokyo/hoppin/pull/77
[#75]: https://github.com/kent-tokyo/hoppin/pull/75
[#68]: https://github.com/kent-tokyo/hoppin/pull/68
[#67]: https://github.com/kent-tokyo/hoppin/pull/67
[#66]: https://github.com/kent-tokyo/hoppin/pull/66
[#65]: https://github.com/kent-tokyo/hoppin/pull/65
[#64]: https://github.com/kent-tokyo/hoppin/pull/64
[#63]: https://github.com/kent-tokyo/hoppin/pull/63
[#61]: https://github.com/kent-tokyo/hoppin/pull/61
[#60]: https://github.com/kent-tokyo/hoppin/pull/60
[#59]: https://github.com/kent-tokyo/hoppin/pull/59
[#58]: https://github.com/kent-tokyo/hoppin/pull/58
[#57]: https://github.com/kent-tokyo/hoppin/pull/57

[#29]: https://github.com/kent-tokyo/hoppin/pull/29
[#349]: https://github.com/kent-tokyo/hoppin/pull/349
[#350]: https://github.com/kent-tokyo/hoppin/pull/350
[#351]: https://github.com/kent-tokyo/hoppin/pull/351
[#352]: https://github.com/kent-tokyo/hoppin/pull/352
[#353]: https://github.com/kent-tokyo/hoppin/pull/353
[#354]: https://github.com/kent-tokyo/hoppin/pull/354
[#355]: https://github.com/kent-tokyo/hoppin/pull/355
[#356]: https://github.com/kent-tokyo/hoppin/pull/356
[#357]: https://github.com/kent-tokyo/hoppin/pull/357
[#358]: https://github.com/kent-tokyo/hoppin/pull/358
[#359]: https://github.com/kent-tokyo/hoppin/pull/359
[#360]: https://github.com/kent-tokyo/hoppin/pull/360
[#361]: https://github.com/kent-tokyo/hoppin/pull/361
[#362]: https://github.com/kent-tokyo/hoppin/pull/362
[#363]: https://github.com/kent-tokyo/hoppin/pull/363
[#364]: https://github.com/kent-tokyo/hoppin/pull/364
[#365]: https://github.com/kent-tokyo/hoppin/pull/365
[#367]: https://github.com/kent-tokyo/hoppin/pull/367
[#368]: https://github.com/kent-tokyo/hoppin/pull/368
[#369]: https://github.com/kent-tokyo/hoppin/pull/369
[#370]: https://github.com/kent-tokyo/hoppin/pull/370
[#371]: https://github.com/kent-tokyo/hoppin/pull/371
[#372]: https://github.com/kent-tokyo/hoppin/pull/372
[#373]: https://github.com/kent-tokyo/hoppin/pull/373
[#374]: https://github.com/kent-tokyo/hoppin/pull/374
[#375]: https://github.com/kent-tokyo/hoppin/pull/375
[#376]: https://github.com/kent-tokyo/hoppin/pull/376
[#377]: https://github.com/kent-tokyo/hoppin/pull/377
[#378]: https://github.com/kent-tokyo/hoppin/pull/378
[#383]: https://github.com/kent-tokyo/hoppin/pull/383
[#384]: https://github.com/kent-tokyo/hoppin/pull/384
[#385]: https://github.com/kent-tokyo/hoppin/pull/385
[#386]: https://github.com/kent-tokyo/hoppin/pull/386
[#387]: https://github.com/kent-tokyo/hoppin/pull/387
[#388]: https://github.com/kent-tokyo/hoppin/pull/388
[#389]: https://github.com/kent-tokyo/hoppin/pull/389
[#390]: https://github.com/kent-tokyo/hoppin/pull/390
[#391]: https://github.com/kent-tokyo/hoppin/pull/391
