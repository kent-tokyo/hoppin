# Build-to-build measurements, 0.1.0 to 0.6.0

How each speed-up changed Hoppin's own times. All runs are on a 4-CPU Linux
cloud VM, not on the baseline machine, so compare numbers only within one
table. Newer builds are in [builds-2026-12-22.md](builds-2026-12-22.md).

## Hoppin 0.1.0, 1,000,000 rows

Indicative numbers from a 4-CPU Linux cloud VM (not the baseline machine),
1,000,000 rows, Hoppin 0.1.0 (before the faster read path described below):

| Task | Time | Peak memory |
|---|---:|---:|
| inspect utf-8 (77 MB) | 0.94 s | 12.7 MB |
| inspect cp932 (63 MB) | 0.97 s | 12.7 MB |
| convert cp932 → utf-8 | 0.91 s | 12.7 MB |
| inspect gb18030 (67 MB) | 1.06 s | 12.7 MB |
| convert gb18030 → utf-8 | 1.04 s | 12.7 MB |

Memory stays constant as the file grows (streaming decode and parse).

## Faster CSV read path (after 0.1.2)

Decoding, parsing and processing now run on three threads, and `inspect` /
`convert` stopped allocating each field. Same 4-CPU Linux cloud VM for both
builds (not the baseline machine), 10,000,000 rows, wall time and peak RSS
of the process (`fork` + `wait4`; `measure.py` reports Python's own RSS when
it is larger):

| Task | Input | 0.1.2 | Now | Speed-up | RSS 0.1.2 | RSS now |
|---|---|---:|---:|---:|---:|---:|
| inspect | utf-8 (800 MB) | 14.72 s | 5.23 s | 2.8× | 5.4 MB | 6.7 MB |
| inspect | cp932 (660 MB) | 14.97 s | 5.42 s | 2.8× | 5.7 MB | 7.1 MB |
| convert → utf-8 | utf-8 | 11.66 s | 5.63 s | 2.1× | 5.8 MB | 7.2 MB |
| convert → utf-8 | cp932 | 12.09 s | 4.97 s | 2.4× | 6.0 MB | 7.2 MB |

The converted files are byte-identical to the generated UTF-8 file, and
every output, reject file and `inspect --json` report on the fixtures,
damaged files and four target encodings is identical to 0.1.2's.

Second pass (batch UTF-8 validation with SIMD, cheaper number, mojibake and
trim checks), same VM, best of 2 runs:

| Task | Input | Before | Now | Speed-up | RSS before → now |
|---|---|---:|---:|---:|---:|
| inspect | utf-8 | 6.33 s | 4.96 s | 1.28× | 6.1 → 7.1 MB |
| inspect | cp932 | 6.24 s | 5.10 s | 1.22× | 6.3 → 7.4 MB |
| convert → utf-8 | utf-8 | 4.62 s | 3.16 s | 1.46× | 6.6 → 7.4 MB |
| convert → utf-8 | cp932 | 4.48 s | 2.98 s | 1.50× | 6.7 → 7.6 MB |

CPU time drops by about 20–30% for both commands; `inspect` is still bound by
type inference on the calling thread.

`inspect` then infers column types on up to 4 threads (2 on this VM),
same VM, best of 2:

| Input | Before | Now | Speed-up | RSS before → now |
|---|---:|---:|---:|---:|
| utf-8 | 5.29 s | 3.14 s | 1.68× | 7.9 → 10.1 MB |
| cp932 | 5.28 s | 3.77 s | 1.40× | 8.5 → 10.2 MB |

## Re-measured on 0.6.0

The [Mac comparison with Hop](csv-hop-2026-12-16.md) used cd14b53 (before 0.2.0). Same 4-CPU Linux
cloud VM for both builds, 10,000,000 rows, median of 3 runs, wall time and
peak RSS from `measure.py` (it reports Python's own RSS, about 13 MB, when
the child's is smaller):

| Task | Input | cd14b53 | 0.6.0 | Speed-up | RSS cd14b53 → 0.6.0 |
|---|---|---:|---:|---:|---:|
| inspect | utf-8 (800 MB) | 3.87 s | 2.50 s | 1.55× | ≤13 → 29 MB |
| inspect | cp932 (660 MB) | 4.12 s | 3.28 s | 1.26× | ≤13 → 28 MB |
| inspect | gb18030 (693 MB) | 5.08 s | 3.50 s | 1.45× | ≤13 → 28 MB |
| convert → utf-8 | utf-8 | 4.56 s | 2.91 s | 1.57× | ≤13 → 26 MB |
| convert → utf-8 | cp932 | 4.28 s | 2.99 s | 1.43× | ≤13 → 24 MB |
| convert → utf-8 | gb18030 | 4.31 s | 3.36 s | 1.28× | ≤13 → 24 MB |

0.6.0 is faster than the build measured on the Mac, so the 4.0–5.8× lead
over Hop there still holds as a lower bound (Hop was not re-run). The higher
memory in 0.6.0 came from mimalloc using 2 MB pages on Linux systems with
transparent huge pages; it is back to 12–13 MB after 0.6.0, at the
same speed.
All converted files are byte-identical to the generated UTF-8 file. The VM
is noisy: single runs varied by up to 1 s.

## Excel and database loads (after 0.1.2)

Same VM. A 300,000-row `.xlsx` of the same sales data written by
XlsxWriter, once with shared strings (as Excel writes it) and once with
inline strings:

| Task | File | 0.1.2 | Now | Speed-up | RSS 0.1.2 → now |
|---|---|---:|---:|---:|---:|
| convert → csv | shared strings | 4.39 s | 1.89 s | 2.3× | 23.5 → 24.3 MB |
| convert → csv | inline strings | 5.28 s | 2.19 s | 2.4× | 8.1 → 9.0 MB |
| inspect | shared strings | 5.44 s | 2.16 s | 2.5× | 22.4 → 23.6 MB |
| inspect | inline strings | 6.31 s | 2.25 s | 2.8× | 7.1 → 8.0 MB |

Calamine's own cell reader takes about 1.2 s for this file, so most of the
remaining time is Calamine; the shared string table (about 15 MB here) is
what makes those files use more memory.

`hoppin db load --mode append --sum-columns 金額` into SQLite, 200,000-row
CSV + the same as gzip + the 300,000-row `.xlsx` (700,000 rows): 7.56 s →
5.05 s. The loaded rows, the source hashes and the fingerprint in the load
history are identical.

Every `inspect --json` report, converted file and exit code for the Excel
fixtures (with `--sheet all`, `--merged fill --skip-hidden`,
`--header-row none` and passwords) is identical to 0.1.2's.
