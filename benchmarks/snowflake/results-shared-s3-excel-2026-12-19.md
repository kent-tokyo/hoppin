# Shared S3 stage comparison, Excel, 2026-12-19

Apple M4, 16 GB, Snowflake AWS Tokyo, X-Small warehouse. Hoppin was built
from main `997c8543d381620f54b9459c6e0acb0179a942b8`. Hop 2.20.0 used
OpenJDK 21 and Snowflake JDBC 4.4.2. Both used the same S3 bucket, external
stage, target table and period. The XLSX has 100,000 rows on a `Sales` sheet,
all cells written as strings from the CSV described in
`snowflake-2026-12-19.md`, with openpyxl 3.1.2 write-only mode. The JSON
records its SHA-256, each run and sampled memory. Each variant ran one warmup
and five measured runs in rotating order. After each run, all three columns
and duplicate counts were compared against the Hop staging table.

| Variant | Median seconds | Median sampled process-tree RSS |
| --- | ---: | ---: |
| Hop Excel Input + S3 VFS + COPY | 11.078 | 847,790,080 bytes |
| Hoppin | 5.666 | 26,820,608 bytes |

The workbook contains string cells only; it does not exercise formulas,
dates, mixed types or Excel error cells. Hop uses separate processes for
output, COPY and validation/replacement; Hoppin uses one. Hop hashes input
separately and writes a different history record, while Hoppin records its
own fingerprint. SQL checks and failure behavior differ, and the Java driver
attempted cloud metadata probes. Thus this compares the specific workflows,
not fully identical implementations. RSS sampling every 50 ms over process
trees can miss peaks and double-count shared pages. Machine load was not
physically isolated and Snowflake credit consumption was not measured.
