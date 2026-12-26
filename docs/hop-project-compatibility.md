# Moving an Apache Hop 2.17.0 project

English | [Japanese](hop-project-compatibility.ja.md)

This guide was written against Hoppin v0.8.7 and checked with synthetic tests shaped like the reported formats; real company definitions were not part of the tests.

## Analyze and import a project

```text
hoppin hop analyze --json --env environment.json ./project
hoppin hop import --dry-run --json --env environment.json ./project
hoppin hop import --json --env environment.json ./project
```

A project import lists every HPL and HWF, including ones nothing references. Child definitions share one TOML and the calling action stays in the generated workflow. Outputs are written next to the originals. In the JSON, `kept` is an existing TOML that was kept, `review` a conversion with notes and `not_imported` a file that could not be produced; any such file makes the import exit non-zero. Analyze, import and dry run execute no SQL, S3 writes, notifications or external programs.

If a RowGenerator string is in `value` rather than the standard `nullif`, analyze and import report the column. After confirming the producer's format, `hop import --generator-value` reads it. The conversion stops if both hold different values, if an empty string is set explicitly, or if a non-string type uses `value`.

`hop import --guard-csv` sets `min-rows = 1` on CSV outputs, `min-file-rows = 1` on each CSV input, and `fail-on-rejected = true` on the pipeline and the workflow actions that call it. The per-file minimum counts raw data rows of each discovered file. It does not check expected files that a wildcard did not find, freshness, or rows after processing. See what is applied with `--dry-run --json`. The conversion stops when CSV outputs mix with immediate external updates or there are several outputs. It does not set up fallback switching or per-run S3 keys.

If you know the CSV names and row counts, pass a common JSON with `--csv-manifest`. This requires two files for `read` in `pipelines/input.hpl`; counts are raw rows read, without header and footer. `modified_after_unix` is optional and takes a Unix-seconds string or a runtime variable.

```json
{
  "inputs": [{
    "pipeline": "pipelines/input.hpl",
    "step": "read",
    "files": {"sales_${YYYYMM}.csv": 100, "returns_${YYYYMM}.csv": 10},
    "modified_after_unix": "${BATCH_START_UNIX}"
  }]
}
```

```text
hoppin hop import --csv-manifest manifest.json --dry-run --json ./project
hoppin hop import --csv-manifest manifest.json --json ./project
hoppin run --param YYYYMM=202612 --param BATCH_START_UNIX=1798761600 ./project/pipelines/input.hoppin.toml
```

`--guard-csv` is applied too and the CSV outputs are held back. A missing file, extra match, duplicate name, count mismatch or older modification time fails the run. File names after expansion must be unique names without path separators or wildcards. Only local CSV is covered and names are case-sensitive. The modification time is only read before reading; it does not stop later changes or prove the data is this run's. Counts after processing or after COPY are not checked, so prepare stable inputs and reconcile the target. With `--fallback-policy`, give the needed inputs for both main and fallback.

To also verify content, write each `files` value in this form. One input then needs SHA-256 for all files; `bytes` (exact raw size) is optional. Plain integers still work.

```json
{
  "inputs": [{
    "pipeline": "pipelines/input.hpl",
    "step": "read",
    "files": {
      "sales_${YYYYMM}.csv": {"rows": 100, "sha256": "${SALES_SHA256}", "bytes": 4096},
      "returns_${YYYYMM}.csv": {"rows": 10, "sha256": "${RETURNS_SHA256}"}
    }
  }]
}
```

Pass 64 hex digits at run time, either case. The raw bytes, including BOM, header and line breaks, are hashed as they are read; a mismatch fails before commit. Take the expected values from a trusted source that identifies the batch. This covers uncompressed local CSV. `--dry-run` and `run --check` do not read all files to compare content. The file list is not locked against concurrent writes, and counts after processing or in Snowflake COPY are not checked.

If any definition fails to convert in an import with safety settings, no TOML is written. `not_written` in the JSON means it converted but was not written because another failed. To reuse an existing TOML as a safe conversion, reconvert all with `--force`.

