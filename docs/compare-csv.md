# Comparing CSV outputs

`hoppin compare-csv` compares two UTF-8 CSV files by parsed field values. It does not modify either file:

```sh
hoppin compare-csv before.csv after.csv
hoppin compare-csv --delimiter tab --json before.tsv after.tsv
```

The files need headers with the same names in the same order. Header differences are reported first; when they differ, data rows are not read or validated. With matching headers, records are compared in order and columns by position. CSV quoting, delimiters, and embedded newlines are parsed, so `"Tokyo"` and `Tokyo` compare equally; quoted and unquoted empty fields also compare equally. Text values are otherwise exact: `1` and `1.0` differ. No type conversion, Unicode normalization, column remapping, key matching or sorting is performed. The underlying CSV reader skips blank lines and is not a strict syntax validator.

The command reads records incrementally and retains at most one record from each file plus the report; memory use still depends on the largest record and headers. It counts differing fields and missing records, reporting at most 20 details. Values and column names in details are shortened to 200 Unicode characters, but full values are compared. Text output includes a summary followed by JSON detail lines; `--json` returns one JSON object with counts, details, and truncation flags. Reports can contain data from the files: handle them accordingly.

The default delimiter is comma; `--delimiter tab` selects tab, or supply one ASCII character other than a quote, newline, or NUL. Both files use the same delimiter. Use `--` before file names that start with `-`. Exit status is 0 for equal files, 2 for differences, and 1 for invalid arguments, unreadable files, invalid UTF-8 or incompatible record widths. Errors are written to stderr even with `--json`.

## Compare by key

Use `hoppin compare-csv --key id before.csv after.csv` when row order may differ. Repeat `--key` for a composite key. Every selected header must be unique, and every key component must be nonempty. Duplicate keys in either file are errors. Values are compared exactly as text, and unmatched keys count as missing rows.

The command builds a temporary disk-backed SQLite index and removes it on normal completion or a reported error. An abrupt process termination can leave a directory named `hoppin-compare-csv-*` in the system temporary directory. Remove it after confirming the comparison is no longer running. Allow temporary disk space proportional to the inputs. The temporary index and the difference report can contain sensitive data. The CLI compares local files. The web UI can upload both files to the Hoppin server for comparison. Files over 2 MiB use the server automatically, and smaller files can be sent by selecting the server option. The server keeps temporary files until the comparison finishes. An abrupt shutdown may leave them behind.

For files already sorted by their composite key, use `--sorted` with one or
more `--key` options. This streams a merge without building a temporary index:

```sh
hoppin compare-csv --key region --key id --sorted before.csv after.csv
```

Both files must be in strictly ascending lexicographic order by the selected
key fields, compared as exact UTF-8 strings (not as numbers or using a locale).
Every component must be nonempty. An out-of-order or duplicate key is an error,
including after all rows from the other file have been consumed. Memory is
bounded by the largest records, keys and the capped report; it does not depend
on the number of rows. Use the default indexed mode for unsorted inputs. `--sorted` cannot be combined with `--numeric` or `--null-token`.
