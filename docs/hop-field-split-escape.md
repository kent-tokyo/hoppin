# Hop Field Splitter: escaped delimiters

Hop Field Splitter can treat an escaped delimiter as part of the value. For example, with comma as the delimiter and backslash as the escape string, `ACME\, Japan,JPY` becomes `ACME, Japan` and `JPY`. Hoppin imports this mode using Hop's escape handling, including multi-character escape strings and its treatment of trailing empty fragments.

This mode supports string output fields without field IDs, type conversions or per-field trimming. The enclosure-only mode retains quotes as described in `hop-field-split-enclosure.md`.

When enclosure and escape are both set, Hoppin follows Hop’s chunk handling: escape processing is applied only to chunks containing the enclosure. Some escaped or unfinished combinations can therefore have unexpected results or fail; verify the source data rather than assuming general CSV quoting rules.
