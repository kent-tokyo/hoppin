# Japanese business data in CP932

English | [日本語](README.ja.md)

`sales_cp932.csv` looks like an export from a Japanese business system: CP932 (Shift_JIS) text with half-width katakana, full-width digits, amounts written as `1,980` or `▲500`, and dates in both the Western and the Japanese era calendar. One row has `未定` (undecided) instead of an amount.

```sh
hoppin inspect sales_cp932.csv       # detects CP932
hoppin run monthly_by_store.toml
```

| Output | Content |
| --- | --- |
| `out/details.csv` | five rows with unified character widths, ISO dates and numeric amounts, as UTF-8 |
| `out/totals.csv` | row count and total per store |
| `out/rejected.csv` | the row that could not be read, with the reason |

The results match the files in [expected/](expected). Excel may show UTF-8 CSV without a byte order mark as garbled text; `hoppin convert out/totals.csv totals.xlsx` makes a workbook instead.
