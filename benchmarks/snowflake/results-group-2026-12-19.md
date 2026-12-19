# Snowflake aggregate pushdown: 2026-12-19

On the dedicated test account and `HOPPIN_TEST_WH` adaptive warehouse, we
compared the aggregate pushdown with the ordinary Hoppin executor. Both used
the same generated 1,000,000-row source, group key, four aggregates and output
schema. The input included NULLs and Japanese text, with 100 output groups.
Each run checked the execution path and read/write counts; after every pair,
bidirectional `MINUS` found no differing output rows. One warmup per path was
excluded; seven measured pairs alternated execution order.

| Path | Median | Range |
| --- | ---: | ---: |
| Ordinary Hoppin executor | 2.77 s | 2.63–3.44 s |
| Snowflake aggregate pushdown | 5.46 s | 5.08–5.75 s |

In this workload pushdown was approximately 97% slower by median, so this
measurement does not support a speedup. The timing includes Hoppin process
startup and execution, but excludes setup, destination clearing, verification
and cleanup. This is an internal comparison, not a comparison with Apache Hop
or Pentaho. It does not measure memory, CPU, credits, cold starts, other data
sizes or workloads. The timings include the pushdown path's intermediate
materialization and SQL calls; their individual contribution was not measured.

The test host was an Apple M4 running macOS 27.2.1. The release binary was
built from commit `65047977619501b2a491312c982bfddde6b1ce4f` using thin LTO
and 16 codegen units; its SHA-256 is recorded in the raw result. The benchmark
script was subsequently strengthened to query and verify the generated group
count rather than assume 100 groups; it otherwise uses the same workload and
checks. Cleanup of the dedicated test tables completed without errors.

[Raw results](results-group-1m-2026-12-19.json) ·
[Reproduction instructions](README.md#aggregate-pushdown-versus-the-ordinary-executor)
