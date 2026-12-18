# Apache Hop compatibility report

English | [Japanese](hop-compat-report.ja.md)

How much of a real Hop code base Hoppin can take over today, measured on the pipelines and workflows that ship with Apache Hop 2.20 (`integration-tests` in the source release). These files exercise nearly every Hop plugin, including many Hoppin does not plan to support (Neo4j, Beam, Spark, LDAP), so they are a harsh test. Your own project will usually score higher.

Measured on 2026-12-18 for 0.7.3 (up to PR #175).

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

Hop's own unit tests compare a pipeline's rows with golden data sets; `hoppin hop import` converts them and `hoppin test` runs them ([Pipeline tests](tests.md)). On the `transforms` project of the integration tests, 182 of 184 unit tests import and the pipelines of 86 of them import today (61 in 0.7.2): **67 of those 86 tests pass** (77 %), compared by type (`typed`: NULL is not empty text, numbers and dates by value, text exactly; a number column with a format such as `0.00` is rounded to its decimals first, as Hop writes it). The 0.7.2 set still passes 58 of 61; the 25 tests that became runnable add most of the failures:

| Test | Difference |
| --- | --- |
| 0021, 0029, 0094, 0108, 0118, 0123 | read a file another pipeline writes first; they pass when that pipeline runs before them |
| 0006 (2 tests) | the average of integers keeps its decimals; Hop truncates it to an integer (kept on purpose) |
| 0015-checksum-append | the checksum is added after other appended columns |
| 0042 | a floating-point result differs in the last digits |
| 0043-checksum | binary checksums and NULL values in the golden data |
| 0074 (2 tests) | a mask compared on metadata only; a test names a step the pipeline does not have |
| 0077-merge-rows | the order of merged rows |
| 0084-string-to-timestamp-6306 | Hop's error descriptions and codes in the error rows |
| 0087 | a field replaced by JavaScript |
| YAML input (2 tests) | Hop turns a list into rows; a `\|` block at the end of the file keeps its last newline |
| 0116-vector-lazy-conversion | vectors are written `[1,2,3]`, Hop writes `[1.0,2.0,3.0]` |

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
