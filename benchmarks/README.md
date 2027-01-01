# Benchmarks

English | [Japanese](README.ja.md)

[CSV reading accuracy on CSVStorm](csvstorm-2027-01-01.md): 69 irregular CSV files.

[Advanced lookup acceptance baseline](reliability-lookup-2026-12-27.md): eight match modes and temporal lookup, 1M main rows, 100k master keys, exact full-output verification. This is a current-build baseline, separate from the Hop comparisons below.

**Six typical Apache Hop pipelines run 6.4–25× faster in Hoppin** at
1 million rows (Excel: 100,000) and 3.6–7.0× faster at 10 million, from the
same `.hpl` files and with the same output rows. Hoppin starts in
milliseconds, and it converts a 10 GB CSV file in 42 seconds with 13 MiB of
memory.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-time.en.dark.svg">
  <img src="charts/hop-time.en.light.svg" alt="Time for six pipelines at 1M rows: Hoppin 0.23 to 1.41 s, Apache Hop 4.93 to 8.98 s">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-memory.en.dark.svg">
  <img src="charts/hop-memory.en.light.svg" alt="Peak memory for the same pipelines: Hoppin 24 to 329 MiB, Apache Hop 528 to 1,026 MiB">
</picture>

Every number on this page links to a record with the versions, the machine,
the method and the limits of the comparison, and you can
[run the measurements yourself](#run-them-yourself).

## Results at a glance

### The same pipelines in Apache Hop 2.20

Hoppin 0.8.33 imported each `.hpl` file
unedited. Linux cloud VM with 4 CPUs, medians, start-up included, output rows
compared after every run. [Record](hop-2026-12-29-0.8.33.md)

| Pipeline | Hoppin, 1M rows | Hop, 1M rows | Faster | Hoppin, 10M rows | Hop, 10M rows | Faster |
|---|---:|---:|---:|---:|---:|---:|
| Excel → CSV (100,000 rows) | 0.23 s | 5.69 s | **25.0×** | – | – | – |
| CSV, CP932 → UTF-8 | 0.31 s | 5.27 s | **16.9×** | 3.16 s | 22.20 s | **7.0×** |
| Group by two columns, sum and count | 0.34 s | 4.93 s | **14.7×** | 3.40 s | 15.25 s | **4.5×** |
| Look up a 100,000-row master | 0.64 s | 6.73 s | **10.5×** | 4.84 s | 24.74 s | **5.1×** |
| Filter and calculate | 0.67 s | 6.32 s | **9.4×** | 6.40 s | 30.31 s | **4.7×** |
| Sort by two text columns | 1.41 s | 8.98 s | **6.4×** | 14.55 s | 53.06 s | **3.6×** |

Hop takes 2.8 s to start and Hoppin 5 ms, which matters most for small jobs.
Without start-up Hoppin is 4.4–13× faster at 1M rows and 3.5–6.1× at 10M.

Do not compare these times with the [0.8.18 record](hop-2026-12-26-0.8.18.md): it
used another VM.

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

### Compared with Polars 2.2.0 and DuckDB 2.0.1

At 1 million rows Polars and DuckDB, which use all four CPUs, are faster than
Hoppin in every one of these tasks. Hoppin 0.8.34 usually needs less memory,
and at 100,000 rows its own steps are the fastest, because it starts in 5 ms.
CSV in, CSV out, same rows. [Record](engines-2026-12-30.md)

| Task, 1M rows | Hoppin steps | Polars | Hoppin `sql` | DuckDB |
|---|---:|---:|---:|---:|
| Filter rows | 0.53 s | 0.30 s | 1.25 s | 0.41 s |
| Calculate two columns | 0.73 s | 0.28 s | 1.65 s | 0.43 s |
| Group by two columns | 0.32 s | 0.21 s | 1.56 s | 0.26 s |
| Sort by three text columns | 1.31 s | 0.36 s | 2.30 s | 0.50 s |
| Left join a 100,000-row table | 1.15 s | 0.31 s | 1.60 s | 0.43 s |
| Distinct values of three columns | 0.48 s | 0.22 s | 0.95 s | 0.26 s |
| Previous value per group | 1.52 s | 0.46 s | 3.51 s | 0.67 s |

### Compared with Faucet 1.19.0

Faucet is a native Rust program too, so this difference is not about Java or
start-up. 1,000,000 rows on the cloud VM; two export tasks only.
[Record](faucet-2026-12-26.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/faucet-time.en.dark.svg">
  <img src="charts/faucet-time.en.light.svg" alt="CSV to JSON Lines: Hoppin 0.45 s, Faucet 2.40 s. SQLite to JSON Lines: Hoppin 0.95 s, Faucet 17.71 s">
</picture>

| Workload | Hoppin | Faucet | Faster |
|---|---:|---:|---:|
| SQLite → JSON Lines | 0.95 s, 20 MiB | 17.71 s, 61 MiB | **18.7×** |
| CSV → JSON Lines | 0.45 s, 19 MiB | 2.40 s, 63 MiB | **5.4×** |

Pentaho, Talend, KNIME, Polars and DuckDB have not been measured.

### From 0.8.11 to 0.8.17

The same cloud VM, 1,000,000 rows (Excel: 300,000), median of seven
alternating runs. PGO is the profile-guided build of the Windows ZIP, the
container image and most Python wheels. [Record](builds-0.8.17-2026-12-26.md)

| Workload | 0.8.11 | 0.8.17 | 0.8.17 PGO | Faster (PGO) |
|---|---:|---:|---:|---:|
| Filter and calculate | 1.80 s | 1.16 s | 0.97 s | 1.9× |
| Group by two columns | 0.75 s | 0.55 s | 0.42 s | 1.8× |
| Convert .xlsx → CSV | 1.09 s | 0.74 s | 0.67 s | 1.6× |
| Sort by two text columns, all different | 1.94 s | 1.44 s | 1.37 s | 1.4× |
| SQLite → CSV | 1.26 s | 0.91 s | 0.90 s | 1.4× |
| Sort by two text columns, few different values | 2.09 s | 1.67 s | 1.59 s | 1.3× |
| Convert CP932 → UTF-8 | 0.29 s | 0.27 s | 0.24 s | 1.2× |
| Convert UTF-8 → CP932 | 0.55 s | 0.52 s | 0.47 s | 1.2× |
| Convert CSV → .xlsx | 0.34 s | 0.35 s | 0.31 s | 1.1× |
| Read a CSV file (UTF-8) | 0.30 s | 0.31 s | 0.31 s | the same |

Earlier releases: [0.8.10 to 0.8.11](builds-0.8.11-2026-12-23.md) and
[0.6.0 to 0.8.10](builds-2026-12-22-sort-fix.md).

### Hoppin on its own

| Workload | Time | Peak memory | Record |
|---|---:|---:|---|
| Convert a 10 GB CSV file, CP932 → UTF-8, 152M rows (cloud VM) | 42.3 s | 13 MiB | [Footprint](footprint-2026-12-26.md) |
| Start `hoppin serve` until it answers (cloud VM) | 11 ms | 19 MiB idle | [Footprint](footprint-2026-12-26.md) |
| CSV → two integer casts → CSV, 10M rows (Mac M4) | 2.66 s | 13 MiB | [CSV round trip](csv-roundtrip-10m-2026-12-20.md) |
| Standard deviation of 10M integers (Mac M4) | 1.62 s | 13 MiB | [Standard deviation](stddev-10m-2026-12-19.md) |
| CSV → PostgreSQL, 10M rows (cloud VM) | 49.3 s | 50 MB | [Database loads](load/README.md) |
| CSV → SQLite, 10M rows (cloud VM) | 25.4 s | 42 MB | [Database loads](load/README.md) |

## Targets

From the [roadmap](../ROADMAP.md#benchmark-targets).

| Target | Status |
|---|---|
| CSV, 1M rows: 2× Hop's speed | Met: 18.0× for an imported pipeline, 2.6–3.6× for the commands (0.1.0) |
| CSV, 10M rows: 3× Hop's speed (final: 5×) | Met, final target too: 8.5× for an imported pipeline, 4.0–5.8× for the commands |
| Excel, 100,000 rows: 1.5× Hop's speed (final: 3×) | Met, final target too: 27.0× |
| Joins and aggregation: same as Hop (final: 2×) | Met, final target too: lookup 5.5–11.6×, group-by 4.0–9.9× |
| At most 50 % of Hop's memory (final: 25 %) | Met: 4–11 % in most pipelines, sorting 25–33 % |
| Simple 10 GB CSV conversion in at most 512 MB | Met: 13 MiB |
| Start-up of the command in at most 100 ms | Met: 3.5 ms |
| Start-up of the server in at most 1 s, idle in at most 80 MB | Met: 11 ms, 19 MiB |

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

After each release the `Performance history` workflow times it against the one
before and adds the result to the
[`bench-history` branch](https://github.com/kent-tokyo/hoppin/tree/bench-history)
(the branch appears with the first release after this was added). The record keeps the median with
the fastest and slowest run. A task more than 10% slower, also when measured
twice as long, makes that workflow fail after the result is recorded; two
builds of the same source can differ by about 5%.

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
| 2026-12-31 | [Installation to the first run, 0.8.40](first-run-2026-12-31.md) | Cloud VM |
| 2026-12-30 | [Polars 2.2.0, DuckDB 2.0.1 and Hoppin 0.8.34](engines-2026-12-30.md) | Cloud VM |
| 2026-12-30 | [`fuzzy-lookup` before and after the speed-up](fuzzy-2026-12-30.md) | Cloud VM |
| 2026-12-29 | [Export to JSON Lines, Faucet 1.19.0 and Hoppin 0.8.33](faucet-2026-12-29.md) | Cloud VM |
| 2026-12-29 | [The same pipelines in Apache Hop 2.20 and Hoppin 0.8.33](hop-2026-12-29-0.8.33.md) | Cloud VM |
| 2026-12-26 | [The same pipelines in Apache Hop 2.20 and Hoppin 0.8.18](hop-2026-12-26-0.8.18.md) | Cloud VM |
| 2026-12-26 | [The same pipelines in Apache Hop 2.20 and Hoppin 0.8.17](hop-2026-12-26.md) | Cloud VM |
| 2026-12-26 | [Export to JSON Lines, Faucet 1.19.0 and Hoppin 0.8.17](faucet-2026-12-26.md) | Cloud VM |
| 2026-12-26 | [Start-up, idle server and a 10 GB file, 0.8.17](footprint-2026-12-26.md) | Cloud VM |
| 2026-12-26 | [0.8.11 and 0.8.17, plain and PGO builds](builds-0.8.17-2026-12-26.md) | Cloud VM |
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
