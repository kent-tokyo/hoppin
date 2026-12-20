# Hop Field Splitter: escaped delimiters

Hop Field Splitter can treat an escaped delimiter as part of the value. For example, with comma as the delimiter and backslash as the escape string, `ACME\, Japan,JPY` becomes `ACME, Japan` and `JPY`. Hoppin imports this mode using Hop's escape handling, including multi-character escape strings and its treatment of trailing empty fragments.

This mode supports string output fields without field IDs, type conversions or per-field trimming. Combining an escape string with an enclosure remains unsupported; these combinations are reported during import. The enclosure-only mode retains quotes as described in `hop-field-split-enclosure.md`.
