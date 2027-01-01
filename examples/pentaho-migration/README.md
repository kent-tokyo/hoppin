# Pentaho (Kettle) migration

English | [日本語](README.ja.md)

`sales_report.ktr` is a Pentaho transformation: it reads `sales.csv`, keeps rows with an amount above 0, sorts them by store and writes a report.

```sh
hoppin kettle analyze sales_report.ktr    # what converts and what to check
hoppin kettle import sales_report.ktr     # writes sales_report.hoppin.toml next to it
hoppin run sales_report.hoppin.toml       # writes out/sales_report.csv
hoppin compare-csv expected/sales_report.csv out/sales_report.csv
```

The last command prints that the three rows are equal. [expected/sales_report.csv](expected/sales_report.csv) is Hoppin's output, not Pentaho's. For your own transformations, follow the [migration tutorial](../../docs/pentaho-migration-tutorial.md).
