# Hop Field Splitter: enclosed values

Hop Field Splitter can split a text field without treating delimiters inside an enclosure as separators. For example, `ACME,"Tokyo, Japan",JPY` produces three fields. Hoppin retains the enclosure marks, matching Hop's default `HOP_SPLIT_FIELDS_REMOVE_ENCLOSURE=false`. Import warns that Hoppin does not apply that Hop variable; pipelines using the `true` setting need a separate conversion.

The supported enclosed-field mode requires string output fields without IDs, per-field conversions or trimming. Combining an enclosure with an escape string is not yet supported. Unsupported configurations are reported during import. Hop's Field Splitter is not the same as a general CSV reader: trailing empty pieces and unfinished enclosures follow its splitting behavior.
