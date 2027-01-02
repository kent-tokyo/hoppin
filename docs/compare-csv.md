# Comparing CSV outputs

`hoppin compare-csv` compares two CSV files by parsed field values, using UTF-8 by default. It does not modify either file:

```sh
hoppin compare-csv before.csv after.csv
hoppin compare-csv --delimiter tab --json before.tsv after.tsv
```

The files need headers with the same names in the same order. Header differences are reported first; when they differ, data rows are not read or validated. With matching headers, records are compared in order and columns by position. CSV quoting, delimiters, and embedded newlines are parsed, so `"Tokyo"` and `Tokyo` compare equally; quoted and unquoted empty fields also compare equally. Text values are otherwise exact: `1` and `1.0` differ. By default there is no type conversion, Unicode normalization, column remapping, key matching or sorting; `--numeric` and `--key` opt into the rules below. The underlying CSV reader skips blank lines and is not a strict syntax validator.

The command reads records incrementally and retains at most one record from each file plus the report; memory use still depends on the largest record and headers. It counts differing fields and missing records, reporting at most 20 details. Values and column names in details are shortened to 200 Unicode characters, but full values are compared. Text output includes a summary followed by JSON detail lines; `--json` returns one JSON object with counts, details, and truncation flags. Reports can contain data from the files: handle them accordingly. `--summary-only` omits individual differences, keys and values from the report; column names and counts remain visible. JSON also reports `before_rows`, `after_rows`, and per-column NULL count deltas. When headers differ, rows are not read and their totals are `null`.

The default delimiter is comma; `--delimiter tab` selects tab, or supply one ASCII character other than a quote, newline, or NUL. Both files use the same delimiter. Use `--` before file names that start with `-`. Exit status is 0 for equal files, 2 for differences, and 1 for invalid arguments, unreadable files, invalid UTF-8 or incompatible record widths. Errors are written to stderr even with `--json`.

## Compare by key

Use `hoppin compare-csv --key id before.csv after.csv` when row order may differ. Repeat `--key` for a composite key. Every selected header must be unique, and every key component must be nonempty and different from the configured NULL token. Duplicate keys are errors in text mode; JSON mode reports the duplicate rows and does not compare ambiguous keys. Values are compared exactly as text, and unmatched keys count as missing rows.

The command sorts the rows of each file by key. Past 16 MiB a file it does so through temporary files, and removes them on normal completion or a reported error. An abrupt process termination can leave a directory named `hoppin-compare-csv-*` in the system temporary directory. Remove it after confirming the comparison is no longer running. Allow temporary disk space proportional to the inputs. The temporary files and the difference report can contain sensitive data. The CLI compares local files. The web UI can upload both files to the Hoppin server for comparison. Files over 2 MiB use the server automatically, and smaller files can be sent by selecting the server option. The server keeps temporary files until the comparison finishes. An abrupt shutdown may leave them behind.

For files already sorted by their composite key, use `--sorted` with one or
more `--key` options. This streams a merge without writing temporary files:

```sh
hoppin compare-csv --key region --key id --sorted before.csv after.csv
```

Both files must be in ascending lexicographic order by the selected key fields, compared as exact UTF-8 strings (not as numbers or using a locale). Empty and NULL keys and out-of-order keys are errors, including after the other file has ended. Duplicate keys are reported in JSON mode and are errors in text mode. Memory is bounded by the largest records, keys and the capped report; it does not depend on the number of rows. Leave out `--sorted` for unsorted inputs.

`--numeric amount` compares only the named column as a formatted number; other columns, including keys, remain exact text. Repeat the option for additional numeric columns. `--null-token NULL` counts the token per column and treats it as NULL; it does not make an empty value or the string `NULL` special unless configured. `--strict-numeric` requires at least one numeric column and fails if a non-NULL value cannot be parsed, even when the same invalid value appears on both sides. These options work in ordered, keyed and sorted modes. Negative and positive zero compare equally in numeric columns. The numeric parser rejects leading-zero integers such as `00123`; use exact text for codes and validate numeric input formats before enabling strict mode.

## Migration comparison policies

`--before-encoding Windows-31J --after-encoding utf-8` selects each input encoding explicitly. UTF-16LE/BE and other Hoppin encodings are also accepted. Legacy input is decoded incrementally and malformed byte sequences cause an error; no characters are replaced. Input encoding is not guessed. A BOM for the selected Unicode encoding is removed; a Unicode BOM that conflicts with a declared UTF-16 byte order is rejected.

By default `--null-token VALUE` uses one marker for every column on both sides. Repeat `--null-column COLUMN BEFORE AFTER` to override a column with different markers on each side; quote an empty marker as `''` in the shell. `--null-before-column COLUMN TOKEN` and `--null-after-column COLUMN TOKEN` assign a marker to just one side, leaving the other with no NULL marker. `--literal-column COLUMN` makes both sides literal for that column, even when a global marker is set. These options override the global marker for the entire column; repeated or unknown column rules are errors. A NULL on one side never equals a literal on the other, even if their text is identical. A configured NULL key is an error.

`--required-column COLUMN` rejects an empty field or a configured NULL in either input, including rows that lack a matching key; whitespace by itself is not empty. Repeat it for multiple fields. `--ignore-column COLUMN` excludes only that column's values from equality and lists it in `ignored_columns` in JSON and in text output. NULL counts still include ignored fields. Key and numeric columns cannot also be ignored; headers still have to match in order. Repeated, missing or ambiguous column names are errors.

`--min-rows N` fails when either input has fewer than N data rows. If headers differ, the command reports the header difference without reading row counts. `--no-temp-data` prevents the disk-backed keyed mode: use `--sorted` for a streaming keyed comparison, or compare in input order. It avoids Hoppin's temporary files, not operating-system file caches. `--max-details N` limits reported differences to 0–20 without changing the difference count or exit status. It is an output limit; at most 20 details are still retained internally. `--summary-only` takes precedence and removes all details.
