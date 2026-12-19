# Snowflake projection pushdown: 2026-12-19

A Snowflake table was read, its `TXT` and `ID` columns selected, `TXT` renamed
to `NAME`, and the rows appended to another Snowflake table. The same input and
output types were used for the opt-in projection pushdown and for the normal
Snowflake input + S3 staged output. These are **two Hoppin execution paths**,
not a comparison with Apache Hop or Pentaho.

| Rows | Pushdown median (range), s | S3 path median (range), s |
|---:|---:|---:|
| 100,000 | 4.52 (4.37–5.16) | 4.62 (4.41–6.39) |
| 1,000,000 | 5.30 (4.95–7.03) | 7.05 (6.34–10.42) |

Each path was warmed once, then measured seven times in alternating order.
Process startup and execution are included; setup, resetting the output,
verification and cleanup are excluded. Each run matched the input count,
integer sum and output `HASH_AGG`, including Japanese text and NULL values.
The hash is a fingerprint, not a proof of equality for arbitrary data. Separate
live tests compare all rows in both directions on a smaller fixture.

The machine was Apple M4, arm64, macOS 27.2.1. Both paths used the same
Snowflake Adaptive warehouse (`HOPPIN_TEST_WH`) and an S3 stage in
`ap-northeast-1`. No Standard warehouse size is claimed. The release binary
was built with thin LTO, SHA-256
`7bbc2c408cb9d2d2b7618eeab2acce734af5b08c23c3a85edade8e80988227d1`.
The 100,000-row run used an earlier equivalent harness; the 1,000,000-row run
used `compare_projection.py`. Both used the same binary and generator; raw
samples are in [100k JSON](results-projection-100k-2026-12-19.json) and
[1m JSON](results-projection-1m-2026-12-19.json).

The 100k ranges overlap and do not establish a meaningful improvement. The 1m
median is about 25% lower for this fixture. These results do not measure
memory, CPU or Snowflake credits, do not cover high-width tables, filters,
joins, aggregates or concurrent loads, and do not establish a general speedup.
