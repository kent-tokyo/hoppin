# Hoppin 0.8.10 and 0.8.11, 2026-12-23

Plain release builds of the tags `v0.8.10` and `v0.8.11` on a Linux cloud VM
(4 CPUs, Xeon 2.30 GHz, 16 GB): one warm-up and seven runs per build and task
in alternating order, medians including start-up. The outputs of both builds
are byte-identical for every task that writes a file.

| Task | Rows | 0.8.10 | 0.8.11 | 0.8.10 / 0.8.11 | Range, 0.8.10 | Range, 0.8.11 | Peak memory (0.8.11) |
|---|---:|---:|---:|---:|---:|---:|---:|
| inspect, UTF-8 | 1,000,000 | 0.23 s | 0.30 s | 0.78× | 0.22–0.32 s | 0.25–0.35 s | 14 MiB |
| inspect, CP932 | 1,000,000 | 0.22 s | 0.27 s | 0.83× | 0.22–0.25 s | 0.24–0.33 s | 14 MiB |
| convert, UTF-8 → UTF-8 | 1,000,000 | 0.23 s | 0.20 s | 1.13× | 0.21–0.31 s | 0.19–0.25 s | 13 MiB |
| convert, CP932 → UTF-8 | 1,000,000 | 0.30 s | 0.28 s | 1.09× | 0.23–0.35 s | 0.20–0.30 s | 14 MiB |
| convert, UTF-8 → CP932 | 1,000,000 | 1.44 s | 0.44 s | 3.26× | 1.40–1.48 s | 0.42–0.47 s | 14 MiB |
| convert, .xlsx → CSV | 300,000 | 0.64 s | 0.64 s | 1.00× | 0.63–0.64 s | 0.63–0.64 s | 15 MiB |
| convert, CSV → .xlsx | 300,000 | 0.35 s | 0.25 s | 1.39× | 0.34–0.35 s | 0.25–0.28 s | 17 MiB |
| pipeline: SQLite → CSV | 1,000,000 | 1.09 s | 1.09 s | 1.00× | 1.06–1.12 s | 1.08–1.12 s | 19 MiB |
| pipeline: sort by store, item (64 different keys) | 1,000,000 | 2.32 s | 1.74 s | 1.33× | 2.25–2.37 s | 1.69–1.77 s | 296 MiB |
| pipeline: sort by store, slip number (all different) | 1,000,000 | 2.29 s | 1.61 s | 1.43× | 2.18–2.32 s | 1.54–1.71 s | 306 MiB |
| pipeline: group by two columns | 1,000,000 | 0.68 s | 0.54 s | 1.27× | 0.68–0.72 s | 0.52–0.57 s | 15 MiB |
| pipeline: filter and calculate | 1,000,000 | 1.41 s | 1.26 s | 1.11× | 1.37–1.45 s | 1.23–1.30 s | 16 MiB |

All samples are in [the JSON record](builds-0.8.11-2026-12-23.json).

## What it shows

- Writing CP932 is 3.3× faster, writing `.xlsx` and sorting 1.3–1.4×, and
  group-by 1.3×. In these tasks every run of 0.8.11 was faster than every run
  of 0.8.10. So was filter and calculate, by a smaller margin.
- **`inspect` was slower in this run**, by about 20 %, and again in a second
  run with 41 alternating runs on the UTF-8 file (0.34 s against 0.28 s).
  Separate builds on another VM did not show it: 61 alternating runs gave
  0.55 s for both, and 0.8.11 executed 3 % fewer instructions. It is
  therefore not clear that the code is slower.
- The other tasks did not change measurably.

The [limits](builds-2026-12-22.md#limits) are those of the first record of
this kind; the VM was quieter this time. To repeat it, build both tags and run
`compare_builds.py` with `--rows 1000000 --runs 7`.
