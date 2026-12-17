# Apache Hop compatibility report

English | [Japanese](hop-compat-report.ja.md)

How much of a real Hop code base Hoppin can take over today, measured on the pipelines and workflows that ship with Apache Hop 2.20 (`integration-tests` in the source release). These files exercise nearly every Hop plugin, including many Hoppin does not plan to support (Neo4j, Beam, Spark, LDAP), so they are a harsh test. Your own project will usually score higher.

Measured on 2026-12-17 with the `main` branch after 0.6.1 (Phase 7 in progress).

## Summary

| | Hop 2.20 integration tests | Without plugins Hoppin does not plan to support |
| --- | --- | --- |
| Transforms with a Hoppin equivalent (uses) | **75.0 %** (4,609 of 6,144) | **87.6 %** (4,609 of 5,262) |
| Workflow actions with a Hoppin equivalent (uses) | **82.1 %** (3,357 of 4,091) | **87.0 %** (3,357 of 3,858) |
| Transform types / action types covered | 61 of 249 / 25 of 81 | |

“Uses” counts every transform or action in every file, so a type that appears in 300 files counts 300 times. Plugins Hoppin does not plan to support account for 882 transform uses (Neo4j alone for 449) and 233 action uses.

## Files

`hoppin hop analyze` tries to import every file and sorts it:

| Status | Meaning | Pipelines (1,570) | Workflows (951) |
| --- | --- | --- | --- |
| Ready | imports and runs as it is | 121 | 21 |
| Ready with warnings | imports; some settings differ (each is listed) | 193 | 123 |
| Partial | every type is supported, but a setting in it is not yet | 488 | 338 |
| Planned | uses a type on the roadmap | 7 | 310 |
| Unsupported | uses a type Hoppin does not plan to support, or must be rewritten | 761 | 159 |

Most “planned” workflows only wait on `RunPipelineTests` (Hop's unit tests, 357 uses, roadmap Phase 6). Most “unsupported” pipelines use Neo4j, Beam, metadata injection or JavaScript.

## Largest gaps

| Type | Uses | Plan |
| --- | --- | --- |
| RunPipelineTests (action) | 357 | Phase 6: run Hop unit tests against data sets |
| Neo4j transforms and actions | 599 | not planned |
| JavaScript (ScriptValueMod, EVAL) | 134 | scripts made of plain assignments are translated to `calc` (about half of the samples); others are rewritten with `calc` / `filter` expressions |
| Metadata injection | 70 | rewrite (Hoppin definitions are plain TOML, generate them instead) |
| Pipeline / Workflow executor | 72 | planned |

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
| 2026-12-17 | main (Phase 7: JavaScript to `calc`, Get data from XML) | 75.0 % | 82.1 % |
