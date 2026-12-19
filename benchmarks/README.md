# benchmarks/

Performance comparison between Hoppin and Apache Hop. Baseline machine: Mac M4 / 16 GB.

[Standard deviation on 10 million rows](stddev-10m-2026-12-19.md) records
runtime, peak RSS and aggregate accuracy for the 0.8.5 development code.

## CSV (0.1.0)

```sh
benchmarks/run.sh            # 1,000,000 rows; or: benchmarks/run.sh 10000000
```

Generates Japanese sales CSV files (`伝票番号,売上日,店舗,商品名,...`, with
half-width katakana, CP932 extension characters and quoted commas) in UTF-8,
CP932 and GB18030 with `crates/hoppin-csv/examples/gen_sales.rs`, then times
`hoppin inspect` (full read, type inference, mojibake check) and
`hoppin convert` (to UTF-8). Wall time and peak memory come from
`benchmarks/measure.py`. Results are written to `benchmarks/results/` (not
committed).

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

### Apache Hop comparison (Mac M4, 2026-12-16)

Baseline machine: Mac16,12 (M4, 16 GB), macOS 27.2.1. Hoppin 0.1.0 (be50f9c),
Apache Hop 2.20.0 (default `-Xmx2048m`, run config `local`), OpenJDK 21.0.13.
Same generated files, 1,000,000 rows, 8 columns. Median of 3 runs after one
warm-up, wall time and peak RSS from `/usr/bin/time -l`.

Hop pipelines: *read* = CSV file input (all 8 columns as String, encoding
`UTF-8` / `MS932` / `GB18030`) → Dummy; *convert* = the same input → Text file
output (UTF-8, Unix line endings). Hop's fixed start-up cost, measured with a
pipeline holding one Dummy transform, is 1.29 s and 410 MB.

| Task | Input | Size | Hoppin | Hoppin RSS | Hop | Hop RSS | Hop / Hoppin | Same, without Hop start-up | Hoppin memory vs Hop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| read | utf-8 | 80.0 MB | 0.86 s | 7.5 MB | 2.23 s | 408 MB | 2.6× | 1.1× | 1.8 % |
| read | cp932 | 66.0 MB | 0.87 s | 7.7 MB | 2.22 s | 481 MB | 2.6× | 1.1× | 1.6 % |
| read | gb18030 | 69.3 MB | 0.88 s | 7.8 MB | 2.50 s | 485 MB | 2.8× | 1.4× | 1.6 % |
| convert → utf-8 | utf-8 | 80.0 MB | 0.71 s | 7.6 MB | 2.30 s | 459 MB | 3.2× | 1.4× | 1.7 % |
| convert → utf-8 | cp932 | 66.0 MB | 0.72 s | 7.9 MB | 2.33 s | 469 MB | 3.2× | 1.4× | 1.7 % |
| convert → utf-8 | gb18030 | 69.3 MB | 0.72 s | 7.9 MB | 2.61 s | 510 MB | 3.6× | 1.8× | 1.6 % |

All six UTF-8 outputs (Hoppin and Hop, three input encodings) are byte-identical
to each other and to the generated UTF-8 file.

Caveats:

- Hoppin's *read* is `hoppin inspect`, which also detects the encoding, infers
  column types and checks for mojibake; Hop only reads strings. Hoppin's
  `convert` detects the encoding; Hop is given it.
- Hop's memory is mostly the JVM heap setting; a lower `-Xmx` was not tried.
- At 1M rows most of Hop's time is start-up; see the 10M-row run below.
- One laptop with other apps running, 3 runs per case.

#### 10,000,000 rows

Same setup (main at db50c81), Hop with its default `-Xmx2048m` (no
out-of-memory). "Without start-up" subtracts Hop's 1.29 s.

| Task | Input | Size | Hoppin | Hoppin RSS | Hop | Hop RSS | Hop / Hoppin | Same, without Hop start-up | Hoppin memory vs Hop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| read | utf-8 | 799.6 MB | 8.41 s | 7.5 MB | 9.44 s | 463 MB | 1.12× | 0.97× | 1.6 % |
| read | cp932 | 659.6 MB | 8.67 s | 7.7 MB | 8.71 s | 491 MB | 1.00× | 0.86× | 1.6 % |
| read | gb18030 | 693.4 MB | 8.73 s | 7.7 MB | 11.95 s | 524 MB | 1.37× | 1.22× | 1.5 % |
| convert → utf-8 | utf-8 | 799.6 MB | 6.75 s | 7.6 MB | 9.96 s | 456 MB | 1.48× | 1.28× | 1.7 % |
| convert → utf-8 | cp932 | 659.6 MB | 7.10 s | 7.9 MB | 10.49 s | 478 MB | 1.48× | 1.30× | 1.7 % |
| convert → utf-8 | gb18030 | 693.4 MB | 7.23 s | 7.9 MB | 13.15 s | 545 MB | 1.82× | 1.64× | 1.5 % |

