# Hop 0.8.7 dependency baseline

This analysis supports the Phase 2 migration work. Counts are reachable blocked ancestors, not predicted successful imports. A file can depend on multiple candidates and appear in multiple groups.

- Hoppin analysis revision: `0a3588d813ded9e059b815b9fe5ae36834f38a47`.
- Hop integration-tests corpus revision: `f7b464dbf123de6832f79dc0e53a0673066c9d51`.
- Input: existing `hoppin hop analyze --json` report, SHA-256 `0f4eade4d8e396fc2db22aa024fb9d8f56480ffef11a37aad3230971917f6a55`.
- 2,521 parsed files, one unreadable file, 558 dependency candidates, no graph edges to files outside this report.
- 424 unique blocked ancestors are reachable in this graph. This includes partial and unsupported files with additional blockers, so it is not directly comparable to the 339 files reported with the missing-dependency diagnostic.

| Candidate directory | Unique reachable blocked ancestors |
| --- | ---: |
| `neo4j-bolt` | 40 |
| `mdi` | 38 |
| `neo4j` | 38 |
| `falkordb` | 36 |
| `memgraph` | 36 |
| `transforms` | 33 |
| `age` | 27 |
| `database` | 19 |
| `mongo` | 15 |
| `beam_directrunner` | 13 |
| `spark-native` | 10 |
| `gremlin` | 9 |
| `xml` | 9 |
| `duckdb` | 7 |
| `gcp` | 7 |

The first four ranked candidates are Neo4j Bolt cleanup pipelines. Each reaches 39 ancestors, with overlapping ancestor sets. They require separate unsupported operations, so their counts cannot be added. The `mdi` group reaches 38 unique ancestors across its candidates and contains metadata injection cases. Other missing transformations and parent blockers still need independent review.

Reproduce from a report generated with the pinned Hoppin revision and corpus. Compare the report hash and unreadable list before comparing results.

```sh
python3 scripts/hop_dependency_impact.py hop-report.json --output impact.json --markdown impact.md
```

The graph covers resolved dependencies represented in the report. It does not prove runtime equivalence, account for every variable-dependent reference, or guarantee an import after fixing a candidate. Re-run the complete fixed corpus after each implementation and measure actual unique status changes.
