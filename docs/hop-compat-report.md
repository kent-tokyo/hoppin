# Apache Hop compatibility report

English | [Japanese](hop-compat-report.ja.md)

How much of a real Hop code base Hoppin can take over today, measured on the pipelines and workflows that ship with Apache Hop 2.20 (`integration-tests` in the source release). These files exercise nearly every Hop plugin, including many Hoppin does not plan to support (Neo4j, Beam, Spark, LDAP), so they are a harsh test. Your own project will usually score higher.

Measured on 2026-12-18 for 0.7.0 (up to PR #160).

## Summary

| | Hop 2.20 integration tests | Without plugins Hoppin does not plan to support |
| --- | --- | --- |
| Transforms with a Hoppin equivalent (uses) | **78.8 %** (4,843 of 6,144) | **92.0 %** (4,843 of 5,262) |
| Workflow actions with a Hoppin equivalent (uses) | **90.8 %** (3,714 of 4,091) | **96.3 %** (3,714 of 3,858) |
| Transform types / action types covered | 77 of 249 / 26 of 81 | |

“Uses” counts every transform or action in every file, so a type that appears in 300 files counts 300 times. Plugins Hoppin does not plan to support account for 882 transform uses (Neo4j alone for 449) and 233 action uses.

## Files

`hoppin hop analyze` tries to import every file and sorts it:

| Status | Meaning | Pipelines (1,570) | Workflows (951) |
| --- | --- | --- | --- |
| Ready | imports and runs as it is | 201 | 146 |
| Ready with warnings | imports; some settings differ (each is listed) | 315 | 221 |
| Partial | every type is supported, but a setting in it is not yet | 293 | 425 |
| Planned | uses a type on the roadmap | 0 | 0 |
| Unsupported | uses a type Hoppin does not plan to support, or must be rewritten | 761 | 159 |

Since 0.7.0 releases roadmap Phase 7, types that were planned for it now count as partial. Most “unsupported” pipelines use Neo4j, Beam, metadata injection or JavaScript.

Files that import (ready, with or without warnings): **35.0 %** (883 of 2,521), up from 17.4 % after 0.6.1 and 30.2 % in 0.6.3. This meets the 0.7.0 goal of 35 %.

### Why files are partial

Files whose only remaining problem is the one listed:

| Cause | Files |
| --- | --- |
| Workflows whose only problem is a child pipeline that uses an unsupported type | 252 |
| Pipeline executor taking the file name from a field | 10 |
| Data grid with the Vector type | 8 |
| Kafka consumer / producer | 7 + 6 |
| Database join, Execute SQL script, Mask fields, Enhanced JSON output, Table input with `?` values from another transform | 6 each |
| Simple mapping, JSON input from a field or a URL, JSON normalize, YAML input | 5 each |

Smaller causes: Repeat fields, Combination lookup, SQL file output, SFTP put, Process files, File exists.

## Output checks

Hop's own unit tests compare a pipeline's rows with golden data sets; `hoppin hop import` converts them and `hoppin test` runs them ([Pipeline tests](tests.md)). On the `transforms` project of the integration tests, 182 of 184 unit tests import, the pipelines of 61 of them import today, and **51 of those 61 tests pass** (84 %), compared by type (`typed`: NULL is not empty text, numbers and dates by value, text exactly; a number column with a format such as `0.00` is rounded to its decimals first, as Hop writes it). The 10 that fail:

| Test | Difference |
| --- | --- |
| 0006-groupby-ignore-aggregate | A number turned into text is `60`, Hop writes `60.0` |
| 0019-split-field-to-rows-enclosure | Split field to rows ignores the enclosure |
| 0026-replace-in-string, 0026-replace-in-string-with-backslash | Regular expression and backslash cases of Replace in string |
| 0042-formula-logical | `AND` / `OR` on numbers |
| 0043-checksum | Binary checksums and NULL values in the golden data |
| 0077-merge-rows-diff, 0077-merge-rows-passthrough | Merge rows' difference fields and passed-through columns are named differently |
| 0084-string-to-timestamp-6306 | Hop's error descriptions and codes in the error rows |
| 0116-vector-lazy-conversion | Vectors are written `[1,2,3]`, Hop writes `[1.0,2.0,3.0]` |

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
