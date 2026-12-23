# Hoppin 0.8.11 with and without profile-guided optimization, 2026-12-23

From the release after 0.8.11, the Windows ZIP, the container image and the
Python wheels (except Intel macOS) are built with profile-guided optimization
(PGO). This run compares the plain build with the PGO build of the same code.
The outputs are byte-identical for every task that writes a file.

| Task | Rows | Plain | PGO | Plain / PGO | Range, plain | Range, PGO | Peak memory (PGO) |
|---|---:|---:|---:|---:|---:|---:|---:|
| inspect, UTF-8 | 1,000,000 | 0.60 s | 0.59 s | 1.02× | 0.54–0.64 s | 0.58–0.65 s | 13 MiB |
| inspect, CP932 | 1,000,000 | 0.59 s | 0.56 s | 1.06× | 0.49–0.63 s | 0.47–0.61 s | 14 MiB |
| convert, UTF-8 → UTF-8 | 1,000,000 | 0.43 s | 0.40 s | 1.10× | 0.35–0.48 s | 0.36–0.46 s | 12 MiB |
| convert, CP932 → UTF-8 | 1,000,000 | 0.38 s | 0.32 s | 1.17× | 0.30–0.52 s | 0.24–0.45 s | 13 MiB |
| convert, UTF-8 → CP932 | 1,000,000 | 0.63 s | 0.62 s | 1.01× | 0.57–0.95 s | 0.53–0.87 s | 12 MiB |
| convert, .xlsx → CSV | 300,000 | 1.28 s | 1.04 s | 1.22× | 1.05–1.65 s | 0.70–1.17 s | 12 MiB |
| pipeline: sort by store, item (64 different keys) | 1,000,000 | 2.64 s | 2.19 s | 1.21× | 2.22–4.09 s | 1.82–3.27 s | 305 MiB |
| pipeline: sort by store, slip number (all different) | 1,000,000 | 2.30 s | 2.24 s | 1.03× | 2.17–2.80 s | 1.99–2.66 s | 304 MiB |
| pipeline: group by two columns | 1,000,000 | 1.02 s | 0.79 s | 1.29× | 0.71–1.32 s | 0.57–0.97 s | 13 MiB |
| pipeline: filter and calculate | 1,000,000 | 2.82 s | 1.73 s | 1.64× | 1.79–3.08 s | 1.45–2.10 s | 13 MiB |

- Plain: tag `v0.8.11`
- PGO: main at `cda624d`, whose program code is that of 0.8.11, built with
  `scripts/pgo_build.py` of #413
- Machine: Linux cloud VM, 4 CPUs; Rust 1.97.0
- Method: `compare_builds.py`, one warm-up and seven runs per build and task
  in alternating order, medians including start-up

All samples are in [the JSON record](pgo-0.8.11-2026-12-23.json).

## What it shows

- The median is lower with PGO in every task: 1.6× faster for filter and
  calculate, 1.2–1.3× for group-by, reading `.xlsx` and sorting few different
  keys, 1.0–1.2× for the rest.
- The VM was busy during this run and the ranges of the two builds overlap in
  every task, so the size of each gain is uncertain.

## Limits

The VM was slower than in the [other record of the day](builds-0.8.11-2026-12-23.md),
so the times of the two cannot be compared. `cargo install` makes a plain
build and does not get this gain.
