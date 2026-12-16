# benchmarks/

Performance comparison between Hoppin and Apache Hop. Baseline machine: Mac M4 / 16 GB.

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
1,000,000 rows:

| Task | Time | Peak memory |
|---|---:|---:|
| inspect utf-8 (77 MB) | 0.94 s | 12.7 MB |
| inspect cp932 (63 MB) | 0.97 s | 12.7 MB |
| convert cp932 → utf-8 | 0.91 s | 12.7 MB |
| inspect gb18030 (67 MB) | 1.06 s | 12.7 MB |
| convert gb18030 → utf-8 | 1.04 s | 12.7 MB |

Memory stays constant as the file grows (streaming decode and parse).

### Apache Hop comparison

To do on the baseline machine: run the same generated files through a Hop
pipeline (CSV file input with the matching encoding → Text file output in
UTF-8) and record time and peak memory next to the Hoppin numbers. Targets:
2× Hop's speed at 1M rows, 3× at 10M rows, at most 50 % of Hop's memory.
