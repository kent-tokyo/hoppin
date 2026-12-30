# Apache Hop migration

English | [日本語](README.ja.md)

`sales.hpl` is an Apache Hop pipeline: it reads a CSV, keeps rows with an amount of 0 or more in the `sale` and `return` categories, renames two columns, adds one and writes a monthly report.

```sh
hoppin hop analyze sales.hpl       # what converts and what to check
hoppin hop import sales.hpl        # writes sales.hoppin.toml next to it
hoppin run sales.hoppin.toml       # writes out/sales_202612.csv
hoppin compare-csv expected/sales_202612.csv out/sales_202612.csv
```

`analyze` reports `Ready with warnings` with two notes, one about reading CSV and one about quoting in the output. Read them before you move your own pipelines. The last command prints that the two rows are equal.

[expected/sales_202612.csv](expected/sales_202612.csv) is Hoppin's output, not Apache Hop's. To compare with Hop itself, run the same `.hpl` in Hop and use `compare-csv` on the two files, as in the [migration tutorial](../../docs/hop-migration-tutorial.md).
