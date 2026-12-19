# Shared S3 stage comparison, 100,000 CSV rows, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main `997c8543d381620f54b9459c6e0acb0179a942b8`; main at measurement
time differed only in roadmap documents. Hop 2.20.0 used OpenJDK 21 and
Snowflake JDBC 4.4.2. Both used the same S3 bucket, external stage, target
table and period. The UTF-8 CSV and its generation recipe are described in
`snowflake-2026-12-19.md`. The JSON records its SHA-256, all individual
runs and sampled memory. Each variant ran one warmup and five measured runs
in rotating order. All columns and duplicate counts were compared after each.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop S3 VFS + COPY | 10.547 | 456,474,624 bytes |
| Hoppin | 6.266 | 27,000,832 bytes |

Hop uses separate processes for output, COPY and validation/replacement, hashes
input separately and records a different history schema. Hoppin uses one
process and records its fingerprint. SQL checks and failure behavior differ,
and the Java driver attempted cloud metadata probes. Results therefore compare
these workflows, not fully identical implementations. RSS sampling every 50 ms
can miss peaks and double-count shared pages. Machine load was not physically
isolated and Snowflake credit consumption was not measured.
