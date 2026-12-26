# Hoppin 0.8.11 and 0.8.17, plain and PGO builds, 2026-12-26

Release builds on a Linux cloud VM, 4 CPUs (Xeon 2.80 GHz), 16 GB: one warm-up and seven runs
per build and task in alternating order, medians including start-up. PGO is the
profile-guided build of `scripts/pgo_build.py`, used for the Windows ZIP, the
container image and most Python wheels.

| Task | Rows | 0.8.11 | 0.8.17 | 0.8.17 PGO | 0.8.11 / PGO | Peak memory (PGO) |
|---|---:|---:|---:|---:|---:|---:|
| inspect, UTF-8 | 1,000,000 | 0.30 s | 0.31 s | 0.31 s | 0.98× | 14 MiB |
| inspect, CP932 | 1,000,000 | 0.37 s | 0.31 s | 0.36 s | 1.05× | 14 MiB |
| convert, UTF-8 → UTF-8 | 1,000,000 | 0.29 s | 0.27 s | 0.24 s | 1.18× | 12 MiB |
| convert, CP932 → UTF-8 | 1,000,000 | 0.29 s | 0.27 s | 0.24 s | 1.18× | 13 MiB |
| convert, UTF-8 → CP932 | 1,000,000 | 0.55 s | 0.52 s | 0.47 s | 1.17× | 13 MiB |
| convert, .xlsx → CSV | 300,000 | 1.09 s | 0.74 s | 0.67 s | 1.63× | 13 MiB |
| convert, CSV → .xlsx | 300,000 | 0.34 s | 0.35 s | 0.31 s | 1.11× | 17 MiB |
| pipeline: SQLite → CSV | 1,000,000 | 1.26 s | 0.91 s | 0.90 s | 1.40× | 18 MiB |
| pipeline: sort, few different keys | 1,000,000 | 2.09 s | 1.67 s | 1.59 s | 1.32× | 303 MiB |
| pipeline: sort, all keys different | 1,000,000 | 1.94 s | 1.44 s | 1.37 s | 1.41× | 321 MiB |
| pipeline: group by two columns | 1,000,000 | 0.75 s | 0.55 s | 0.42 s | 1.80× | 13 MiB |
| pipeline: filter and calculate | 1,000,000 | 1.80 s | 1.16 s | 0.97 s | 1.86× | 16 MiB |

All samples are in [the JSON record](builds-0.8.17-2026-12-26.json).

## What it shows

- Pipelines and `.xlsx` reading are 1.3–1.9× faster than in 0.8.11 with PGO.
- `inspect` did not change measurably.
- These pipelines are written for Hoppin. Imported Hop pipelines with typed
  fields do more work since 0.8.17; see the
  [Hop comparison](hop-2026-12-26.md).

The [limits](builds-2026-12-22.md#limits) are those of the first record of
this kind.
