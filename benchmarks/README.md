# Benchmarks

English | [Japanese](README.ja.md)

How fast Hoppin is, how much memory it uses, and how to repeat each
measurement. Every number links to a record with the versions, the machine,
the method and the limits of the comparison.

## Results at a glance

### Compared with Apache Hop 2.20

| Workload | Hoppin | Apache Hop | Hop / Hoppin | Record |
|---|---:|---:|---:|---|
| Read a CSV file, 10M rows (3 encodings) | 2.1–2.2 s, 9 MiB | 8.7–12.0 s, 463–524 MB | 4.0–5.8× | [CSV](csv-hop-2026-12-16.md) |
| Convert a CSV file to UTF-8, 10M rows (3 encodings) | 2.0–2.5 s, 9 MiB | 10.0–13.2 s, 456–545 MB | 5.0–5.3× | [CSV](csv-hop-2026-12-16.md) |
| CSV → Snowflake, 100,000 rows | 6.3 s, 27 MB | 10.5 s, 456 MB | 1.7× | [Snowflake](snowflake/results-shared-s3-100k-2026-12-19.md) |
| CSV → Snowflake, 1M rows | 7.8 s, 57 MB | 14.2 s, 514 MB | 1.8× | [Snowflake](snowflake/results-shared-s3-quoted-2026-12-19.md) |
| CSV → Snowflake, 10M rows | 16.9 s, 68 MB | 34.6 s, 523 MB | 2.0× | [Snowflake](snowflake/results-shared-s3-10m-2026-12-19.md) |
| Excel → Snowflake, 100,000 rows | 5.7 s, 27 MB | 11.1 s, 848 MB | 2.0× | [Snowflake](snowflake/results-shared-s3-excel-2026-12-19.md) |

Mac M4, 16 GB. Read these numbers with their limits:

- Times include start-up. Hop's is 1.29 s; without it the CSV ratios are
  3.4–5.1× (read) and 4.3–4.8× (convert).
- The CSV rows are from a build of 2026-12-16 (cd14b53, before 0.2.0) and a
  single set of Hop runs. Later builds were compared with that build only on
  another machine, see below.
- The Snowflake rows load through the same S3 stage and end with the same
  data, but the two products check and record a load differently. They compare
  these workflows, not identical implementations.
- Not compared with Hop yet: Excel without Snowflake, joins, sorting,
  grouping. No other product (Pentaho, Talend, KNIME, Polars, DuckDB) has
  been measured.

### Between Hoppin versions

Same cloud VM for all builds, 1,000,000 rows (Excel: 300,000), median of seven
runs. Main is 6775336, not yet released. The VM varies by about 30 %, so only
large differences mean something. [Record](builds-2026-12-22-sort-fix.md)

| Workload | 0.6.0 | 0.8.10 | main |
|---|---:|---:|---:|
| Read a CSV file (UTF-8) | 0.34 s | 0.32 s | 0.34 s |
| Convert CP932 → UTF-8 | 0.32 s | 0.34 s | 0.33 s |
| Convert UTF-8 → CP932 | 1.63 s | 1.63 s | 0.58 s |
| Convert .xlsx → CSV | 1.72 s | 0.82 s | 0.81 s |
| Sort by two text columns, few different values | 2.76 s | 3.18 s | 2.10 s |
| Sort by two text columns, all different | 3.05 s | 3.51 s | 1.95 s |
| Group by two columns | 0.92 s | 0.98 s | 0.62 s |
| Filter and calculate | 1.83 s | 1.51 s | 1.39 s |

### Hoppin on its own

| Workload | Time | Peak memory | Record |
|---|---:|---:|---|
| CSV → two integer casts → CSV, 10M rows (Mac M4) | 2.66 s | 13 MiB | [CSV round trip](csv-roundtrip-10m-2026-12-20.md) |
| Standard deviation of 10M integers (Mac M4) | 1.62 s | 13 MiB | [Standard deviation](stddev-10m-2026-12-19.md) |
| CSV → PostgreSQL, 10M rows (cloud VM) | 49.3 s | 50 MB | [Database loads](load/README.md) |
| CSV → SQLite, 10M rows (cloud VM) | 25.4 s | 42 MB | [Database loads](load/README.md) |

## Targets

From the [roadmap](../ROADMAP.md#benchmark-targets).

| Target | Status |
|---|---|
| CSV, 1M rows: 2× Hop's speed | Met: 2.6–3.6× (0.1.0) |
| CSV, 10M rows: 3× Hop's speed (final: 5×) | Met: 4.0–5.8×. Convert reaches the final target (5.0–5.3×); read reaches it only for GB18030 |
| At most 50 % of Hop's memory (final: 25 %) | Met for every workload above: at most about 13 % |
| Excel, 100,000 rows: 1.5× Hop's speed (final: 3×) | Not measured without Snowflake |
| Joins and aggregation: same as Hop (final: 2×) | Not measured |
| Simple 10 GB CSV conversion in at most 512 MB | Not measured at 10 GB; memory stays flat up to 10M rows (0.8 GB) |

## Run them yourself

| Script | Measures |
|---|---|
| [`run.sh`](run.sh) | `inspect` and `convert` on CSV files in UTF-8, CP932 and GB18030 |
| [`compare_builds.py`](compare_builds.py) | CSV, Excel, sort, group-by and expressions in two or more Hoppin builds, in alternating order; stops when an output differs |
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
committed. The CSV files come from the `gen_sales` example: sales rows in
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

## All records

| Date | Record | Machine |
|---|---|---|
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
