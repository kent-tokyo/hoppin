# Hoppin 0.6.0, 0.8.10 and main after the sort fix, 2026-12-22

The [earlier record of the same day](builds-2026-12-22.md) found that main
sorted columns with few different values more slowly than 0.8.10. This run
repeats it with main at `6775336`, which has the fix (#406) and is not a
release. The builds of `v0.6.0` and `v0.8.10`, the method and the kind of
machine are the same: a 4-CPU Linux cloud VM, one warm-up and seven runs per
build and task in alternating order, medians including start-up. A second
sort, with keys that are all different, is new.

| Task | Rows | 0.6.0 | 0.8.10 | main | 0.8.10 / main | Range, 0.8.10 | Range, main | Peak memory (main) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| inspect, UTF-8 | 1,000,000 | 0.34 s | 0.32 s | 0.34 s | 0.92× | 0.26–0.35 s | 0.30–0.37 s | 13 MiB |
| inspect, CP932 | 1,000,000 | 0.35 s | 0.35 s | 0.34 s | 1.03× | 0.31–0.36 s | 0.32–0.37 s | 13 MiB |
| convert, UTF-8 → UTF-8 | 1,000,000 | 0.32 s | 0.32 s | 0.31 s | 1.04× | 0.25–0.37 s | 0.26–0.38 s | 12 MiB |
| convert, CP932 → UTF-8 | 1,000,000 | 0.32 s | 0.34 s | 0.33 s | 1.02× | 0.26–0.36 s | 0.30–0.36 s | 13 MiB |
| convert, UTF-8 → CP932 | 1,000,000 | 1.63 s | 1.63 s | 0.58 s | 2.83× | 1.50–2.08 s | 0.44–0.64 s | 12 MiB |
| convert, .xlsx → CSV | 300,000 | 1.72 s | 0.82 s | 0.81 s | 1.01× | 0.70–0.96 s | 0.76–0.98 s | 14 MiB |
| pipeline: sort by store, item (64 different keys) | 1,000,000 | 2.76 s | 3.18 s | 2.10 s | 1.51× | 2.31–3.43 s | 1.78–2.66 s | 306 MiB |
| pipeline: sort by store, slip number (all different) | 1,000,000 | 3.05 s | 3.51 s | 1.95 s | 1.80× | 3.15–3.92 s | 1.89–2.32 s | 306 MiB |
| pipeline: group by two columns | 1,000,000 | 0.92 s | 0.98 s | 0.62 s | 1.58× | 0.75–1.05 s | 0.54–0.81 s | 15 MiB |
| pipeline: filter and calculate | 1,000,000 | 1.83 s | 1.51 s | 1.39 s | 1.08× | 1.43–1.92 s | 1.27–1.69 s | 15 MiB |

The outputs of the three builds are byte-identical for every task that writes
a file. All samples are in [the JSON record](builds-2026-12-22-sort-fix.json).

## What it shows

- **The slowdown is gone.** The sort with few different values takes 2.10 s
  on main and 3.18 s in 0.8.10. Before the fix main was slower, 3.95 s against
  3.13 s. The slowest run on main still overlaps the fastest of 0.8.10.
- **Sorting keys that are all different is about 1.8× faster** than in 0.8.10,
  and every run on main was faster than every run of 0.8.10.
- **Writing CP932 is about 2.8× faster** than in 0.8.10, again without overlap.
- Group-by is faster by the median (about 1.6×), with a small overlap between
  runs. The gain for filter and calculate (about 1.1×) is within the noise.
- `inspect`, `convert` to UTF-8 and reading `.xlsx` are unchanged since 0.8.10.

The [limits and the command](builds-2026-12-22.md#limits) are those of the
earlier record.
