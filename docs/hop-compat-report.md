# Apache Hop compatibility report

English | [Japanese](hop-compat-report.ja.md)

How much of a real Hop code base Hoppin can take over today, measured on the pipelines and workflows that ship with Apache Hop 2.20 (`integration-tests` in the source release). These files exercise nearly every Hop plugin, including many Hoppin does not plan to support (Neo4j, Beam, Spark, LDAP), so they are a harsh test. Your own project will usually score higher.

Measured on 2026-12-18 for 0.7.3 (up to PR #175).

## Latest measurement

Measured on 2026-12-30 with the development version after 0.8.36 (commit `f760cba5`), on Apache Hop's `2.20.0-rc1` tag (`f7b464d`).

| Status | Pipelines | Workflows | Total |
| --- | ---: | ---: | ---: |
| Ready | 330 | 481 | 811 |
| Ready with warnings | 810 | 159 | 969 |
| Partial | 179 | 216 | 395 |
| Planned | 0 | 0 | 0 |
| Unsupported | 251 | 95 | 346 |

**<!-- hop-import-rate -->70.6 %<!-- /hop-import-rate -->** of files import (1,780 of 2,521), and 32.2 % (811) import without warnings. 91.2 % of transform uses (5,606 of 6,144) have an equivalent. This counts import analysis only; how outputs are compared with Hop's is described in [Differential checks](hop-differential.md). Approximate conversions that could give different results are not counted. The sections below are earlier measurements.

## Run comparison of Hop's samples

On 2027-01-01, 83 sample pipelines of the Apache Hop 2.20.0 client that import, use no outside service or script and have one end got a Text File Output there, and ran in Hop and in Hoppin. Outputs matched for 40 at first and for 44 after the differences found were fixed. The rest include pipelines that write random values, UUIDs or the current time, ones that cannot be compared (such as two outputs) and ones Hop fails on. Known differences: how a Timestamp without a format is written (Hop writes `2023/02/05 11:10:34.456456000`), the value Get data from XML returns for an element with children (Hop returns the XML text), and the row order of Memory group by.

## Public projects on GitHub

The measure closest to a real migration: Hop projects that people have published. On 2026-12-31, 110 public repositories found by searching GitHub for `.hpl` / `.hwf` files were measured (course work as well as working projects). Copies of Apache Hop's own tests and samples, and files that appear twice, are left out. Of the 1,850 files that remain, 1,222 (66.1 %) import, 197 of them without warnings. Of the 94 projects with three or more files, 35 import completely and 50 import at least 80 %. `scripts/hop_public_projects.py` repeats this measurement on any folder of projects, groups the reasons and ranks what to support next. The "Public Hop projects" workflow repeats it every week on the pinned list in `scripts/hop_public_projects.txt`.

A file can be blocked for several reasons. The most common group is a setting of a supported transform that Hoppin does not have, followed by transforms Hoppin lacks, scripts to rewrite, files that are already incomplete in Hop, and what Hoppin does not plan to support (SSH, Git, engine internals).

### Running the pipelines

Import analysis does not show that the output is right, so pipelines from these projects were also run. Only pipelines that read files kept in their repository (or generated rows) and use ordinary transforms were eligible. Each was run with Apache Hop 2.20 and with Hoppin on copies of the same data, after pointing the file paths at those copies and replacing database outputs with text file outputs.

| Result | Pipelines |
| --- | ---: |
| Identical output | 12 |
| Identical except Hop's right-padding of text columns | 8 |
| Different text | 2 |
| Hoppin stops with an error | 3 |
| Hop could not run it here (not compared) | 4 |

The 20 matching ones include pipelines from eleven repositories, from a few rows to 11,000 lines. The first run matched 14; CSV rows with more fields than declared, the text form of numbers and dates, and numeric Excel cells read as strings were then fixed. The first run also found an Excel input that silently read one sheet instead of all, which is fixed too.

What still differs:

- A byte order mark that Hop keeps in a header name (two pipelines). One of them also writes a date that only passes through other transforms with the zero padding of its format (`03/15/2022` for `3/15/2022`).
- A date format with a time zone (`XXX`) in two pipelines. The import warns that the mask is not applied, and the run rejects the rows.
- A field name written in another letter case, which Hop accepts and Hoppin reports as a missing column.

## Hop's sample project

A second corpus, closer to what a user writes: the sample pipelines and workflows that Apache Hop's plugins ship (438 files, `samples/` folders of the same tag). On 2026-12-30, 166 of them (37.9 %) import, all with warnings. The largest single blocker is the samples' own H2 database connection, which Hoppin cannot open (at least 30 files); after that come plugins Hoppin does not support (Redis, SSH, AI, web-service checks and others). These are Hop's examples, not a customer's project; no real user project has been measured.

## v0.8.3 baseline for Phase 9

Measured with the published PyPI package `hoppin==0.8.3` and Apache Hop's `2.20.0-rc1` tag at commit `f7b464dbf123de6832f79dc0e53a0673066c9d51`. The source release should be compared separately before treating this checkout as the same corpus.

| Status | Pipelines | Workflows | Total |
| --- | ---: | ---: | ---: |
| Ready | 296 | 283 | 579 |
| Ready with warnings | 338 | 137 | 475 |
| Partial | 186 | 377 | 563 |
| Planned | 0 | 0 | 0 |
| Unsupported | 750 | 154 | 904 |

Of 2,521 parsed files, 1,054 (41.8%) import with or without warnings and 579 (23.0%) import without warnings. One intentionally broken file, `lint/run-linter/findings/broken.hpl`, could not be parsed and is excluded from the denominator. The analysis reports 4,958 equivalent transform uses out of 6,144 (80.7%). The Python blocker report counts 340 files with a non-importable child, including cases that also have other blockers. These figures describe import analysis. The output comparison figures below remain from the earlier measurement.

## Summary

| | Hop 2.20 integration tests | Without plugins Hoppin does not plan to support |
| --- | --- | --- |
| Transforms with a Hoppin equivalent (uses) | **80.6 %** (4,953 of 6,144) | **93.8 %** (4,953 of 5,278) |
| Workflow actions with a Hoppin equivalent (uses) | **91.3 %** (3,737 of 4,091) | **96.9 %** (3,737 of 3,858) |
| Transform types / action types covered | 92 of 249 / 30 of 81 | |

“Uses” counts every transform or action in every file, so a type that appears in 300 files counts 300 times. Plugins Hoppin does not plan to support account for 882 transform uses (Neo4j alone for 449) and 233 action uses.

## Files

`hoppin hop analyze` tries to import every file and sorts it:

| Status | Meaning | Pipelines (1,570) | Workflows (951) |
| --- | --- | --- | --- |
| Ready | imports and runs as it is | 281 | 274 |
| Ready with warnings | imports; some settings differ (each is listed) | 324 | 130 |
| Partial | every type is supported, but a setting in it is not yet | 214 | 393 |
| Planned | uses a type on the roadmap | 0 | 0 |
| Unsupported | uses a type Hoppin does not plan to support, or must be rewritten | 751 | 154 |

Since 0.7.0 releases roadmap Phase 7, types that were planned for it now count as partial. Most “unsupported” pipelines use Neo4j, Beam, metadata injection or JavaScript.

Files that import (ready, with or without warnings): **40.0 %** (1,009 of 2,521), up from 35.0 % in 0.7.0; this meets the 0.7.3 goal of 40 %. Files that import without any warning: **22.0 %** (555 of 2,521), up from 13.8 % in 0.7.0 (goal 20 %).

### Why files are partial

Files whose only remaining problem is the one listed:

| Cause | Files |
| --- | --- |
| Workflows whose only problem is a child pipeline that uses an unsupported type | 251 |
| Mask fields, Enhanced JSON output | 6 each |
| Combination lookup, SQL file output, SFTP put, File exists, Process files | 4 each |
| Text file output split into several files, Dimension lookup without update, Files from result, XML input stream, Add XML, SQL Server bulk loader | 3 each |

Smaller causes: Calculator's variable substitution, Simple evaluation of a previous result's field, a workflow pipeline run once per result row, Data validator checks against a list from another transform, Zip files.

## Output checks

Hop's own unit tests compare a pipeline's rows with golden data sets; `hoppin hop import` converts them and `hoppin test` runs them ([Pipeline tests](tests.md)). On the `transforms` project of the integration tests, 182 of 184 unit tests import and the pipelines of 86 of them import today (61 in 0.7.2): **78 of those 86 tests pass** (91 %; 67 in 0.7.3), compared by type (`typed`: NULL is not empty text, numbers and dates by value, text exactly; a number column with a format such as `0.00` is rounded to its decimals first, as Hop writes it; an empty field of a text column is NULL or empty text, as Hop writes both). Tests that read a file another pipeline writes run after that pipeline, as in Hop's project (the `main-*` workflows run first). The 8 that still differ:

| Test | Difference |
| --- | --- |
| 0006-groupby-basics | the sample standard deviation of one row is NULL; Hop gives NaN (kept on purpose) |
| 0021 | the file comes from a Beam pipeline, which does not import |
| 0042 | a Formula result as an integer is rounded differently, and NULL counts as 0 in Hop |
| 0084-string-to-timestamp-6306 | Hop's error descriptions and codes in the error rows |
| 0088-yaml-input-validate | Hop turns a list into rows |
| 0094 | the file comes from XML Output, which does not import yet |
| 0118, 0123 | the file comes from Text file output with boolean and inherited number formats, which are not carried over |

This is the number the roadmap's "output match" goal tracks.

## Largest gaps

| Type | Uses | Plan |
| --- | --- | --- |
| Neo4j transforms and actions | 599 | not planned |
| JavaScript (ScriptValueMod, EVAL) | 134 | scripts made of plain assignments are translated to `calc` (about half of the samples); others are rewritten with `calc` / `filter` expressions |
| Metadata injection | 70 | rewrite (Hoppin definitions are plain TOML, generate them instead) |

## Reproduce

```sh
# Apache Hop source release (apache-hop-2.20.0-src) or a git checkout
hoppin hop analyze --json apache-hop-2.20.0/integration-tests > report.json
hoppin hop analyze apache-hop-2.20.0/integration-tests        # readable summary
```

Run the same command on your own project folder to see what it takes to move it, file by file. `hoppin hop import` then writes a Hoppin definition next to each file and lists every setting that is not carried over; `hoppin hop compare` runs the pipeline in Hop and in Hoppin and compares the outputs.

## History

| Date | Build | Transforms | Actions |
| --- | --- | --- | --- |
| 2026-12-16 | Phase 0 (`hop analyze` released) | 32.9 % | |
| 2026-12-17 | 0.6.0 / 0.6.1 | 44.3 % | |
| 2026-12-17 | main after 0.6.1 (Phase 7: data grid, abort, log, file list, variables, REST, workflow checks, shell, synchronize after merge) | 73.4 % | 82.1 % |
| 2026-12-17 | main (Phase 7: JavaScript to `calc`, Get data from XML, Pipeline / Workflow executor) | 76.2 % | 82.1 % |
| 2026-12-17 | main (Phase 7: pipeline unit tests, `run-tests`) | 76.2 % | 90.8 % |
| 2026-12-17 | main (Phase 7: several files as one input, SQL from a file, Concat fields, Coalesce) | 76.5 % | 90.8 % |
| 2026-12-18 | 0.6.3 (JSON from a field, HTTP client / post, Set variables, typed test comparison) | 77.1 % | 90.8 % |
| 2026-12-18 | 0.7.0 (Rows to / from result, Formula, cross join, Advanced XML output, checksums, properties input, file contents; 35.0 % of files import) | 78.8 % | 90.8 % |
| 2026-12-18 | 0.7.3 (Kafka, YAML input, SQL per row and row counts, median / percentile / standard deviation, Simple mapping, JSON normalize; 40.0 % of files import, 22.0 % without warnings) | 80.6 % | 91.3 % |
