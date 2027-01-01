# Finding the tables on a sheet

English | [Japanese](excel-tables.ja.md)

A report sheet often holds several tables with a title above them.
`hoppin inspect --tables` lists each one:

```console
$ hoppin inspect --tables report.xlsx
File   report.xlsx
Sheet  S
Table 1  A3:C6  4 rows x 3 columns  商品, 数量, 売上
         possible total: A6:C6
Table 2  E3:F5  3 rows x 2 columns  支店, 売上
Text   A1  12月営業報告
```

Read one with its range:

```sh
hoppin convert --range E3:F5 report.xlsx branches.csv
```

- Tables are separated by empty rows and empty columns. One empty row inside
  a table is bridged when the same columns continue with numbers or dates.
- Rows that look like totals are reported and stay part of the table.
- Cell borders and colors are not used. Two tables that touch are read as one.
- `--sheet` and `--merged` apply. Sheets with more than 2,000,000 filled cells
  are not searched.

In the web UI (`hoppin serve`), a sheet with two or more tables lists them
above the sheet; choose one to read its range.
