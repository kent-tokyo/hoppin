# Excel compatibility: files Apache POI can't read

[日本語](excel-compat.ja.md)

This page is the study made before the reader was written. Since then, Hoppin reads `.xlsx` and `.xlsm` with [elixcee](https://github.com/kent-tokyo/elixcee); `.xls`, `.xlsb` and `.ods` still use Calamine.

Apache Hop reads Excel through Apache POI (Microsoft Excel input / Excel writer). Hoppin's Excel reader (0.2.0, `hoppin-excel`) is built on [Calamine](https://github.com/tafia/calamine). This page lists the files POI (and so Hop) fails on or handles badly, whether Calamine handles them, and what Hoppin has to add on top. Every row of the results table was run, not just read about, except where it says otherwise.

## Summary

Hoppin can read these files, which Hop can't:

- **Excel 5.0 / 95 (BIFF5) `.xls`**: POI refuses them outright. Calamine reads them and decodes text with the file's code page.
- **Strict OOXML `.xlsx`** (Excel's "Strict Open XML Spreadsheet"): POI refuses them in both of Hop's engines. Calamine reads them.
- **`.xlsb` binary workbooks**: POI refuses them. Calamine reads them.
- **Japanese era date formats** (`ggge"年"m"月"d"日"`, `[$-411]…`): POI returns the serial number `43586` instead of a date. Calamine returns a date in most cases. Hoppin adds a classifier for the rest.
- **Large `.xlsx`**: POI's in-memory reader (Hop's default engine) needs more than 4 GB of heap for 8 million cells. Calamine's cell reader reads the same file with 23 MB.
- **Highly compressible sheets**: POI stops with "Zip bomb detected" when a part compresses below 1 %. Calamine reads them. Hoppin adds its own limits instead of a ratio check.
- **`.xls` files that aren't Excel** (an HTML table, SpreadsheetML 2003 XML, or Shift_JIS CSV saved with an `.xls` extension, common in exports from Japanese business systems): POI and Calamine both fail. Hoppin will detect the real content and read it.

Hoppin has to add one thing to match Hop: **password-protected workbooks**. Hop decrypts them with a password. Calamine detects them and stops.

## How this was tested

- **POI 6.0.0**: the version on Hop's `main` branch ([`lib/pom.xml`](https://github.com/apache/hop/blob/main/lib/pom.xml)). It was tested in two modes, matching Hop's two Excel engines:
  - *usermodel*: `WorkbookFactory.create(file, password, readOnly)`, used by Hop's default "Excel XLSX, XLS" engine. Dates are detected with `DateUtil.isCellDateFormatted`.
  - *streaming*: `XSSFReader` + `XSSFReader.getSharedStringsTable()` + SAX, which is what Hop's "Excel XLSX (Streaming)" engine does ([`StaxPoiSheet.java`](https://github.com/apache/hop/blob/main/plugins/transforms/excel/src/main/java/org/apache/hop/pipeline/transforms/excelinput/staxpoi/StaxPoiSheet.java)).
- **Calamine 0.40.0** (latest on crates.io, 2026-12), with `open_workbook_auto` + `worksheet_range`, and `Xlsx::worksheet_cells_reader` for streaming.
- **Files**: Japanese sample workbooks generated with LibreOffice / openpyxl and then edited at the XML level, plus old-format samples from POI's own [`test-data/spreadsheet`](https://github.com/apache/poi/tree/trunk/test-data/spreadsheet) (Apache-2.0).
- **Machine**: 4-core Linux cloud container with 15 GB RAM. Timings are only for comparing readers with each other. The project's performance baseline is the Mac M4 16 GB.

## Results

✅ reads correctly · ⚠️ reads, but values are wrong or need extra handling · ❌ fails

| # | Case | POI usermodel (Hop default) | POI streaming (Hop streaming) | Calamine 0.40 | What Hoppin needs |
|---|---|---|---|---|---|
| 1 | Excel 5.0/95 `.xls` (BIFF5) | ❌ `OldExcelFormatException: … POI only supports BIFF8` | ❌ (xlsx only) | ✅ (uses the `CODEPAGE` record; `force_codepage` override) | A code page option (CP932 / CP936 / CP949 / CP950) for files with a wrong or missing `CODEPAGE` record; a CJK BIFF5 fixture |
| 2 | Excel 2.x–4.0 worksheet (BIFF2–4, not in an OLE container) | ❌ `unsupported file type: BIFF4` | ❌ | ❌ `Invalid CFB file` | Low priority: a clear error message; a reader only if users have such files |
| 3 | Strict OOXML `.xlsx` | ❌ `Strict OOXML isn't currently supported` ([bug 57699](https://bz.apache.org/bugzilla/show_bug.cgi?id=57699)) | ❌ same | ✅ (generated file and POI's `sample.strict.xlsx`) | Fixture and test only |
| 4 | `.xlsb` | ❌ `XLSBUnsupportedException` | ❌ | ⚠️ `testVarious.xlsb` ✅, POI's `Simple.xlsb` ❌ `Unrecognized sheet relationship id` | Investigate `Simple.xlsb` and fix upstream in Calamine |
| 5 | `.ods` | ❌ (Hop uses a separate ODFDOM engine) | ❌ | ⚠️ dates come back as ISO strings (`DateTimeIso`) | Convert ISO dates to date / timestamp columns |
| 6 | Large `.xlsx`: 1,000,000 rows × 8 columns, 200,000 shared strings, 59 MB | ❌ OOM at `-Xmx2g` and `-Xmx4g`; ✅ at `-Xmx8g` (4.7 GB heap, 32 s) | ✅ 116 MB heap, 22 s | ✅ `worksheet_range`: 572 MB, 5.3 s; ✅ cell reader: **23 MB, 5.1 s** | Use the streaming cell reader and emit Arrow record batches |
| 7 | Highly compressible part (compressed to 0.35 % of its size: formatted empty cells) | ❌ `Zip bomb detected!` (`ZipSecureFile` min inflate ratio 1 %) | ❌ same | ✅ | Hoppin's own limits (maximum uncompressed size / cell count, configurable) with a clear error, instead of a ratio check |
| 8 | Password-encrypted `.xlsx` (Agile) | ✅ with the password (Hop has a password field) | ✅ (decrypts the whole file first) | ❌ `Workbook is password protected` (also detected for `.xls`, `.xlsb`, `.ods`) | **Gap compared with Hop**: decryption (Agile / Standard for xlsx, RC4 / CryptoAPI for xls), password from an option or an environment variable |
| 9 | Japanese era date formats `ggge"年"m"月"d"日"`, `[$-411]ggge…` | ⚠️ not detected as a date; returns `43586` | ⚠️ same (`DateUtil.isADateFormat`) | ✅ | — |
| 9b | Era format with the first-year (元年) locale code `[$-1030411]ggge…` (as written by LibreOffice) | ⚠️ `43586` | ⚠️ | ⚠️ `43586` | Hoppin's own date-format classifier: LCID / calendar prefixes, `g` / `e` / `r` tokens, `[DBNum…]`; send it upstream |
| 9c | `yyyy"年"m"月"d"日"` | ✅ | ✅ | ✅ | — |
| 10 | Furigana (`rPh` phonetic runs) in shared strings | ✅ | ✅ (`SharedStringsTable`) | ✅ (skips `rPh`) | Keep furigana out of values. Note: POI's `ReadOnlySharedStringsTable` (used by `XLSX2CSV` and many POI-based tools) includes it by default: `得意先 トクイサキ` |
| 11 | 1904 date system | ✅ | ⚠️ not handled; calls `DateUtil.getJavaDate(value, tz)` without the 1904 flag (found by reading the source, not run), so dates would be off by 1,462 days | ✅ | Fixture and test only |
| 12 | Files from other tools: cells without `r` references, absolute paths in relationships, part names in different letter case | ✅ | ✅ | ✅ | Fixture and test only |
| 13 | `.xls` that is really an HTML table (Shift_JIS) | ❌ `unsupported file type: HTML` | ❌ | ❌ `Invalid CFB file` | Detect the content and read the HTML table with encoding detection |
| 14 | `.xls` that is really SpreadsheetML 2003 XML | ❌ `unsupported file type: XML` | ❌ | ❌ | A small SpreadsheetML 2003 reader |
| 15 | `.xls` that is really CSV / TSV (CP932) | ❌ `unsupported file type: UNKNOWN` | ❌ | ❌ | Detect the content and pass it to `hoppin-csv` (encoding detection from 0.1.0) |

Not run, known from POI's documentation: POI has more safety limits that stop valid but large files: the maximum size of a single record or allocation (`IOUtils.setByteArrayMaxOverride`, `setMaxRecordLength`), the maximum text size (`ZipSecureFile.setMaxTextSize`, about 10 million characters), and the maximum entry size. See [POI configuration](https://poi.apache.org/components/configuration.html) and [an example from a product built on POI 5.2.3](https://document.intra-mart.jp/library/iap/public/setup/iap_setup_guide/texts/appendix/apache_poi_523.html).

## What Hoppin adds on top of Calamine

In priority order for 0.2.0:

1. **Streaming reader**: read through `worksheet_cells_reader`, not whole ranges, so memory stays flat on large sheets (#6). Output is Arrow record batches.
2. **Password-protected workbooks** (#8): the one gap compared with Hop. Decrypt before Calamine opens the file. Candidates: the `office-crypto` crate, or our own implementation of MS-OFFCRYPTO Agile / Standard (xlsx) and RC4 / CryptoAPI (xls). Password from `--password-env` / settings, never on the command line in plain text.
3. **Date detection for CJK formats** (#9b): our own classifier for number formats: era tokens, LCID and calendar prefixes (`[$-411]`, `[$-1030411]`), `[DBNum1-3]`, Chinese / Korean date literals (`年月日`, `년월일`). Contribute the fix to Calamine.
4. **Content detection for `.xls` files that aren't Excel** (#13–15): check the first bytes (OLE / zip / `<html` / `<?xml` + `urn:schemas-microsoft-com:office:spreadsheet` / text) and pass the file to the matching reader. CSV goes through `hoppin-csv`.
5. **Code page option for old `.xls`** (#1): `--xls-codepage 932`, passed to Calamine's `force_codepage`.
6. **Own safety limits** (#7): maximum uncompressed size and cell count, configurable, with an error message that names the limit and the setting.
7. **Normalize values from every format**: ODS ISO dates (#5), the 1904 date system (#11), furigana kept out of values (#10).
8. **Upstream**: report and fix Calamine's failure on `Simple.xlsb` (#4). Done in Hoppin: the file was written by Excel 2007 Beta 2, whose `BrtBundleSh` records have an extra 4-byte field before the relationship id; Hoppin rewrites those records in a copy of the package in memory (`xlsbfix.rs`) when Calamine reports "Unrecognized sheet relationship id". Not reported upstream yet.

Later (not 0.2.0): BIFF2–4 worksheets (#2), furigana as a separate column (useful for sorting Japanese names).

Writing Excel is done: `.xlsx` output (`hoppin convert … out.xlsx` and the engine's `XlsxSink`) uses elixcee's streaming writer, with real date cells, a bold frozen header with a filter, column widths that count CJK characters as double, and a CJK default font chosen from `--lang` or the column names.

### Status

Implemented in `hoppin-excel` (`hoppin inspect` reads spreadsheets): items 1 (rows, not Arrow batches yet; `.xls` and `.ods` are read as whole ranges), 3, 4, 5, 6 (cell-count limit `--max-cells`) and 7. Item 2 for `.xlsx` / `.xlsm` / `.xlsb` (agile and standard encryption, through the `office-crypto` crate; the password comes from `--password-env VAR`; the decrypted package is held in memory); and for `.xls` (RC4 and RC4 CryptoAPI, decrypted by Hoppin's own code in `xlscrypt.rs`; files protected with Excel's default password `VelvetSweatshop` open without one; XOR obfuscation gives a clear error). Not yet: 8.

Found while implementing: Calamine 0.40 reads the `FORMAT` records of Excel 95 (BIFF5) files with a 16-bit length where BIFF5 uses an 8-bit one, so the format string is cut and plain numbers come back as dates (POI's `testEXCEL_95.xls`: 1, 2, 3 read as 1900-01-01, 1900-01-02, ...). Calamine also doesn't say which format a `.xls` cell uses. Hoppin therefore reads the `FORMAT`, `XF` and cell records of `.xls` files itself and decides date or number per cell with its own classifier, which also makes Japanese era formats in `.xls` files read as dates. Reported as [tafia/calamine#870](https://github.com/tafia/calamine/issues/870), with a fix proposed in [tafia/calamine#873](https://github.com/tafia/calamine/pull/873).

Layout options (all formats unless noted): `--header-rows N` joins several header rows into one name (`売上_数量`), `--data-start N` skips rows above the data, `--range B3:F200` reads only those cells (`B3:F` down to the last row, `A:F` whole columns; the header is looked for inside the range and row numbers stay those of the sheet), `--merged fill` copies each merged range's value into all its cells, and `--skip-hidden` leaves out hidden rows and columns. Merged ranges and hidden rows come from the worksheet XML for `.xlsx` (one extra pass over the sheet, without cell values) and from the `MERGEDCELLS`, `ROW` and `COLINFO` records for `.xls`; `.xlsb` and `.ods` give a clear error for these two options. Formula cells are read with the value saved in the file, as POI does; `hoppin inspect` counts formula cells saved without a value (files written by tools that don't calculate, such as openpyxl), which read as empty. `.xls`, `.ods` and encrypted workbooks are read whole, so they are refused with a clear message when the estimated memory is above `--max-memory` (default 2 GB); `.xlsx` and `.xlsb` are streamed and not limited.

## Fixtures plan

Directory: `fixtures/excel/`. The expected values (sheet names, headers, cell values and errors) are in `crates/hoppin-excel/tests/fixtures.rs`; `fixtures/excel/README.md` says how each file was made.

| Fixture | Case | Source |
|---|---|---|
| `ja_basic.xlsx` / `ja_basic.xls` / `ja_basic.ods` | Japanese headers and values, including IBM extension kanji (髙, 﨑) and ① | Generated (LibreOffice / openpyxl) |
| `ja_era_dates.xlsx` | #9, #9b, #9c: `ggge`, `[$-411]`, `[$-1030411]`, `[DBNum1]`, `yyyy年m月d日` | Generated |
| `zh_ko_dates.xlsx` | Chinese / Korean date formats and LCIDs (`[$-804]`, `[$-404]`, `[$-412]`) | Generated |
| `date1904.xlsx` | #11 | Generated |
| `strict.xlsx` | #3 | Generated (namespace rewrite) + POI `sample.strict.xlsx` |
| `phonetic.xlsx` | #10 | Generated + POI `51519.xlsx` |
| `tool_quirks_*.xlsx` | #12: no `r` references, absolute relationship paths, part names in a different letter case | Generated |
| `high_ratio.xlsx` | #7 | Generated (small enough to commit: 36 KB compressed) |
| `encrypted_agile.xlsx` / `encrypted_rc4.xls` | #8, password `hoppin` | Generated (`msoffcrypto-tool`) |
| `biff5_*.xls` | #1, including a CP932 file | POI `testEXCEL_95.xls`; a real Japanese Excel 95 file is needed (see below) |
| `biff4.xls` | #2 (error message test) | POI `testEXCEL_4.xls` |
| `*.xlsb` | #4 | POI `testVarious.xlsb`, `Simple.xlsb` |
| `fake_html.xls` / `fake_spreadsheetml.xls` / `fake_csv_sjis.xls` | #13–15 | Generated |
| `large.xlsx` (1,000,000 × 8) | #6, memory limit test | Generated by a script at test time; not committed |

Rules:

- Files taken from POI keep their names and are listed in `fixtures/excel/NOTICE` (Apache-2.0).
- Generated files come from one script (`fixtures/excel/generate.py`) so they can be rebuilt. Generated files over 1 MB are not committed.
- Real business files are used only after anonymization, with the owner's permission.
- The large-file test runs in its own CI job on `main` (not on every PR) and fails if peak memory goes over a set limit.

### Real-world files

Public files found on the web are listed in [`fixtures/excel/real-world.toml`](../fixtures/excel/real-world.toml) with their URL, SHA-256, license and attribution. They are not committed: tests download them on demand with `HOPPIN_REAL_FIXTURES=1`, check the hash, and cache them under `target/real-fixtures/`. Only files whose license allows reuse are listed. Run them with `HOPPIN_REAL_FIXTURES=1 cargo test -p hoppin-excel --test real_world`.

| File | Real format | Case | License |
|---|---|---|---|
| Ministry of Health, Labour and Welfare, 1998 vital statistics ([page](https://www.mhlw.go.jp/www1/toukei/10nenfix_8/mokuji-k.html), `dl.xls`, 157 KB) | Excel 5.0/95 (BIFF5), `CODEPAGE` = 932 | #1 | PDL1.0 (compatible with CC BY 4.0) |

Old Japanese government statistics pages (around 1998–2000) are a good source of BIFF5 files. The format was checked from the file's bytes (OLE stream named `Book`, not `Workbook`).

No public `.xls` that is really HTML was found yet; those come mostly from internal business systems. Such files are reported by users of other tools too, for example [a file no KNIME reader could read](https://forum.knime.com/t/html-file-to-be-read-on-excel-reader/89481) and [xlrd's "Expected BOF record" error](https://www.python.org/pipermail/python-list/2021-September/903932.html). Cases #13–15 use generated files until a real one with a reusable license turns up.

## Sources

- Apache Hop: [Microsoft Excel input](https://hop.apache.org/manual/next/pipeline/transforms/excelinput.html) (engines, password handling), [`lib/pom.xml`](https://github.com/apache/hop/blob/main/lib/pom.xml) (POI 6.0.0), [`StaxPoiSheet.java`](https://github.com/apache/hop/blob/main/plugins/transforms/excel/src/main/java/org/apache/hop/pipeline/transforms/excelinput/staxpoi/StaxPoiSheet.java)
- Apache POI: [FAQ](https://poi.apache.org/help/faq) (only BIFF8 supported), [configuration and limits](https://poi.apache.org/components/configuration.html), [bug 57699 (Strict OOXML)](https://bz.apache.org/bugzilla/show_bug.cgi?id=57699), [bug 58499 (zip bomb false positive)](https://bz.apache.org/bugzilla/show_bug.cgi?id=58499), [test-data](https://github.com/apache/poi/tree/trunk/test-data/spreadsheet)
- Calamine: [README 0.36](https://docs.rs/crate/calamine/0.36.1/source/README.md) (formats, encrypted parts not supported), source of 0.40.0 (`xls.rs` BIFF2–5 and `CODEPAGE`, password detection in each format, `rPh` skipped in `xlsx`)
