# fixtures/excel/

Workbooks for the Excel reader tests
(`crates/hoppin-excel/tests/fixtures.rs`, which holds the expected values).
The cases are numbered as in [docs/excel-compat.md](../../docs/excel-compat.md).

| File | Case | How it was made |
|---|---|---|
| `ja_basic.xlsx` / `.xls` / `.ods` | Japanese sales sheet: IBM extension kanji (髙, 﨑), ①, era formats in column G | `sales()` in `generate.py`, opened and saved by LibreOffice 7 (which drops the gannen format of G2) |
| `date1904.xlsx` | #11: 1904 date system | `generate.py` |
| `cjk_dates.xlsx` | #9: Japanese era, Chinese and Korean date formats | `generate.py` |
| `report_layout.xlsx` | Title rows above the header, a text column with leading zeros, a total row | `generate.py` |
| `strict.xlsx` | #3: Strict OOXML namespaces | `generate.py` (rewrite of `ja_basic.xlsx`) |
| `phonetic.xlsx` | #10: furigana in shared strings | `generate.py` (rewrite) |
| `tool_quirks_*.xlsx` | #12: no cell references, absolute part paths, part name case | `generate.py` (rewrites) |
| `merged_layout.xlsx` / `.xls` | Two-row header with merged headings, merged region names, a hidden row and column, formulas saved with values | `merged_layout()` in `generate.py` (xlsxwriter); `.xls` by `soffice --headless --convert-to xls` |
| `monthly_sheets.xlsx` | One sheet per month with the same columns, an empty sheet, a sheet with other columns | `generate.py` |
| `two_tables.xlsx` | Two tables side by side under a title, with a total row | `two_tables()` in `generate.py` |
| `zero_padded.xlsx` | Whole numbers with the format `000000` (codes with leading zeros), one longer than the format | `generate.py` |
| `high_ratio.xlsx` | #7: compression ratio above POI's zip-bomb limit | `generate.py` |
| `fake_html.xls`, `fake_spreadsheetml.xls`, `fake_csv_sjis.xls` | #13-15: `.xls` files that are HTML, SpreadsheetML 2003 and Shift_JIS CSV | `generate.py` |
| `encrypted_agile.xlsx` | #8: password `hoppin` (agile encryption) | `msoffcrypto-tool -e -p hoppin ja_basic.xlsx encrypted_agile.xlsx` |
| `encrypted_rc4.xls` | `.xls` encrypted with RC4, password `hoppin` (Japanese content of `ja_basic.xls`) | LibreOffice 7 through UNO: `storeToURL` with `FilterName=MS Excel 97`, `Password=hoppin` |
| `poi_password.xls` | RC4, password `password` | Apache POI `password.xls` |
| `poi_35897-type4.xls` | RC4 CryptoAPI, password `freedom` | Apache POI `35897-type4.xls` |
| `poi_xor-encryption-abc.xls` | XOR obfuscation (not supported; must give a clear error) | Apache POI `xor-encryption-abc.xls` |
| `poi_testEXCEL_95.xls` | #1: Excel 95 (BIFF5) | Apache POI `test-data/spreadsheet/testEXCEL_95.xls` |
| `poi_testEXCEL_4.xls` | #2: Excel 4 (BIFF4), must give a clear error | Apache POI `testEXCEL_4.xls` |
| `poi_testVarious.xlsb` | #4: binary workbook | Apache POI `testVarious.xlsb` |
| `poi_Simple.xlsb` | #4: `.xlsb` from Excel 2007 Beta 2 with an extra field in its sheet records (Calamine fails) | Apache POI `Simple.xlsb` |
| `poi_sample.strict.xlsx` | #3: Strict OOXML saved by Excel | Apache POI `sample.strict.xlsx` |
| `poi_51519.xlsx` | #10: Japanese text with furigana | Apache POI `51519.xlsx` |
| `real-world.toml` | Public files from the web, not committed | Downloaded on demand; see the file |

Files named `poi_*` come from the Apache POI test data under the Apache
License 2.0; see [NOTICE](NOTICE).

To rebuild the generated files: `cd fixtures/excel && python3 generate.py`
(needs openpyxl and xlsxwriter). It starts from the committed `ja_basic.xlsx`.
