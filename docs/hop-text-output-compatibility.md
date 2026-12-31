# Hop Text File Output compatibility

English | [Japanese](hop-text-output-compatibility.ja.md)

Hop's `TextFileOutput` becomes a CSV output with `hop-compat` enabled. Header and footer, UNIX / DOS / CR / None line endings, a one-byte ASCII enclosure, the end-of-file string and per-column left, right or both trim are carried over. Trim applies only while writing the file and does not change the rows passed to later steps.

Quoting follows the Hop settings and the output column types. Forced quoting applies to text columns and empty values are not quoted. With quoting only when needed, values containing the delimiter or enclosure are quoted, as in Hop, and `enclosure_fix_disabled` is honored. Different NULL strings per column are kept as `null-tokens`. A real value that equals its NULL token is rejected, so the two are never confused.

The header is written with the first data row. With zero rows no footer is written and only the configured end string is appended. Header, enclosure, delimiter and line ending that are missing from the XML take Hop's XML load defaults; an unset line ending uses the platform's.

Some Hop quoting settings produce output that is ambiguous as CSV. `--guard-csv` and `--fallback-policy` turn on `validate-csv`, which rejects rows with unquoted delimiters, quotes or line breaks and ambiguous blank lines. Fallback processing also requires a header, delimiter and enclosure, and no footer or end line. UTF-16 output stops the conversion because BOM handling cannot be guaranteed, as do multi-byte encodings in which delimiter or enclosure bytes can occur inside a character (Windows-31J with commas and double quotes is allowed).

A file name taken from a field ("Accept file name from field") becomes `file-column`: one file per value, with the extension added. A value that is empty or holds `..`, a web address or `${...}` stops the run; relative names are under the pipeline's folder, not the working directory. It cannot be combined with a footer or an end line.

Hoppin stops the import, naming the step and the reason, for settings it cannot reproduce:

- a multi-byte enclosure, unknown line ending, or compression (including the old `zipped`)
- padding, fast dump, splitting by row count, external schema definitions
- unknown trim, format mask, length or precision

The automatic read-back of `hop compare` does not support output without a header, with a footer or end line, without a delimiter, or with per-column NULL strings. Compare such files separately, for example with `compare-csv`. Check the conversion first with `hoppin hop import --dry-run --json`.

This behavior is based on anonymized examples and the public Hop 2.17.0-rc1 implementation. It does not guarantee a match for your definitions, on Windows, or on S3 and Snowflake.
