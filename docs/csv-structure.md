# Report-style CSV files

English | [Japanese](csv-structure.ja.md)

Some CSV files are printouts: title lines, a header below them, the header
again on every page, a total and a note at the end. `hoppin inspect
--structure` reports this layout without changing anything:

```console
$ hoppin inspect --structure sales.csv
File               sales.csv
Encoding           utf-8
Delimiter          comma (,)
Quote              "
Columns            商品コード, 商品名, 売上
Header             line 4
Data               4 rows, lines 5-9
Title lines        line 1, 2, 3
Repeated header    line 7
Notes below        line 10
Possible total     line 9
```

To read the file that way, save the rules and pass them to `convert`:

```sh
hoppin inspect --structure --structure-out sales.rules.json sales.csv
hoppin convert --structure sales.rules.json --reject left-out.csv sales.csv clean.csv
```

In a pipeline, set `structure` on the `csv-input` step:

```toml
[[steps]]
name = "sales"
type = "csv-input"
file = "sales.csv"
structure = "sales.rules.json"   # or "auto"
skip-total-rows = true           # totals are kept unless you say so
```

Title lines, repeated headers and notes are not rows there. Rows with the wrong
number of fields are rejected rows of the run.

`--structure auto` finds the layout again in every file. A saved rules file
is safer for a monthly job: the header is found by its text, and the run stops
if the file no longer has it.

## What is left out, and what is not

- Title lines above the header, repeated headers, and notes at the end (lines
  with at most one filled cell, which is text) are left out. They are counted,
  and written to `--reject` with the reason. They do not change the exit
  status.
- **Total rows are kept.** They are only reported, as "Possible total".
- A row with the wrong number of fields is rejected, as without
  `--structure`, even at the end of the file.
- A header over two or three rows is joined into one name per column, with
  `_` or `--header-join`.
- Data rows above a header that was moved down are kept.

## Other layouts

- Quotes escaped with `\` inside quoted values are read when that gives more
  rows of one width.
- When nearly every value after a delimiter starts with a space, the spaces are
  left out.
- When none of the usual delimiters fits, a single space is tried as the
  delimiter, then columns lined up with spaces. Aligned columns need a run of
  two or more spaces in most lines; wide (CJK) characters count as two.

The rules file records which of these were used.

## Limits

- `hoppin convert` writes CSV output only.
- Delimiters `,` `;` tab `|` and space, quotes `"` and `'`. Mixed delimiters,
  a quote character that is not escaped, and values over several lines in
  aligned columns are not handled.

## Measurements

[`benchmarks/csvstorm.py`](../benchmarks/csvstorm.py) scores the public
CSVStorm files, and [`benchmarks/ja_reports.py`](../benchmarks/ja_reports.py)
100 generated Japanese reports. The latter are made by the project, so they show
that the listed layouts work, not how often real files are read correctly.
