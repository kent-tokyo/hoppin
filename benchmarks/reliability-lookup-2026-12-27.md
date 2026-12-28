# Advanced lookup acceptance baseline — 2026-12-27 UTC

[Japanese](reliability-lookup-2026-12-27.ja.md) · [Raw measurements](reliability-lookup-2026-12-27.json) · [Harness](reliability_lookup.py)

CPU: Apple M4; 10 logical CPUs; 16 GiB RAM.
OS: macOS-27.2.1-arm64-arm-64bit-Mach-O. Compiler: rustc 1.100.0 (0ef1bc386 2026-11-09).
Source: `6a047560cd932df2be855d68e2f53522635aa7a4`.
Binary SHA-256: `fa79073415df5d5cbff8cff98f7887134c628b9f2967f37eec0eafa6d3d9519f`.
UTC: 2026-12-27T15:01:56.323106+00:00 – 2026-12-27T15:04:44.685593+00:00.

## Workload and method

1,000,000 main rows; 100,000 distinct master keys with two records each
(200,000 reference rows). Fixed CSV generation preserves leading zeros. The
temporal case alternates the final nanosecond before an exclusive end and its
exact boundary. Normal cases include status, count and matched-key metadata.
The master-index estimate budget is 512 MiB; early-main buffering is 8 MiB and
can spill. These settings do not cap total process RSS.

Each case runs three fresh release CLI processes. The table uses median wall
time and the maximum process high-water RSS of the three runs. Main rows/sec
includes startup, reference reading/indexing, ETL, staged CSV writing and commit;
input generation and full output verification are excluded. Filesystem caches
are warm and are not flushed; the first measured run is retained. Executable
startup is warmed once with `--version`. Other builds/tests from this task were
stopped; normal desktop services were not disabled. Release profile: thin LTO,
one codegen unit, stripped output. No comparison with Hop or earlier releases
is implied.

## Measured results

| Mode | Median seconds | Main rows/sec | Max peak RSS (MiB) | Written rows/run |
|---|---:|---:|---:|---:|
| first | 0.829 | 1,206,707 | 101.5 | 1,000,000 |
| last | 0.808 | 1,237,212 | 99.5 | 1,000,000 |
| all | 1.069 | 935,398 | 128.7 | 2,000,000 |
| error | 0.136 | — | — | 0 |
| count | 0.725 | 1,379,361 | 95.7 | 1,000,000 |
| collect | 0.932 | 1,073,426 | 126.0 | 1,000,000 |
| priority | 0.999 | 1,000,595 | 127.1 | 1,000,000 |
| unique-only | 1.684 | 593,866 | 93.8 | 1,000,000 |
| temporal | 1.194 | 837,317 | 149.4 | 1,000,000 |

All 27,000,000 output rows across 24 successful runs matched an independent
formula for row order, exact payloads (including leading zeros), projection,
match status/count/key and temporal boundaries. Output hashes also matched
between repetitions. Three duplicate-error runs exited with an error and
preserved the pre-existing output; their main-row throughput and RSS are not
reported because they stop early. `all` writes twice as many rows, `count`
omits value projection, and `unique-only` emits NULL values for ambiguous keys,
so the modes perform different work and should not be ranked by this table.

## Reproduce

```sh
CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 cargo build --release -p hoppin --locked
python3 benchmarks/reliability_lookup.py --binary target/release/hoppin \
  --rows 1000000 --keys 100000 --runs 3 \
  --source-revision 6a047560cd932df2be855d68e2f53522635aa7a4 \
  --output /tmp/reliability-lookup.json
```

The JSON records every run, input/definition/output and binary hashes,
cardinality, hardware and UTC timestamps. `--source-revision` is caller-supplied;
use the revision of the binary you build. The script rejects changed binaries,
missing/extra/changed output rows, differing repetitions and report/CSV count
mismatches. Use smaller `--rows`/`--keys` values for a smoke run. The peak-RSS
collector supports macOS and Linux.

This is a fixed workload baseline, not a throughput guarantee, maximum-scale
claim, skew/fan-out stress limit or live Snowflake acceptance. Connector types,
row width, master cardinality, storage and contention change the result.
