# Benchmarks

English | [Japanese](README.ja.md)

**Six typical Apache Hop pipelines run 3.6–22× faster in Hoppin** at
1 million rows (Excel: 100,000) and 1.7–3.6× faster at 10 million, from the
same `.hpl` files and with the same output rows. Hoppin starts in
milliseconds, and it converts a 10 GB CSV file in 42 seconds with 14 MiB of
memory.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-time.en.dark.svg">
  <img src="charts/hop-time.en.light.svg" alt="Time for six pipelines at 1M rows: Hoppin 0.24 to 2.45 s, Apache Hop 4.36 to 8.90 s">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-memory.en.dark.svg">
  <img src="charts/hop-memory.en.light.svg" alt="Peak memory for the same pipelines: Hoppin 15 to 322 MiB, Apache Hop 533 to 1,132 MiB">
</picture>

Every number on this page links to a record with the versions, the machine,
the method and the limits of the comparison, and you can
[run the measurements yourself](#run-them-yourself).

## Results at a glance

### The same pipelines in Apache Hop 2.20

Hoppin 0.8.11 imported each `.hpl` file unedited. Linux cloud VM with 4 CPUs,
medians, start-up included, output rows compared after every run.
[Record](hop-2026-12-23.md)

| Pipeline | Hoppin, 1M rows | Hop, 1M rows | Faster | Hoppin, 10M rows | Hop, 10M rows | Faster |
|---|---:|---:|---:|---:|---:|---:|
| Excel → CSV (100,000 rows) | 0.24 s | 5.24 s | **21.8×** | – | – | – |
| Group by two columns, sum and count | 0.45 s | 4.36 s | **9.7×** | 4.18 s | 14.91 s | **3.6×** |
| CSV, CP932 → UTF-8 | 1.31 s | 5.02 s | **3.8×** | 12.46 s | 20.99 s | **1.7×** |
| Look up a 100,000-row master | 1.56 s | 5.78 s | **3.7×** | 14.07 s | 24.77 s | **1.8×** |
| Sort by two text columns | 2.45 s | 8.90 s | **3.6×** | 25.40 s | 51.70 s | **2.0×** |
| Filter and calculate | 1.66 s | 5.91 s | **3.6×** | 17.54 s | 34.44 s | **2.0×** |

Hop takes 2.8 s to start and Hoppin 5 ms, which matters most for small jobs.
Without start-up Hoppin is 1.7–10.2× faster at 1M rows and 1.5–2.9× at 10M.

### CSV commands and Snowflake loads against Apache Hop 2.20

`hoppin inspect` and `hoppin convert` skip the pipeline engine and are the
fastest way to read or convert a CSV file. Mac M4, 16 GB.

| Workload | Hoppin | Apache Hop | Hop / Hoppin | Record |
|---|---:|---:|---:|---|
| Read a CSV file, 10M rows (3 encodings) | 2.1–2.2 s, 9 MiB | 8.7–12.0 s, 463–524 MB | 4.0–5.8× | [CSV](csv-hop-2026-12-16.md) |
| Convert a CSV file to UTF-8, 10M rows (3 encodings) | 2.0–2.5 s, 9 MiB | 10.0–13.2 s, 456–545 MB | 5.0–5.3× | [CSV](csv-hop-2026-12-16.md) |
| CSV → Snowflake, 100,000 rows | 6.3 s, 27 MB | 10.5 s, 456 MB | 1.7× | [Snowflake](snowflake/results-shared-s3-100k-2026-12-19.md) |
| CSV → Snowflake, 1M rows | 7.8 s, 57 MB | 14.2 s, 514 MB | 1.8× | [Snowflake](snowflake/results-shared-s3-quoted-2026-12-19.md) |
| CSV → Snowflake, 10M rows | 16.9 s, 68 MB | 34.6 s, 523 MB | 2.0× | [Snowflake](snowflake/results-shared-s3-10m-2026-12-19.md) |
| Excel → Snowflake, 100,000 rows | 5.7 s, 27 MB | 11.1 s, 848 MB | 2.0× | [Snowflake](snowflake/results-shared-s3-excel-2026-12-19.md) |

- Times include start-up, 1.29 s for Hop on this Mac. Without it the CSV
  ratios are 3.4–5.1× (read) and 4.3–4.8× (convert).
- The CSV rows are from a build of 2026-12-16 (cd14b53, before 0.2.0).
- The Snowflake rows load through the same S3 stage and end with the same
  data, but the two products check and record a load differently.

### Compared with Faucet 1.19.0

Faucet is a native Rust program too, so this difference is not about Java or
start-up. 1,000,000 rows on the cloud VM; two export tasks only.
[Record](faucet-2026-12-23.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/faucet-time.en.dark.svg">
  <img src="charts/faucet-time.en.light.svg" alt="CSV to JSON Lines: Hoppin 0.57 s, Faucet 1.74 s. SQLite to JSON Lines: Hoppin 1.21 s, Faucet 14.26 s">
</picture>

| Workload | Hoppin | Faucet | Faster |
|---|---:|---:|---:|
| SQLite → JSON Lines | 1.21 s, 17 MiB | 14.26 s, 36 MiB | **11.8×** |
| CSV → JSON Lines | 0.57 s, 15 MiB | 1.74 s, 36 MiB | **3.0×** |

Pentaho, Talend, KNIME, Polars and DuckDB have not been measured.

### From 0.8.10 to 0.8.11

The same cloud VM, 1,000,000 rows (Excel: 300,000), median of seven
alternating runs. [Record](builds-0.8.11-2026-12-23.md)

| Workload | 0.8.10 | 0.8.11 | Faster |
|---|---:|---:|---:|
| Convert UTF-8 → CP932 | 1.44 s | 0.44 s | 3.3× |
| Sort by two text columns, all different | 2.29 s | 1.61 s | 1.4× |
| Convert CSV → .xlsx | 0.35 s | 0.25 s | 1.4× |
| Sort by two text columns, few different values | 2.32 s | 1.74 s | 1.3× |
| Group by two columns | 0.68 s | 0.54 s | 1.3× |
| Filter and calculate | 1.41 s | 1.26 s | 1.1× |
| Convert CP932 → UTF-8 | 0.30 s | 0.28 s | about the same |
| Convert .xlsx → CSV | 0.64 s | 0.64 s | the same |
| SQLite → CSV | 1.09 s | 1.09 s | the same |
| Read a CSV file (UTF-8) | 0.23 s | 0.30 s | 0.8×, not confirmed on a second VM |

An [earlier record](builds-2026-12-22-sort-fix.md) goes back to 0.6.0, which
took 2.1× as long as 0.8.10 to read `.xlsx`.

The release after 0.8.11 gains again: with profile-guided optimization the
Windows ZIP, the container image and most Python wheels run the same code
1.6× faster for filter and calculate, 1.2–1.3× for group-by and reading
`.xlsx`, and 1.0–1.2× in the other tasks.
That VM was noisy, so take these as rough values.
[Record](pgo-0.8.11-2026-12-23.md)

### Hoppin on its own

| Workload | Time | Peak memory | Record |
|---|---:|---:|---|
| Convert a 10 GB CSV file, CP932 → UTF-8, 152M rows (cloud VM) | 42.2 s | 14 MiB | [Footprint](footprint-2026-12-23.md) |
| Start `hoppin serve` until it answers (cloud VM) | 7 ms | 21 MiB idle | [Footprint](footprint-2026-12-23.md) |
| CSV → two integer casts → CSV, 10M rows (Mac M4) | 2.66 s | 13 MiB | [CSV round trip](csv-roundtrip-10m-2026-12-20.md) |
| Standard deviation of 10M integers (Mac M4) | 1.62 s | 13 MiB | [Standard deviation](stddev-10m-2026-12-19.md) |
| CSV → PostgreSQL, 10M rows (cloud VM) | 49.3 s | 50 MB | [Database loads](load/README.md) |
| CSV → SQLite, 10M rows (cloud VM) | 25.4 s | 42 MB | [Database loads](load/README.md) |

## Targets

From the [roadmap](../ROADMAP.md#benchmark-targets).

| Target | Status |
|---|---|
| CSV, 1M rows: 2× Hop's speed | Met: 3.8× for an imported pipeline, 2.6–3.6× for the commands (0.1.0) |
| CSV, 10M rows: 3× Hop's speed (final: 5×) | Met by the commands: 4.0–5.8×. Not met by an imported pipeline: 1.7× |
| Excel, 100,000 rows: 1.5× Hop's speed (final: 3×) | Met, final target too: 21.8× |
| Joins and aggregation: same as Hop (final: 2×) | Met: lookup 1.8–3.7×, group-by 3.6–9.7×. The lookup misses the final target at 10M rows |
| At most 50 % of Hop's memory (final: 25 %) | Met: 2–10 % in most pipelines, sorting 23–28 % |
| Simple 10 GB CSV conversion in at most 512 MB | Met: 14 MiB |
| Start-up of the command in at most 100 ms | Met: 2.9 ms |
| Start-up of the server in at most 1 s, idle in at most 80 MB | Met: 7 ms, 21 MiB |

## Run them yourself

| Script | Measures |
|---|---|
| [`run.sh`](run.sh) | `inspect` and `convert` on CSV files in UTF-8, CP932 and GB18030 |
| [`compare_builds.py`](compare_builds.py) | CSV, Excel, SQLite, sort, group-by and expressions in two or more Hoppin builds, in alternating order; stops when an output differs |
| [`compare_hop.py`](compare_hop.py) | the same `.hpl` files in Apache Hop and in Hoppin; stops when the rows differ |
| [`compare_faucet.py`](compare_faucet.py) | CSV and SQLite to JSON Lines in Faucet and in Hoppin; stops when the rows differ |
| [`footprint.py`](footprint.py) | start-up, idle server memory and a 10 GB conversion |
| [`csv_roundtrip_10m.py`](csv_roundtrip_10m.py) | a typed CSV round trip, every output byte checked |
| [`stddev_10m.py`](stddev_10m.py) | standard deviation, checked against the exact value |
| [`load/load_tests.py`](load/README.md) | loads into SQLite, PostgreSQL, MySQL, SQL Server and Oracle, with total, duplicate, abort and incremental checks |
| [`snowflake/`](snowflake/README.md) | Hoppin and Hop loading into Snowflake (needs an account) |

```sh
benchmarks/run.sh              # 1,000,000 rows; or: benchmarks/run.sh 10000000

cargo build --release -p hoppin
cargo build --release -p hoppin-csv --example gen_sales
python3 benchmarks/compare_builds.py \
  --generator target/release/examples/gen_sales \
  --build old=/path/to/other/hoppin --build new=target/release/hoppin \
  --rows 1000000 --runs 5 --output /tmp/builds.json
```

`run.sh` and `load_tests.py` write to `benchmarks/results/`, which is not
committed. To compare two versions built the same way (both with or both without
PGO), run the **Benchmark** workflow (Actions tab; also weekly): it builds the
latest release and the branch on one runner and fails when a task is more than
15% slower. The CSV files come from the `gen_sales` example: sales rows in
Japanese (`伝票番号,売上日,店舗,商品名,...`) with half-width katakana, CP932
extension characters and quoted commas.

## Adding a record

- Use a release build and note its commit, the machine, the OS, the number of
  runs and the versions of anything it is compared with.
- Run once to warm up, then report the median of at least three runs. When
  comparing builds, alternate them: a cloud VM can vary by 30 %, so treat a
  smaller difference there as noise unless many runs agree.
- Check the output (hash, row count, total) on every run, outside the timed part.
- Say what the comparison does not show.
- On Linux, `measure.py` cannot report less than Python's own memory (about
  13 MB); `compare_builds.py` reads the process's own peak instead.
- Save it as `<what>-<date>.md`, with the raw samples in a `.json` of the same
  name, and link it below. Do not edit the numbers of an old record.
- `python3 benchmarks/charts.py` draws the charts of this page from the JSON
  records.

## All records

| Date | Record | Machine |
|---|---|---|
| 2026-12-23 | [The same pipelines in Apache Hop 2.20 and Hoppin 0.8.11](hop-2026-12-23.md) | Cloud VM |
| 2026-12-23 | [Export to JSON Lines, Faucet 1.19.0 and Hoppin 0.8.11](faucet-2026-12-23.md) | Cloud VM |
| 2026-12-23 | [Start-up, idle server and a 10 GB file](footprint-2026-12-23.md) | Cloud VM |
| 2026-12-23 | [0.8.11 with and without profile-guided optimization](pgo-0.8.11-2026-12-23.md) | Cloud VM |
| 2026-12-23 | [0.8.10 and 0.8.11](builds-0.8.11-2026-12-23.md) | Cloud VM |
| 2026-12-22 | [0.6.0, 0.8.10 and main after the sort fix](builds-2026-12-22-sort-fix.md) | Cloud VM |
| 2026-12-22 | [0.6.0, 0.8.10 and main](builds-2026-12-22.md) | Cloud VM |
| 2026-12-20 | [Typed CSV round trip, 10M rows](csv-roundtrip-10m-2026-12-20.md) | Mac M4 |
| 2026-12-19 | [Standard deviation, 10M rows](stddev-10m-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake through a shared S3 stage: [100k rows](snowflake/results-shared-s3-100k-2026-12-19.md), [1M](snowflake/results-shared-s3-quoted-2026-12-19.md), [10M](snowflake/results-shared-s3-10m-2026-12-19.md), [Excel](snowflake/results-shared-s3-excel-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake, earlier setups: [first runs](snowflake-2026-12-19.md), [different stages](snowflake/results-hop-hoppin-2026-12-19.md), [1M before the CSV fixes](snowflake/results-shared-s3-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake inside Hoppin: [projection pushdown](snowflake/results-projection-2026-12-19.md), [aggregate pushdown](snowflake/results-group-2026-12-19.md), [10M-row profile](snowflake/profile-hoppin-10m-2026-12-19.md), [decimal experiment](snowflake/results-decimal-experiment-2026-12-19.md), [CPU sampling](snowflake/sample-cpu-100k-2026-12-19.md) | Mac M4 |
| 2026-12-17 | [Database loads](load/README.md) | Cloud VM |
| 2026-12-16 | [CSV compared with Apache Hop](csv-hop-2026-12-16.md) | Mac M4 |
| 2026-12-16 to 17 | [Build-to-build measurements, 0.1.0 to 0.6.0](history-2026-12.md) | Cloud VM |
