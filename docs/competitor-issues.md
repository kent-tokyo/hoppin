# Problems other tools had, checked in Hoppin

[日本語](competitor-issues.ja.md)

In December 2026 the issue trackers of other ETL tools (Apache Hop, dlt, Airbyte, Faucet, Spate, Sling, ingestr and Embulk) were searched for failures that lose or change data, and each one was tried on Hoppin 0.8.20 with real PostgreSQL, MySQL and SQLite, or a local HTTP server. These were found in Hoppin too and fixed in the next version.

| Area | What happened | Now |
|---|---|---|
| `rest-input` | A `Link` header with a comma in the URL, an unquoted `rel` or several headers ended paging early, without an error. | The header is read as RFC 8288 writes it. |
| Databases | MySQL and SQLite binary columns read as text or as `0x...` depending on their bytes, so copies stored the wrong bytes. | Binary columns always read as `0x...` and are written back as bytes. |
| Databases | MySQL `BIT` columns read as control characters. | Read as numbers. |
| Time zones | The bundled time zone rules were from 2025, so `America/Vancouver` was an hour off from November 2026. | Rules from 2026. |
| Incremental loads | A `real` (PostgreSQL) or `float` (MySQL) column read its last row again on every run. | Compared as the value that was read. |
| `json-input` | A number too large for a float became `NaN`, and one too small became `0`. | The digits are kept as text; in a numeric column the row is rejected. |
| Parquet | A database `NUMERIC` without a declared scale stopped the run. | The scale is taken from the first batch of rows. |
| Parquet | An unsigned integer beyond 64 bits was called "not a whole number". | The message says how to cast it. |
| `rest-input`, `http` | `Retry-After: 0` used up the retries at once, a cut-off answer was not retried, a relative next page after a redirect used the wrong address, and non-UTF-8 answers could not be read. | Fixed. |
| Expressions | `zoned_time()` did not read `+00`, and a `cast` of such a value did not say what to do. | Both handled. |
| Schedules | A cron schedule for every hour ran once in the hour repeated at the end of summer time. | It runs both times, as cron does. |

Checked and fine: a run that reads no rows replaces its output files; a database connection lost while reading stops the run and leaves no file; a join on several keys does not mix them up; a CSV column that changes type late keeps its values.

## Second round

A second search covered SeaTunnel, DuckDB (and its Excel extension), Polars, DataX, the Meltano SDK, Kestra, Sling and Redpanda Connect. These were found in Hoppin and fixed.

| Area | What happened | Now |
|---|---|---|
| Expressions | A count or position given as `2.0` became an empty value, without an error. | `2.0` is read as 2; a number too large rejects the row. |
| `csv-input` | A quoted value that was never closed took the rest of the file as one value, with a successful run. | The run stops and names the line. |
| Expressions | In `regex_replace`, `$1x` named a group that does not exist and became empty. | Read as group 1 followed by `x`; a missing group is an error. |
| `json-input` | A key that first appears after row 1000 was left out without a word. | A warning names the keys. |
| `xml-output` | Control characters were written as they are, giving a file XML readers refuse, and line breaks in attributes were lost. | Control characters stop the run; tabs and line breaks are escaped. |
| `parquet-input` | Lists and structs read as `[a, b]` text, a 32-bit `0.1` as `0.10000000149011612`, and two columns of the same name both gave the first one's values. | JSON text, `0.1`, `0x...` for binary, and the second name gets `_1`. |
| Numbers | `.5` was not read as a number. | Read as 0.5. |
| `cast` | `1.0` could not be cast to `integer`. | A value with a zero fraction is accepted. |
| `csv-input` | Excel's first line `sep=;` was read as the header. | It sets the separator. |
| PostgreSQL | Copying stopped on `infinity`, `NaN`, years before 0 or after 9999, and range columns such as `int4range`. | They are copied. MySQL's zero date still stops the run, and the message says what to do. |
| MySQL | Copying a `GEOMETRY` column failed. | Read as `0x...` and written back as bytes. |
| PostgreSQL | Error messages ended with `at line 666`, a line of the server's source code. | Removed. |

Checked and fine: gzip files of several members, CR line ends, UTF-16, duplicate headers, both Excel date systems, large integers written to Excel, duplicate keys in one upsert, empty text against NULL, and sum overflow.
