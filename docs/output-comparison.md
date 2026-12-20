# Comparing text outputs

Choose **Compare outputs** in the web UI, select the before and after files, and choose **Compare**. The files are read in the browser; their contents are not uploaded to Hoppin. Differences are counted by line number, with the first 200 shown. Values longer than 500 characters are shortened on screen; the full lines are used for comparison.

The comparison accepts UTF-8 text up to 2 MiB and 100,000 lines per file. Invalid UTF-8 and files containing a NUL byte are rejected. A UTF-8 BOM at the start is ignored, CRLF is normalized to LF, and a final newline is significant. The comparison is ordered and textual: an inserted line shifts all subsequent line numbers, and CSV quoting, field types, row order, and numeric formats are not interpreted. Binary files, spreadsheets, other encodings, and semantic table comparison are outside its scope. Avoid putting secrets in output files shown on a shared screen.
