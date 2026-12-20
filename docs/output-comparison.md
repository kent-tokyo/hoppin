# Comparing outputs

Choose **Compare outputs** in the web UI, select the comparison mode and the before and after files, then choose **Compare**. Files are read in the browser; their contents are not uploaded to Hoppin. Both modes accept UTF-8 files up to 2 MiB each, reject invalid UTF-8 or NUL bytes, and ignore an initial UTF-8 BOM. The first 200 differences are shown; values longer than 500 Unicode characters are shortened on screen but compared in full. Avoid displaying sensitive output on a shared screen.

## Text mode

The default mode compares ordered lines by line number, with at most 100,000 lines per file. CRLF is normalized to LF; a final newline is significant. An inserted line shifts subsequent comparisons. CSV quoting and field structure are not interpreted in this mode.

## CSV / TSV mode

Choose comma or tab as the separator. The first record is the header; its fields must match in the same order before data records can be compared. Both files are fully parsed and validated first, so a malformed data record is reported even if the headers differ. Each file is limited to 100,000 records including the header and 100,000 fields in total. All records must have the same number of fields as the header.

Quoted separators, doubled quotes and quoted line breaks are interpreted as part of field values. Quotes must be well formed. Empty physical lines outside quoted fields are skipped, and the presence of a final record separator does not matter. Line breaks inside quoted fields are preserved. Quoted and unquoted empty fields compare equally. By default, records and fields are compared in order as exact text, without type inference, numeric normalization, sorting or special NULL handling. To compare records independent of order, choose **By key column** and enter its exact header name. The name must occur exactly once in the matching headers; every key must be non-empty and unique within its file. Duplicate or empty keys are rejected, including beyond the first 200 displayed differences. Matched records are compared field by field; a key present in only one file is a missing-record difference. Differences follow before-file order, followed by keys only in the after file. Record numbers refer to the before file, or the after file for records missing before. Both files are parsed and headers compared before key validation. A missing record counts as one difference; other differences are counted per field. Binary files, spreadsheets and other encodings are unsupported.
