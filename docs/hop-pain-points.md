# Apache Hop pain points and how Hoppin addresses them

English | [日本語](hop-pain-points.ja.md)

Research notes from the public Apache Hop issue tracker, used to decide what Hoppin must do better and when. Every item below ends up as a concrete line in [ROADMAP.md](../ROADMAP.md).

> The “Version” column and the version numbers below come from the roadmap before it was reordered to catch up with Apache Hop (2026-12-16). The items are unchanged; [ROADMAP.md](../ROADMAP.md) shows the phase each one now belongs to.

## Method

- Source: [github.com/apache/hop/issues](https://github.com/apache/hop/issues), read on 2026-12-16 through the public GitHub search API. At that date the repository had **4,019 issues** (233 open, 565 labelled `bug`) and **5,599 pull requests**. Issues before the end of 2022 lived in the Apache JIRA (`HOP-` keys); they are not counted here.
- For each category we searched issue **titles** for a set of keywords (listed in the table). The counts are keyword hits, not a manual classification: one issue can appear in several categories, and some hits are off-topic. Treat them as an order of magnitude.
- Representative issues were chosen by number of comments and by how directly they show a user-facing problem. Most are closed; the point is which kinds of problems keep coming back, not whether a single one is fixed.
- Read-only research: nothing was posted to the Apache Hop project.

## Summary

| # | Category | Title hits | Typical problem | Hoppin answer | Version |
|---|---|---:|---|---|---|
| 1 | Performance, memory, hangs | 51 + 43 | Heap exhaustion, slower than Kettle, pipelines that hang or deadlock | Streaming with bounded memory, deadlock-free design, benchmarks in CI | 0.1.0 → 1.0.0 |
| 2 | Startup, Java, install | 15 + 78 | Slow GUI start, JVM/SWT/driver problems per OS | Native single binary, no JVM, drivers built in | 0.1.0 |
| 3 | CSV / text files | 77 | Line breaks in fields, null strings, silent “no file found” | RFC 4180 reader, explicit null policy, fail when nothing matches | 0.1.0 |
| 4 | Encodings, CJK, mojibake | 12 | Chinese text garbled, encoding setting ignored | CJK-first encoding layer, encoding honoured everywhere | 0.1.0 |
| 5 | Numbers, dates, locale, null | 33 + 19 + 45 | UI language changes decimal separator, scientific notation, OS-dependent null | Locale-independent data, exact decimals, one null rule | 0.1.0 |
| 6 | Snowflake and DB loaders | 18 + 94 | Identifier case lost, stage files, timestamps, connection leaks | Quoted identifiers, compressed stage upload, TZ tests, transactional cleanup | 0.2.0 |
| 7 | Secrets | 53 | Passwords in clear text, encrypted values unusable as variables | Secrets from env / key file, masked in logs | 0.2.0 |
| 8 | Variables and parameters | 228 | Unclear resolution order, parameters not passed, regressions | One documented precedence, `${VAR:-default}`, `hoppin vars` | 0.3.0 |
| 9 | Error handling, logging | 94 + 103 | Cryptic errors, silent failures, runs stuck “running” | Errors with file/row/column, JSON run result, exit codes | 0.3.0 → 1.0.0 |
| 10 | GUI / UX | 404 | GUI freezes, slow canvas, HiDPI/Wayland issues | Web UI, heavy work off the UI thread, cancellable preview | 0.4.0 |
| 11 | Upgrades, regressions, migration | 91 + 45 | Behaviour changes between minor versions, PDI import gaps | Golden-file regression suite, migration report | 0.5.0 |
| 12 | Docker, server, deploy | 46 | Root image, CVEs, no graceful shutdown, server memory growth | Minimal non-root image, SIGTERM handling, health check | 1.0.0 |
| 13 | Excel / Apache POI | 38 | See [excel-compat.md](excel-compat.md) | — | 0.2.0 |

Keywords used: (1) `slow, performance, memory, OutOfMemory, leak` + `hang, freeze, frozen, stuck, deadlock`; (2) `startup, start up, launch, takes long` + `java, JDK, JRE, hop-gui.sh, install`; (3) `csv, text file`; (4) `encoding, charset, UTF-8, BOM, Chinese, Japanese`; (5) `date, timestamp, timezone, decimal, number format` + `precision, decimal, scientific notation, BigNumber, locale` + `null, empty string`; (6) `snowflake` + `bulk load, bulk loader, table output, insert update, batch`; (7) `password, secret, encrypt, credentials`; (8) `variable(s), parameter(s)`; (9) `error handling, NullPointerException, NPE, exception` + `logging, log`; (10) `GUI, canvas, dialog, UI, hop web`; (11) `upgrade, upgrading, regression, no longer` + `kettle, PDI, migration, import`; (12) `docker, kubernetes, container, helm`; (13) `excel, POI, xlsx`.

## 1. Performance, memory and hangs

- [#5819](https://github.com/apache/hop/issues/5819) Java heap space; [#4234](https://github.com/apache/hop/issues/4234) Insert/Update causes a burst of Oracle memory; [#2796](https://github.com/apache/hop/issues/2796) Hop Server memory keeps growing despite `object_timeout_minutes`.
- [#6265](https://github.com/apache/hop/issues/6265) Filter Rows slower in Hop than in Pentaho Kettle; [#6239](https://github.com/apache/hop/issues/6239) `logRowLevel` without a level check causes severe slowdown; [#2235](https://github.com/apache/hop/issues/2235) unzip of a large archive extremely slow.
- [#5366](https://github.com/apache/hop/issues/5366) Table Input preview hangs on large tables even with a row limit; [#9713](https://github.com/apache/hop/issues/9713) Hop 2.20 hangs on parallel workflows with loops; [#5454](https://github.com/apache/hop/issues/5454) pipeline stays “running” after success.
- Deadlocks by design: [#3740](https://github.com/apache/hop/issues/3740) (Stream Lookup) and [#4514](https://github.com/apache/hop/issues/4514) (Merge Join) were closed by *documenting* the deadlock; [#7752](https://github.com/apache/hop/issues/7752) proposes a fix.

**Hoppin.** Streaming readers with bounded buffers so memory does not grow with file size (benchmark target: 10 GB CSV in ≤ 512 MB). Logging cost must be zero when a level is off. Preview always pushes the row limit down to the source and can be cancelled. Lookups and joins are designed so they cannot deadlock (the lookup side is fully read, or the join is sort-merge on bounded channels) instead of documenting the deadlock. A Hop-vs-Hoppin speed comparison runs in CI from 0.1.0.

## 2. Startup, Java and install

- [#9153](https://github.com/apache/hop/issues/9153) Improve Hop GUI startup time; [#9775](https://github.com/apache/hop/issues/9775) start Java with AppCDS; [#9150](https://github.com/apache/hop/issues/9150) start log4j2 in a background thread — startup time is an ongoing project.
- [#3172](https://github.com/apache/hop/issues/3172) Running Hop on Mac M1/M2; [#5701](https://github.com/apache/hop/issues/5701) and [#3082](https://github.com/apache/hop/issues/3082) SWT image errors on Debian / GNOME Wayland; [#4619](https://github.com/apache/hop/issues/4619) “point users to X11”; [#6041](https://github.com/apache/hop/issues/6041) GUI not responding on Windows Server.
- [#1904](https://github.com/apache/hop/issues/1904) `ClassNotFoundException: org.gjt.mm.mysql.Driver`; [#2488](https://github.com/apache/hop/issues/2488) show whether a JDBC driver is installed; [#4050](https://github.com/apache/hop/issues/4050) BigQuery `NoSuchMethodError` from dependency conflicts; [#7964](https://github.com/apache/hop/issues/7964) Snowflake JDBC needs > v5 on Mac.

**Hoppin.** One native binary per OS with no JVM, no SWT, no user-installed drivers. Snowflake uses the built-in client, so there is no JDBC jar to match. Targets stay as in the roadmap: CLI start ≤ 100 ms, server start ≤ 1 s. `hoppin doctor` (0.1.0) prints version, OS, and which connectors are available, so “is the driver installed?” never needs a forum thread.

## 3. CSV and text files

- [#4022](https://github.com/apache/hop/issues/4022) Text file input can't read data with line breaks inside fields; [#7301](https://github.com/apache/hop/issues/7301) CSV Input “Get Fields” + preview throws `Unknown type None`.
- [#5725](https://github.com/apache/hop/issues/5725) Text file input doesn't keep the null string; [#4303](https://github.com/apache/hop/issues/4303) trailing spaces in output; [#5028](https://github.com/apache/hop/issues/5028) date format ignored in output.
- [#5118](https://github.com/apache/hop/issues/5118) no warning when no file is selected/found; [#2059](https://github.com/apache/hop/issues/2059) compressed CSV (gzip) support; [#4558](https://github.com/apache/hop/issues/4558) concurrent writes; [#6865](https://github.com/apache/hop/issues/6865) CSV Input doesn't save the metadata schema.

**Hoppin (0.1.0).** RFC 4180 reader (quoted line breaks, doubled quotes) tested with real files. Type inference never returns an “unknown” type: it falls back to text. A run whose file pattern matches nothing fails by default (as `--on-missing` already does for months). gzip input. Null markers are explicit options, and values are never trimmed unless asked.

## 4. Encodings, CJK and mojibake

Only 12 title hits — but that is a finding in itself. Hop's tracker is English-only, and CJK users who hit mojibake tend to work around it instead of filing issues. The hits we do have are telling:

- [#3590](https://github.com/apache/hop/issues/3590) (11 comments) Chinese characters in a workflow appear garbled when viewing remote results.
- [#3159](https://github.com/apache/hop/issues/3159) an issue filed entirely in Chinese (Kettle step missing in Hop) — CJK users are there, but outside the usual channels.
- [#6666](https://github.com/apache/hop/issues/6666) German umlauts misencoded when the SQL action reads a UTF-8 SQL file; [#5222](https://github.com/apache/hop/issues/5222) “Get data from XML” ignores the encoding setting and always uses UTF-8; [#5805](https://github.com/apache/hop/issues/5805) REST client response encoding; [#9745](https://github.com/apache/hop/issues/9745) file metadata stores a `Charset` object in a string field.

The pattern: the encoding option exists, but not every component honours it, and some paths silently fall back to the platform default.

**Hoppin (0.1.0).** One encoding layer used by every reader (CSV, SQL files, JSON/XML later, HTTP responses). No platform-default encoding anywhere: the default is UTF-8 (with BOM detection) on every OS. Unmappable characters are reported, never replaced silently. The CJK correctness suite (ja / zh-Hans / zh-Hant / ko round trips) runs on all three OSes. Server and remote-run results are UTF-8 end to end (the [#3590](https://github.com/apache/hop/issues/3590) case).

## 5. Numbers, dates, locale and null

- [#2814](https://github.com/apache/hop/issues/2814) (14 comments) changing the GUI language also changes the decimal separator.
- [#6111](https://github.com/apache/hop/issues/6111) numbers serialized in scientific notation, losing precision downstream; [#9677](https://github.com/apache/hop/issues/9677) SQL file output writes locale-formatted numbers and dates into `INSERT`; [#9678](https://github.com/apache/hop/issues/9678) PostgreSQL bulk loader writes locale-dependent dates.
- [#5947](https://github.com/apache/hop/issues/5947) Parquet decimals read incorrectly; [#8303](https://github.com/apache/hop/issues/8303) Oracle `NUMBER(20,10)` inferred as `Number` instead of `BigNumber` (regression in 2.19); [#9302](https://github.com/apache/hop/issues/9302) script transform truncates a BigNumber.
- [#7677](https://github.com/apache/hop/issues/7677) `HOP_EMPTY_STRING_DIFFERS_FROM_NULL=Y` honoured on Windows but not on Linux; [#2024](https://github.com/apache/hop/issues/2024) Null If doesn't nullify empty fields; [#4227](https://github.com/apache/hop/issues/4227) Select freezes Hop when a date format disagrees with the locale.

**Hoppin (0.1.0).** Data formats never depend on the UI language or the OS locale: parsing and output use explicit formats, and machine-facing output (SQL, staged files) always uses a fixed, locale-free form. Decimals are exact (Arrow `Decimal128`), never floats, never scientific notation. One null/empty-string rule, the same on every OS, chosen per run. Bad dates are row errors, never a freeze. Japanese era dates are already on the roadmap.

## 6. Snowflake and database loaders

- [#3247](https://github.com/apache/hop/issues/3247) Snowflake bulk loader always deletes staging files (nothing left to debug); [#3781](https://github.com/apache/hop/issues/3781) does not respect lowercase schema/table names; [#2298](https://github.com/apache/hop/issues/2298) doesn't format dates and timestamps correctly; [#2297](https://github.com/apache/hop/issues/2297) reading timestamps returns null.
- [#4467](https://github.com/apache/hop/issues/4467) gzip the stream before staging; [#3245](https://github.com/apache/hop/issues/3245) option to truncate the table; [#4054](https://github.com/apache/hop/issues/4054) manage the connection through variables; [#3158](https://github.com/apache/hop/issues/3158) cache the connection.
- Generic table output: [#4002](https://github.com/apache/hop/issues/4002) field names not quoted; [#6646](https://github.com/apache/hop/issues/6646) boolean conversion on Oracle; [#7257](https://github.com/apache/hop/issues/7257) regression on null booleans (PostgreSQL); [#5970](https://github.com/apache/hop/issues/5970) connection leak after a SQL exception; [#3510](https://github.com/apache/hop/issues/3510) DuckDB file stays locked after a failed output.

**Hoppin (0.2.0).** Always quote identifiers and keep their case (Japanese / Chinese / Korean and lowercase table names must work as written). Compress before upload to the stage. Remove stage files after success, keep them on failure for diagnosis (configurable). Round-trip tests for `DATE`, `TIMESTAMP_NTZ / LTZ / TZ`, `BOOLEAN` and nulls. Connections and transactions are always closed or rolled back on error. Truncate/replace is covered by the load strategies (period replace now, full replace in 0.6.0).

## 7. Secrets

- [#3309](https://github.com/apache/hop/issues/3309) store encrypted passwords as variables; [#2241](https://github.com/apache/hop/issues/2241) encrypted passwords unusable for MongoDB; [#3778](https://github.com/apache/hop/issues/3778) Move Files needs SFTP passwords in clear text; [#5097](https://github.com/apache/hop/issues/5097) encrypt passwords in Hop Web authentication; [#7143](https://github.com/apache/hop/issues/7143) missing library for GCP Secret Manager.

**Hoppin (0.2.0).** Credentials are read from environment variables, a key file (Snowflake key-pair) or the OS keychain, and are never written to project files, run history or logs (masked). Config files refer to secrets by name.

## 8. Variables and parameters

The second-largest category (228 title hits).

- [#3454](https://github.com/apache/hop/issues/3454) (18 comments) “an improved method to resolve variable expressions”; [#5787](https://github.com/apache/hop/issues/5787) default resolver for variables.
- [#2802](https://github.com/apache/hop/issues/2802) a parameter is not passed if it is in the list but not set; [#2374](https://github.com/apache/hop/issues/2374) passing parameters to `hop-run`; [#8084](https://github.com/apache/hop/issues/8084) regression 2.18 → 2.19, “pass parameter values to sub pipeline” no longer isolates parameters.
- [#5226](https://github.com/apache/hop/issues/5226) environment variables not replaced on environment change; [#8187](https://github.com/apache/hop/issues/8187) project variables not resolved in environment file paths; [#3324](https://github.com/apache/hop/issues/3324) (27 comments) file dialog prepends a path when editing environment configuration files.

**Hoppin (0.3.0).** One documented precedence (CLI flag > environment variable > environment file > project file > default). `${VAR:-default}` syntax; an undefined variable without a default is an error, not an empty string. `hoppin vars` prints every resolved value and where it came from (secrets masked). Sub-runs get an explicit parameter list, never the parent's whole scope. Migrating Hop variables (0.5.0) maps onto the same model.

## 9. Error handling, logging and observability

- [#7337](https://github.com/apache/hop/issues/7337) pipeline fails to open with a cryptic error when an error hop references a missing transform; [#3451](https://github.com/apache/hop/issues/3451) random `NullPointerException` on Dummy transforms; [#5921](https://github.com/apache/hop/issues/5921) and [#5230](https://github.com/apache/hop/issues/5230) error handling not working in specific transforms.
- [#7242](https://github.com/apache/hop/issues/7242) logging pipeline fails silently; [#5461](https://github.com/apache/hop/issues/5461) missing log entries after manual stop; [#3861](https://github.com/apache/hop/issues/3861) pipelines on Hop Server hang in “Waiting” with little information.
- [#8321](https://github.com/apache/hop/issues/8321) (27 comments, the most-discussed logging issue) lack of logging control by configuration and integration with observability tools; [#6245](https://github.com/apache/hop/issues/6245) highlight ERROR/WARN lines; [#2965](https://github.com/apache/hop/issues/2965) send logs to Graylog.

**Hoppin.** Errors always name the file, sheet, row and column, and the rule that failed (0.1.0). The run result is JSON with a stable schema and the process exit code reflects success, partial failure and failure (0.3.0). No silent failures: if the load history or a webhook can't be written, the run reports it. Structured JSON logs with a per-run level, and OpenTelemetry export (1.0.0).

## 10. GUI and UX

404 title hits; most are specific dialogs. The recurring themes:

- Freezes: [#3655](https://github.com/apache/hop/issues/3655) “GUI freezing a lot” (12 comments); [#3139](https://github.com/apache/hop/issues/3139) Hop freezes a lot when a pipeline has errors; [#4259](https://github.com/apache/hop/issues/4259) a misconfigured Text file output freezes the GUI; [#6456](https://github.com/apache/hop/issues/6456) freeze with fractional scaling.
- Slowness: [#6216](https://github.com/apache/hop/issues/6216) and [#8887](https://github.com/apache/hop/issues/8887) git status runs on the UI thread for the whole repository; [#5952](https://github.com/apache/hop/issues/5952) slow when moving transforms on the canvas.
- Platform UI issues: [#4614](https://github.com/apache/hop/issues/4614) HiDPI icons; [#4619](https://github.com/apache/hop/issues/4619) Wayland; [#3280](https://github.com/apache/hop/issues/3280) popups can't be moved on Linux.
- Dialog consistency: [#8022](https://github.com/apache/hop/issues/8022) dialogs don't detect changes; [#6099](https://github.com/apache/hop/issues/6099) Add/Browse buttons disappeared (2.16).

**Hoppin (0.4.0).** The Web UI runs in the browser, so HiDPI, scaling and Wayland are the browser's job. Nothing slow runs on the UI path: previews, file listings and git status are background jobs with progress and cancel. Validation errors are shown inline instead of blocking. The UI language never changes data formats (see 5).

## 11. Upgrades, regressions and migration

- Regressions between minor releases: [#8084](https://github.com/apache/hop/issues/8084) (2.18 → 2.19 parameters), [#7257](https://github.com/apache/hop/issues/7257) (null booleans), [#7520](https://github.com/apache/hop/issues/7520) (JGit, 2.17 → 2.18.1), [#6524](https://github.com/apache/hop/issues/6524) (REST API key header), [#8216](https://github.com/apache/hop/issues/8216) (decimal metadata, 2.19), [#9091](https://github.com/apache/hop/issues/9091) (new workflows without a Start action), [#5076](https://github.com/apache/hop/issues/5076) (log level changes when migrating older pipelines).
- PDI/Kettle import gaps: [#3814](https://github.com/apache/hop/issues/3814) run configuration not set; [#4501](https://github.com/apache/hop/issues/4501) Simple Mapping parameters lost; [#7003](https://github.com/apache/hop/issues/7003) sequence name not loaded; [#3821](https://github.com/apache/hop/issues/3821) Text file output extension missing; [#8496](https://github.com/apache/hop/issues/8496) HTTP client type casing; [#5237](https://github.com/apache/hop/issues/5237) export/import of project and environment.

**Hoppin.** A golden-file regression suite (inputs → expected Snowflake SQL and output files) from 0.1.0; behaviour changes only in minor releases and always in the CHANGELOG. For Hop migration (0.5.0): test against `.hpl` / `.hwf` samples from several Hop 2.x versions, produce a migration report that lists every unsupported transform, option and parameter mapping, and compare outputs before and after migration.

## 12. Docker, server and deployment

- [#2561](https://github.com/apache/hop/issues/2561) Hop Web image runs as root; [#4852](https://github.com/apache/hop/issues/4852) vulnerabilities in the 2.11 image; [#5212](https://github.com/apache/hop/issues/5212) segmentation fault in netty-tcnative on k8s.
- [#6403](https://github.com/apache/hop/issues/6403) graceful shutdown for Hop Server on Kubernetes; [#4205](https://github.com/apache/hop/issues/4205) long-lived server REST API can't find workflows; [#5362](https://github.com/apache/hop/issues/5362) how to enable the REST API in Docker; [#8045](https://github.com/apache/hop/issues/8045) remote load-balanced execution questions (13 comments).

**Hoppin (1.0.0).** Minimal non-root image built from the single binary, image scanned in CI. SIGTERM finishes or rolls back the current load before exit. Health and readiness endpoints. The scheduled CLI run (0.3.0) needs no long-lived server at all.

## 13. Excel / Apache POI

Covered in detail by [excel-compat.md](excel-compat.md). Examples: [#3221](https://github.com/apache/hop/issues/3221), [#2025](https://github.com/apache/hop/issues/2025), [#7250](https://github.com/apache/hop/issues/7250), [#3670](https://github.com/apache/hop/issues/3670), [#8907](https://github.com/apache/hop/issues/8907), and the [full title search](https://github.com/apache/hop/issues?q=is%3Aissue+in%3Atitle+excel+OR+POI+OR+xlsx).

## Bug check against Hoppin (2026-12-18)

Apache Hop bug reports from 2025-06 to 2026-12 (about 530 issues titled “[Bug]”) were filtered to those about features Hoppin has, and each was reproduced with a small Hoppin pipeline or workflow. Two applied to Hoppin and are fixed; the others already behave correctly.

| Hop issue | Problem in Hop | Hoppin |
|---|---|---|
| [#8071](https://github.com/apache/hop/issues/8071), [#7086](https://github.com/apache/hop/issues/7086) | JSON input: an empty file among several adds an empty row / keeps being read | **Affected** (the run failed: “files read together need the same columns”). Fixed: empty files are skipped |
| [#9041](https://github.com/apache/hop/issues/9041) | YAML input: only the first map of a list; NPE on a missing path or an empty file | List: OK. Missing path: clear error. Empty file: same fix as above |
| [#6111](https://github.com/apache/hop/issues/6111) | Numbers written in scientific notation lose precision | Output: OK (never scientific). Input: **affected**, `cast` to `decimal` rejected `1.5E+05`. Fixed: `cast` and `to_number()` read it exactly |
| [#9912](https://github.com/apache/hop/issues/9912), [#9954](https://github.com/apache/hop/issues/9954), [#5042](https://github.com/apache/hop/issues/5042) | Formula `IF` gives FALSE / 0.0 instead of NULL | OK: `if(c, null, n)` is NULL |
| [#9512](https://github.com/apache/hop/issues/9512), [#9299](https://github.com/apache/hop/issues/9299) | Percentile / standard deviation fail on a group without values | OK: NULL |
| [#9296](https://github.com/apache/hop/issues/9296) | Average with no exact decimal result fails | OK: 10 decimal places |
| [#9259](https://github.com/apache/hop/issues/9259) | Date + amount fails on NULL | OK: NULL |
| [#8593](https://github.com/apache/hop/issues/8593) | Negative numbers can't become integers | OK |
| [#9255](https://github.com/apache/hop/issues/9255), [#9045](https://github.com/apache/hop/issues/9045) | Tabs / non-breaking spaces not trimmed before a timestamp or number | OK |
| [#9301](https://github.com/apache/hop/issues/9301) | `lpad` / `rpad` loop forever with an empty filler | OK: value unchanged |
| [#9676](https://github.com/apache/hop/issues/9676) | `?` inside a literal or comment taken as a parameter marker | OK (`db-query`, also with `execute`) |
| [#4373](https://github.com/apache/hop/issues/4373), [#7990](https://github.com/apache/hop/issues/7990) | JSON input: empty string vs null, `null` read as text | OK: `""` is empty text, `null` is NULL |
| [#9032](https://github.com/apache/hop/issues/9032) | UTF-16 output writes a byte order mark on every write | OK: one BOM |
| [#7316](https://github.com/apache/hop/issues/7316), [#8779](https://github.com/apache/hop/issues/8779) | Header missing with no rows; output folder not created | OK |
| [#9242](https://github.com/apache/hop/issues/9242) | HTTP download empties the target on an error | OK: the old file is kept |
| [#9263](https://github.com/apache/hop/issues/9263), [#8800](https://github.com/apache/hop/issues/8800) | Copy / move files into a folder ignore “replace” and “remove source” | OK (`if-exists`) |
| [#9596](https://github.com/apache/hop/issues/9596), [#7395](https://github.com/apache/hop/issues/7395), [#3740](https://github.com/apache/hop/issues/3740), [#4514](https://github.com/apache/hop/issues/4514) | Group by output duplicated with 2 hops; hangs when one input feeds a group/join/lookup | OK: 300,000 rows through group-by + join + lookup from one input in 2 s |
| [#9528](https://github.com/apache/hop/issues/9528) | Sorted merge ignores descending fields | OK: import keeps `desc` |
| [#9355](https://github.com/apache/hop/issues/9355) | `hop run` exits with 0 when the pipeline fails | OK: 1 on an error, 2 with rejected rows |

### Pentaho Data Integration (Kettle)

The same check on Pentaho's public tracker ([PDI project](https://pentaho-public.atlassian.net/browse/PDI), the 1,500 newest bug reports, 2018–2024): one applied to Hoppin and is fixed.

| PDI issue | Problem in PDI | Hoppin |
|---|---|---|
| [PDI-19460](https://pentaho-public.atlassian.net/browse/PDI-19460), [PDI-19427](https://pentaho-public.atlassian.net/browse/PDI-19427) | Formula: power of a small value or a BigNumber is wrong | **Affected**: `power(0.1, 3)` gave `0.0010000000000000002`. Fixed: exact for whole-number exponents |
| [PDI-18845](https://pentaho-public.atlassian.net/browse/PDI-18845), [PDI-17932](https://pentaho-public.atlassian.net/browse/PDI-17932), [PDI-17931](https://pentaho-public.atlassian.net/browse/PDI-17931) | CR-only line ends; empty row at CR/LF | OK |
| [PDI-19076](https://pentaho-public.atlassian.net/browse/PDI-19076) | Last line without a line break | OK |
| [PDI-18825](https://pentaho-public.atlassian.net/browse/PDI-18825) | Text `nullnull` read as NULL | OK (only empty, `NULL`, `null`, `\N` are NULL) |
| [PDI-18993](https://pentaho-public.atlassian.net/browse/PDI-18993), [PDI-18739](https://pentaho-public.atlassian.net/browse/PDI-18739) | Doubled quotes; a quote inside an unquoted value | OK |
| [PDI-19629](https://pentaho-public.atlassian.net/browse/PDI-19629) | Output doesn't enclose a value holding the separator | OK (`;` and tab) |
| [PDI-19639](https://pentaho-public.atlassian.net/browse/PDI-19639) | Days between dates is never negative | OK: `days_between` is negative when the second date is earlier |
| [PDI-19200](https://pentaho-public.atlassian.net/browse/PDI-19200), [PDI-19263](https://pentaho-public.atlassian.net/browse/PDI-19263) | JSON: large doubles fail | OK: exact digits |
| [PDI-19275](https://pentaho-public.atlassian.net/browse/PDI-19275), [PDI-19016](https://pentaho-public.atlassian.net/browse/PDI-19016) | “Execute for every input row” runs once with zero rows | OK: `run-each` runs nothing |
| [PDI-19456](https://pentaho-public.atlassian.net/browse/PDI-19456), [PDI-19449](https://pentaho-public.atlassian.net/browse/PDI-19449), [PDI-19690](https://pentaho-public.atlassian.net/browse/PDI-19690) | Percentile / stddev / checksum fail on NULL | OK |
| [PDI-19525](https://pentaho-public.atlassian.net/browse/PDI-19525) | Group by on a timestamp key | OK |
| [PDI-18151](https://pentaho-public.atlassian.net/browse/PDI-18151) | Columns whose names differ only in case | OK: kept as written |

## What this changes in the roadmap

Concrete items were added to [ROADMAP.md](../ROADMAP.md) under 0.1.0, 0.2.0, 0.3.0, 0.4.0, 0.5.0 and 1.0.0, each marked “(Hop pain point)”. The largest shifts:

1. **Locale and null behaviour are 0.1.0 work**, not polish: they cause silent data corruption in Hop.
2. **Every component honours the encoding setting**, tested per component, because that is where Hop fails CJK users.
3. **Variables get one precedence rule and an explain command** in 0.3.0, because it is Hop's second-largest category.
4. **Regression tests on outputs from 0.1.0**, because minor-version regressions are a recurring Hop complaint.