All six UTF-8 outputs are byte-identical (10,000,001 lines). Hoppin scales
linearly (about 10× the 1M-row time, roughly 95 MB/s read and 115 MB/s
convert) with flat memory; Hop's time grew only 8–9×, so the lead shrinks once
its start-up stops dominating. The *read* rows still compare `hoppin inspect`
(detection, type inference, mojibake check) with a Hop pipeline that only
parses strings.

#### Faster read path (after 0.1.2)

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
damaged files and four target encodings is identical to 0.1.2's. The Mac M4
comparison with Hop is below.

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

Mac M4 (baseline machine), main at cd14b53, 10,000,000 rows, median of 3
runs after one warm-up, `/usr/bin/time -l`. Hop numbers are the 10M-row
run above (not re-run).

| Task | Input | Hoppin | Hoppin RSS | Hop | Hop / Hoppin |
|---|---|---:|---:|---:|---:|
| read | utf-8 | 2.15 s | 8.6 MiB | 9.44 s | 4.4× |
| read | cp932 | 2.18 s | 8.9 MiB | 8.71 s | 4.0× |
| read | gb18030 | 2.07 s | 8.9 MiB | 11.95 s | 5.8× |
| convert → utf-8 | utf-8 | 2.00 s | 8.9 MiB | 9.96 s | 5.0× |
| convert → utf-8 | cp932 | 1.97 s | 9.1 MiB | 10.49 s | 5.3× |
| convert → utf-8 | gb18030 | 2.46 s | 9.0 MiB | 13.15 s | 5.3× |

All three converted files are byte-identical to the generated UTF-8 file.
The gb18030 convert runs were 1.98 s, 2.46 s and 2.48 s.

#### Re-measured on 0.6.0

The Mac numbers above are from cd14b53 (before 0.2.0). Same 4-CPU Linux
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

#### Excel and database loads (after 0.1.2)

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

#### Load tests (0.6.0)

`python3 benchmarks/load/load_tests.py ROWS` (build with
`cargo build --release -p hoppin` first) loads a generated CSV into a table
named `売上明細` with Chinese column names (`订单号` BIGINT primary key,
`客户` text with Japanese, Chinese, Korean and `𠮷`, `金额` DECIMAL(18,4)
including ±99,999,999,999,999.9999, `日期` DATE) through
`csv-input → cast → db-output` with `truncate = true`, then checks:

| Test | Passes when |
|---|---|
| load | row count and the exact `SUM(金额)` match the CSV |
| duplicates | an upsert with the same key twice stops with "more than once" and the table is unchanged |
| abort | a reload killed (SIGKILL) halfway leaves the old rows, count and total unchanged |
| incremental | `incremental = "订单号"` reads every row, then 0 on a rerun, then only the 3 rows added |

SQLite always runs; PostgreSQL, MySQL, SQL Server and Oracle run when their
`HOPPIN_TEST_*_URL` is set. Peak memory is the hoppin process's maximum RSS.

Cloud VM (4 vCPU, 16 GB), databases on the same VM (PostgreSQL 16,
MySQL 8.0, SQL Server 2022 and Oracle 23ai Free in Docker), 2026-12-17.
Every test passed. Load time includes the stage table and the truncate in
one transaction; incremental time is the three runs together.

1,000,000 rows:

| Database | Load | Peak memory | Abort (killed at) | Incremental (3 runs) |
|---|---:|---:|---:|---:|
| SQLite | 2.6 s | 43 MB | 1.3 s | 22.3 s |
| PostgreSQL | 7.4 s | 49 MB | 3.7 s | 3.5 s |
| MySQL | 13.8 s | 43 MB | 6.9 s | 2.3 s |
| SQL Server | 13.2 s | 60 MB | 6.6 s | 5.0 s |
| Oracle | 7.7 s | 48 MB | 3.9 s | 5.1 s |

10,000,000 rows (PostgreSQL and SQLite):

| Database | Load | Peak memory | Abort (killed at) | Incremental (3 runs) |
|---|---:|---:|---:|---:|
| SQLite | 25.4 s | 42 MB | 12.7 s | 143.7 s |
| PostgreSQL | 49.3 s | 50 MB | 24.7 s | 25.6 s |

Memory stays flat from 1M to 10M rows. Notes:

- SQLite stores `DECIMAL` as a floating-point number, so its own `SUM` over
  10M rows is off in the fifth decimal place; the script compares SQLite
  totals rounded to 4 places. Use PostgreSQL, MySQL, SQL Server or Oracle
  when amounts must add up exactly in the database.
- Reading from SQLite is slow (about 7 s per 1M rows): the driver hands rows
  over one at a time from its own thread. Writing is not affected.
- Found by these tests and fixed: an upsert into MySQL with a key twice in
  the input showed MySQL's duplicate-entry error for the stage table instead
  of saying which rows to fix.

#### Targets

| Target | Result |
|---|---|
| 2× Hop's speed at 1M rows | Met: 2.6–3.6× |
| 3× Hop's speed at 10M rows | Met after 0.1.2: 4.0–5.8× read, 5.0–5.3× convert (was 1.0–1.4× / 1.5–1.8×) |
| At most 50 % of Hop's memory | Met: under 2 % at 1M and 10M rows |

The 10M-row target was met by the three-thread read path (#39).