### Fallback for a single COPY

Name the pair in JSON; paths are relative to the project folder.

```json
{
  "pairs": [{
    "workflow": "workflows/load.hwf",
    "primary": "main conversion",
    "fallback": "fallback conversion",
    "primary_pipeline": "pipelines/main.hpl",
    "fallback_pipeline": "pipelines/backup.hpl",
    "sql_action": "load",
    "sql_pipeline": "pipelines/copy.hpl",
    "published_uri": "s3://example-bucket/runs/${HOPPIN_WORKFLOW_RUN_ID}/data.csv"
  }]
}
```

```text
hoppin hop import --fallback-policy fallback.json --dry-run --json ./project
hoppin hop import --fallback-policy fallback.json --json ./project
```

Main and fallback write separate run-ID temporary CSVs and require at least one row and no bad rows. Only the successful candidate is published, conditionally, to a run-ID S3 key, and only then is the load run. If the original COPY referred to the S3 URI, the conversion passes the published URI. A failed publish or two failed candidates skip the load.

To prevent COPY deleting a published file, `PURGE = FALSE` is added if the SQL does not set it. An explicit `PURGE = FALSE` is kept; `PURGE = TRUE` or SQL whose setting cannot be determined stops the conversion, because of table-level COPY defaults too ([Snowflake COPY INTO](https://docs.snowflake.com/en/sql-reference/sql/copy-into-table)). The expected row count must be an integer of 1 or more at run time; empty or 0 fails before COPY. Regenerate older safe TOML that has no `PURGE = FALSE`.

The COPY runs in a Snowflake transaction. The query ID and per-file result are read right after it, and it commits only if the target is the one published file, rows read and loaded match the candidate's output count, and there are no errors. Zero rows, partial load, another file or a count mismatch roll back. If the commit response is not confirmed, the result is reported as unknown and fails.

To notify after a fallback failure, add `"notification_action": "notify"` and `"notification_pipeline": "pipelines/notify.hpl"` to the pair. The success and failure of the notification must both lead to the same ABORT; transport errors and non-2xx responses are recorded as notification failures. Destination and body are not shown in diagnostics.

The automatic setup covers the case where the main's failure leads to the fallback, both successes lead to the same SQL, and the SQL is a single COPY. Several COPYs, scripts with DELETE or UPDATE, and branches that cannot be decided stop with a report. The published S3 key includes `HOPPIN_WORKFLOW_RUN_ID`; other variables such as year-month are allowed, and the expanded URI is checked before publishing and passed to COPY unchanged. The successful candidate's local temporary CSV remains, so clean old run-ID folders in operations.

### Replace a reviewed SQL call with a multi-file update

The meaning of the original SQL is not guessed: a call you have reviewed is replaced with `snowflake-replace-staged`. Prepare the [multi-CSV manifest](hop-snowflake-migration-safety.md#applying-several-csv-files-of-the-day-together) with target table, scopes, files and expected counts first, and compare it with the original SQL to confirm targets, normalization, inputs and transaction boundaries. This does not prove syntax or equivalence.

Get fingerprints in Windows PowerShell (content and destinations need not be shown):

```powershell
(Get-FileHash -Algorithm SHA256 .\pipelines\update.hpl).Hash
(Get-FileHash -Algorithm SHA256 .\manifests\update.toml).Hash
```

Put them in `staged-policy.json`; paths are relative to the project root.

```json
{
  "replacements": [{
    "workflow": "workflows/load.hwf",
    "action": "update",
    "sql_pipeline": "pipelines/update.hpl",
    "pipeline_sha256": "<64-digit fingerprint of update.hpl>",
    "manifest": "manifests/update.toml",
    "manifest_sha256": "<64-digit fingerprint of update.toml>",
    "confirm_behavior_change": true
  }]
}
```

```text
hoppin hop import --staged-replace-policy staged-policy.json --env environment.json --dry-run --json ./project
hoppin hop import --staged-replace-policy staged-policy.json --env environment.json --json ./project
```

Only the named calls in the HWF are replaced; call count and success/failure hops stay. Other calls or standalone runs of the same SQL pipeline are not replaced. It stops if a fingerprint differs, the connection is not confirmed as Snowflake, there is processing other than SQL, or the child is asynchronous, retried or takes explicit parameters; also on unconditional hops from the target and on failure hops other than to the named notification or ABORT. Combining the same call with `--fallback-policy` is not covered.

For a notification add `"notification_action": "notify"`, `"notification_pipeline": "pipelines/notice.hpl"` and `"notification_sha256"` to the same item. The notification pipeline generates one row and POSTs once, runs only when the update fails, and both its success and failure lead to the same ABORT. For that call only, transport errors and non-2xx responses are recorded as notification failures and the original failure is kept. Destination and body are not shown. If the RowGenerator uses the non-standard `value`, pass `--generator-value`; a setting that would give an empty body stops the conversion, and an empty body after expansion fails without POSTing.

The failure is kept in the parent's final result. The manifest fingerprint is checked at run time too, and a change stops before connecting to Snowflake. Daily expected counts can be variables (`rows = "${ACTUAL_ROWS}"`) resolved to an integer of 1 or more from the environment. `--dry-run` is a static check and does not evaluate runtime variables or contact Snowflake or S3. Use unique S3 keys per run ID and do not overwrite after publishing.

After replacement the SQL child pipeline no longer runs; the manifest's processing does. Equivalence for flows that use the child's statistics or result rows is not guaranteed; check the paths.

Without connection metadata, assign it in the import environment file:

```json
{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}
```

`DEMO` is the connection name; if the name itself is the variable `CONN`, set `CONN_URL`. Snowflake authentication comes from environment variables at run time.

## JavaScript string operations

Strings in `ScriptValueMod` support `length`, `substring`, `charAt`, `indexOf`, `includes`, `startsWith`, `endsWith` and string-search `replace`. `replace` replaces the first match only and handles `$$`, `$&`, `` $` `` and `$'`. Positions and lengths are UTF-16 units. Numeric indexes must be integers; position arguments to `includes`, `startsWith` and `endsWith` and general regular-expression `replace` are not covered. A result that would be a lone UTF-16 surrogate is an error instead of being altered, and so is a string operation on a non-string value.

String escapes (`\xNN`, `\uNNNN`, surrogate pairs) are read and values with mixed quotes kept. Unclosed strings or comments, invalid escapes and lone surrogates stop the conversion.

## JavaScript values

Operators and conversions follow Hop's JavaScript, not SQL. An empty field is `null`: 0 in sums and `null` in text. `+` joins text when either side is text. A field is true whenever it is not empty, `==` between two fields is true only when both are empty, and `===` between a field and a constant is never true. A result going into an Integer field drops its fraction, `Math.round` rounds `.5` toward positive infinity, `replace(value, pattern, text)` takes a regular expression, and `num2str`, `str2num`, `parseInt` and `parseFloat` read and write numbers as Hop does. Sums, differences and products of whole and decimal numbers stay exact, where Hop uses binary floating point. A result that is not a number (`NaN`, infinity) is rejected for numeric fields, and a date used in text or arithmetic is rejected because Hop's result depends on Java and the time zone.

## JavaScript NULL checks and row control

`if` / `else if` / `else` that compare `row[index]` (column found by `rowMeta.indexOfValue`) with `null` or a constant string run in order. `==`, `!=`, `===`, `!==`, swapped operands, negation, AND and OR are supported. Each branch sets one of `CONTINUE_PIPELINE`, `SKIP_PIPELINE` or `ERROR_PIPELINE`; for example error on a NULL required column, skip the footer, pass the rest. Skipped rows are counted as excluded and errors stop the run.

Columns compared with strings must be `String` in the runtime schema. Empty and NULL differ, and surrounding spaces and leading zeros are kept. Comparing numbers with strings by JavaScript coercion is not covered and errors. Up to 64 conditions.

Date validity and year checks, `getVariable`, comparisons with numeric literals, scripts with escapes or block comments, field assignments, several independent `if`s and non-status actions are not covered and stop the conversion; this does not cover every real year check. To protect existing output, use outputs whose commit can be held back and no immediate external updates.

## Reviewed year checks

The meaning of your JavaScript is not guessed; only row scripts you have checked are replaced with a strict year check. This does not analyze the code or prove equivalence: it is an explicit migration setting that changes behavior. Get the fingerprint without showing the script:

```text
hoppin hop script-fingerprint --step "year check" --json pipelines/input.hpl
```

Write `script_sha256` for each item of `year-policy.json`. `confirm_behavior_change` selects the reviewed replacement. A fixed year is `"2024"`; a runtime variable is:

```json
{
  "overrides": [{
    "pipeline": "pipelines/input.hpl",
    "step": "year check",
    "script_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
    "field": "date",
    "year": "${TARGET_YEAR}",
    "footer_values": ["total"],
    "confirm_behavior_change": true
  }]
}
```

```text
hoppin hop import --year-guard-policy year-policy.json --dry-run --json ./project
hoppin hop import --year-guard-policy year-policy.json --json ./project
```

Replace the example `script_sha256` with the real value. The conversion stops if the fingerprint changed, the target is unconnected, duplicated or of another type, or there are start/end scripts or column additions, renames or casts. The whole selected row script is replaced without being run, so confirm it did not change values or do external work. The dry run shows what is replaced and how behavior changes.

The check requires an exact `YYYY/MM/DD` or `YYYY-MM-DD` real date. The target year passes, a real date in another year is excluded, and NULL, empty or invalid required dates abort. Only when `footer_values` is set are rows whose first column equals one of them and all others are NULL or empty excluded; footer detection needs two or more String columns. Whitespace is not empty. Exclusions are counted apart from errors.

The setting turns on `--guard-csv` and requires a pipeline with one holdable CSV output and no immediate external updates. It can be combined with `--fallback-policy` and `--csv-manifest`; per-file counts count rows before the year check. It is verified during `run` on real data, and an all-excluded or bad-row input still stops the existing output from being committed. Comparing old and new results and checking the Snowflake update unit remain separate.

## Item status

Workflow conversion detects and stops on missing or duplicate names, missing or unreachable hop ends, self hops, inputs to the start action, hops from a failed start and name clashes after splitting. Several `SPECIAL` starts, non-start `SPECIAL` and repeating schedules are not converted automatically; check the original and how it runs. Disabled hops are not part of the path.

| Item | v0.8.7 | Added since, and what remains |
|---|---|---|
| A1 project import | Directory analysis, recursive child import from one HWF | Directory import, dry run, JSON results, explicit connection assignment. Unresolved dynamic references need runtime settings |
| A2 one-time execution | Part of ExecSql, limited with inputs | RowGenerator of one row and no fields, both plugin IDs, two variable tags |
| A3 Snowflake SQL | Sent to Snowflake from hand-written workflow SQL; limits on dollar quotes in `db-query` | Single statements, quote-aware splitting, one session, ROLLBACK on failure; original conditions and COPY options kept; lone TRUNCATE reported. Real counts, SQLID and dynamic SQL/DDL boundaries need checking |
| A4 ordering | Basic success, failure and unconditional hops, synchronous children | Actions reachable from SPECIAL; three paths checked. Inheritance of result files and rows is not verified for every form |
| A5 fallback and duplicates | Branches run in order | Identical simultaneous hops stop with position and condition; several failure branches report order. Inserting the publish check into existing HWFs remains |
| A6 notify and ABORT | Basic REST, SUCCESS, ABORT; response column and timeout differences | result/fieldname, per-call timeout, no resend, variable URLs not expanded. Check per action |
| B1 input | Basic Excel, CSV, local masks, string columns | CSV enclosure and header count checked; names by position without header; XLSX POI to Calamine, SAX_POI to the row reader, with Calamine as a retry. XLS and others use their own reader. Automatic fallback setup and data comparison remain |
| B2 columns | Basic select and rename; ordering differs for unlisted columns | Listed order then the rest |
| B3 JavaScript | Simple assignments, conditions, some string methods | Appendix month-start completion converted. Java date-time and rowMeta row control; not all eight script families |
| B4 output | Basic CSV and S3; forced quoting differs | Forced quoting converted, no period for an empty extension. Check NULL, line breaks and Japanese after S3 and COPY on a real account |
| C1 file checks | Fixed names and branches | Arrival and no-arrival checked with the empty flag; wildcards and missing branches exist. Separating share failures from "missing" automatically remains |
| C2 external commands | Arguments rebuilt into a command string | Program, argument array and working folder kept apart; empty arguments, Japanese, quotes and non-zero exit checked locally. Windows run remains |
| C3 comparison | Static analysis and comparison of one local output | Project JSON, dry run, refusal to compare runs with side effects; `compare-csv` counts numeric differences, duplicates and NULLs. Automatic matching of old and new workflow paths remains |

## Run-time safety

Do not merge separate transactions when moving SQL. Minimum rows, stopping before commit on bad rows, per-run S3 publishing and bulk replacement are set explicitly; turning them on makes empty input or bad rows fail where they were tolerated before.

Use analyze or dry run to inspect production SQL and webhooks. Compare old and new values with separately captured CSVs. For acceptance on a real system, check every column from another Snowflake session before and after, that old data survives, per-file COPY counts, transaction boundaries and the workflow path taken.

### JavaScript string operations in detail

`ScriptValueMod` string operations `length`, `indexOf`, `lastIndexOf`, `includes`, `startsWith`, `endsWith`, `substring`, `slice`, `charAt` and string-search `replace` are converted with UTF-16 code-unit positions, as in JavaScript. String-search `replace` replaces the first match only and interprets `$$`, `$&`, `` $` `` and `$'`; regular-expression replacement is converted only for the limited supported patterns.

At run time the receiver, search and replacement must be strings and positions integers. JavaScript's implicit conversions are not supported; NULL or other types are row errors. Cutting out half a surrogate pair is an error because Hoppin's UTF-8 strings cannot hold it. To keep partial output unpublished, also disallow bad rows in child processing. Full JavaScript syntax and equivalence with a real Hop run are not guaranteed.

String literals keep escapes for line breaks, tabs and control characters, `\xNN`, `\uNNNN`, surrogate pairs, quotes, backslashes and line continuations. Unclosed strings or comments, bad hex escapes, lone surrogates and legacy octal escapes stop the conversion. JavaScript diagnostics do not include notification bodies or URL values from expressions.

For saved old and new run reports see [compare saved execution reports](compare-runs.md). Reading raw Hop logs is not supported.

### Text File Input

Declared string fields are read in definition order, not by header name. Per-field `nullif`, `ifnull`, repeat and trim are converted. The strings `NULL` and `\N`, surrounding spaces and leading zeros are not removed by default NULL markers. Without a header the first line is data and names are assigned by position. The delimiter is a fixed single ASCII character, TAB included; unset, multi-character or variable delimiters and undeclared fields stop the conversion.

An optional local file that is missing, or a wildcard with no match, gives zero rows. Access errors on the parent folder and broken links fail; optional remote inputs are not supported. Zero rows can still update outputs, so use `--guard-csv` to protect old ones. Field settings assume Hop's default `HOP_EMPTY_STRING_DIFFERS_FROM_NULL=N`; values with variables and non-ASCII NULL markers that change case stop the conversion. Check how later steps treat empty and NULL.

Row filters, exclude masks, file names from earlier steps, wrapped or paged formats, keeping blank lines, added file-name or line-number columns, error suppression and error columns, row limits, external schemas, non-string types and explicit compression cannot be reproduced; the conversion stops and names them. Check each setting in your definition. Rows with a different number of columns may be handled unlike Hop and are bad rows in Hoppin; use `fail-on-rejected` with outputs whose commit can be held back.
