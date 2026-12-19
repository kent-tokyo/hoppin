# Snowflake load measurements, 2026-12-19

Measured on an Apple M4 Mac with 16 GB RAM, Snowflake AWS Tokyo and a running
X-Small warehouse. Hoppin was built in release mode from main at `51679dd`
and from this change. Apache Hop 2.20.0 ran on OpenJDK 21 with a 2 GiB heap
and Snowflake JDBC 4.4.2.

The UTF-8 CSV has three columns, PERIOD, DESCRIPTION and AMOUNT. The 100,000
rows alternate amounts 12.50 and -2.25 and use month 202612 with Japanese
descriptions. The one-million and ten-million row inputs repeat those rows
10 and 100 times. The XLSX contains the same 100,000 rows as strings on one
sheet. Files were split at 500,000 rows. All times below are wall-clock
seconds including application startup, reported as the median of five runs.

| Input | Hoppin main | Hoppin changed | Hop |
| --- | ---: | ---: | ---: |
| CSV 100,000 | 5.51 | 5.90 | 12.01 |
| CSV 1,000,000 | 7.34 | 7.01 | 10.99 |
| CSV 10,000,000 | 21.07 | 17.52 | 25.64 |
| XLSX 100,000 | 5.49 | 5.58 | 12.91 |

The before and after Hoppin runs alternated. Hop runs were collected separately.
Hoppin loaded through an S3 external stage and performed a period replacement,
source and destination total checks, row-count checks and load-history
recording. Hop read the same files and loaded a separate table using the
Snowflake Bulk Loader, JDBC PUT to the Snowflake user stage and COPY, with
table truncation before each run. Hop did not perform the same period checks,
history recording or transactional replacement. The two columns therefore
measure different workloads and do not establish a same-semantics speed ratio.
Both resulting tables held 10,000,000 rows totalling 51,250,000 for the
10-million CSV, and 100,000 rows totalling 512,500 for the XLSX.

The individual 10-million-row Hoppin times, in alternating order, were
22.16 / 17.52, 21.42 / 18.01, 21.07 / 17.29, 20.77 / 16.40 and
20.94 / 17.89 seconds, before / after. The 10-million-row Hop runs were
26.31, 28.89, 24.98, 25.04 and 25.64 seconds. No stage-by-stage timing,
peak memory, equivalent transactional Hop pipeline or physical network
isolation was measured in this run.

Generate the CSV inputs with Python 3:

```python
import csv

with open("sales_202612.csv", "w", encoding="utf-8", newline="") as output:
    writer = csv.writer(output)
    writer.writerow(["PERIOD", "DESCRIPTION", "AMOUNT"])
    for row in range(100_000):
        writer.writerow(["202612", f"商品 {row:06d}", "-2.25" if row % 2 else "12.50"])

with open("sales_202612.csv", "rb") as source:
    header = source.readline()
    body = source.read()
for name, repeat in [("million_202612.csv", 10), ("tenmillion_202612.csv", 100)]:
    with open(name, "wb") as output:
        output.write(header)
        for _ in range(repeat):
            output.write(body)
```

The XLSX was generated from `sales_202612.csv` with openpyxl 3.1.2 in
write-only mode, writing each CSV field as a string. For Hoppin, use
`replace --execute --table DB.SCHEMA.TABLE --month-column PERIOD
--columns PERIOD,DESCRIPTION,AMOUNT --sum-columns AMOUNT --period 202612`
with `--stage` and `--stage-url` for the external stage. Hop used CSV File
Input or Microsoft Excel Input, followed by Snowflake Bulk Loader with
`truncate`, 500,000 rows per file and `on_error=abort`.
