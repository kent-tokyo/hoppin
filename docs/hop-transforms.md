# Behavior of imported Hop transforms

English | [Japanese](hop-transforms.ja.md)

What `hoppin hop import` keeps of particular Apache Hop transforms, and where results can differ. For the import itself, see [Moving from Apache Hop](hop-migration.md).

- **Input**: [Hop CSV Input: enclosure](#hop-csv-input-enclosure), [Hop Excel Input: sheet start position](#hop-excel-input-sheet-start-position), [Hop input files in subfolders](#hop-input-files-in-subfolders)
- **Rows and conditions**: [Hop filter condition order](#hop-filter-condition-order), [Hop Sort Rows: unique keys](#hop-sort-rows-unique-keys), [Hop Unique Rows: case-insensitive keys](#hop-unique-rows-case-insensitive-keys), [Hop Data Validator: forbidden prefixes and suffixes](#hop-data-validator-forbidden-prefixes-and-suffixes)
- **Values and strings**: [Hop Calculator: date differences](#hop-calculator-date-differences), [Hop Coalesce: empty strings](#hop-coalesce-empty-strings), [Hop If Null: replacement by type](#hop-if-null-replacement-by-type), [Hop Number Range](#hop-number-range), [Hop Replace in String: whitespace in search text](#hop-replace-in-string-whitespace-in-search-text), [Hop Set Value Constant](#hop-set-value-constant), [Hop Set Value Field](#hop-set-value-field), [Hop String Operations: padding](#hop-string-operations-padding), [Hop Value Mapper: whitespace in mappings](#hop-value-mapper-whitespace-in-mappings)
- **Splitting fields and rows**: [Hop Field Splitter: enclosed values](#hop-field-splitter-enclosed-values), [Hop Field Splitter: escaped delimiters](#hop-field-splitter-escaped-delimiters), [Hop Split Field to Rows: numbering](#hop-split-field-to-rows-numbering)
- **Grouping and reshaping**: [Hop Row Denormaliser: group boundaries](#hop-row-denormaliser-group-boundaries), [Hop Flattener](#hop-flattener), [Hop Group By: include all rows](#hop-group-by-include-all-rows), [Hop Group By: ignored aggregation rows](#hop-group-by-ignored-aggregation-rows), [Hop Repeat Fields: indicated values](#hop-repeat-fields-indicated-values)

## Input

### Hop CSV Input: enclosure

Hoppin imports the `enclosure` setting of Hop CSV Input. An absent setting uses a double quote, an empty setting disables quoted fields, and a single ASCII character uses that character as the enclosure. For example, a single quote lets `'ACME, Japan'` be read as one field. Doubled enclosure characters are interpreted as a literal enclosure in the value.

In a Hoppin pipeline, `enclosure = ""` disables quoting. The setting can contain a variable resolved at execution. Non-ASCII or multiple-character enclosures stop the import or run rather than silently using a double quote. Text File Input and other Hop CSV options retain their existing behavior; differences in NULL markers, newlines, formats and malformed rows still need source-data verification.

### Hop Excel Input: sheet start position

Hoppin imports the selected Hop sheet's `startrow` and `startcol` as an open-ended Excel range. Hop uses zero-based offsets: row 3 and column 1 start at cell B4. When the header option is enabled, B4 is read as the header and data begins afterward; without a header, B4 is the first data row. Negative, invalid and out-of-range offsets stop the import rather than silently changing the starting position.

This improvement preserves the start position only. Hop's field metadata, number and date formats, limits and stopping at an empty row are not fully reproduced by the existing Excel importer. In particular, Hoppin may read rows after a blank row and use worksheet headers for column names. Verify columns and record counts against the original workbook when migrating.

### Hop input files in subfolders

For a Hop text, Excel, JSON, YAML or XML file input with one local folder, an optional supported file mask and “include subfolders” enabled, Hoppin imports a recursive pattern such as `data/**/*.csv`. It reads matching regular files from the root and its descendants in path order. A literal filename after `**/` also works.

Hoppin's file-mask conversion supports a subset of Hop regular expressions. Recursive exclude masks, multiple input folders and remote recursive paths are not supported by this import. Symbolic-link files and directories are skipped to avoid cycles; listing failures and an empty match set are reported instead of silently omitting files. Hop's file order may differ, so sort the rows explicitly when a later step depends on order. Files read together must have compatible schemas.

The recursive input pattern uses `**` as the complete penultimate path component. Without a mask, it reads all regular files recursively; a directly named file remains a single-file input.

## Rows and conditions

### Hop filter condition order

Hop evaluates the children of a composite condition from left to right. For example, `A OR B AND C` means `(A OR B) AND C` unless nested condition groups specify a different order. Hoppin now preserves this grouping when importing Filter Rows and Join Rows. `AND NOT` and `OR NOT` apply to the next condition in the same sequence, and a Hop `TRUE` condition is unconditional even without an input field.

This change addresses condition ordering and the `TRUE` function. Other compatibility limits, including unsupported Hop condition functions and differences in some NULL or type comparisons, still apply; verify representative inputs after migration.

### Hop Sort Rows: unique keys

When Hop Sort Rows is configured to pass only unique rows, Hoppin now compares consecutive sorted rows using the configured sort keys and each key's case-sensitivity setting. For example, with case-insensitive company codes, `US` and `us` are one key; other case-sensitive keys remain distinct. The first row of each equal run is retained, although the chosen row for equal keys can depend on sorting and spill order.

Case-insensitive unique comparison currently supports ASCII text only. Non-ASCII text in those keys stops execution rather than applying a different Unicode comparison from Hop. Other keys can contain Japanese or other text. Hop locale-specific collators remain unsupported and are reported during import. Review output against the original pipeline when migrating.

### Hop Unique Rows: case-insensitive keys

Hop's Unique Rows can compare selected fields without regard to case. Hoppin preserves this option for the consecutive-row transform, for example to count adjacent `US` and `us` entity codes as one group while keeping the first detail row. As in Hop, a later occurrence after another key starts a new group; sort first when needed.

The `unique-consecutive` step accepts an `ignore-case` list of comparison fields:

```toml
[[steps]]
name = "deduplicate entity codes"
type = "unique-consecutive"
columns = ["entity", "account"]
ignore-case = ["entity"]
count = "occurrences"
```

Case-insensitive text comparison currently accepts ASCII only. A non-ASCII value in an `ignore-case` field causes an execution error, rather than using a different Unicode comparison from Hop. Other fields may contain any supported text. Nulls and non-text values are compared normally. The importer emits a note about this limit; Unique Rows (HashSet) still reports case-sensitive comparison when its setting requests otherwise.

### Hop Data Validator: forbidden prefixes and suffixes

Hop Data Validator can reject field values that start or end with specified text. Hoppin imports these settings into `not-starts-with` and `not-ends-with` rules. For example, an entity or account code beginning with a reserved prefix can be routed to an error output before consolidation.

```toml
[[steps]]
name = "check account"
type = "validate"
rules = [{ column = "account", not-starts-with = "仮.", not-ends-with = "[x]" }]
```

The strings are literal and case-sensitive, including spaces and punctuation. Empty strings in these settings disable the corresponding check; each rule still needs at least one check. Variables are resolved at execution. With a boundary check configured, NULL and empty text are skipped unless `required` is set, while whitespace is treated as a value, matching Hop's default null handling. A forbidden boundary can be combined with the existing allowed pattern and other rules. Error messages and Hop's non-default empty-string configuration may differ; check migrated pipelines against the source data.

## Values and strings

### Hop Calculator: date differences

Hop Calculator's `DATE_DIFF`, `DATE_DIFF_HR`, `DATE_DIFF_MN`, `DATE_DIFF_SEC` and `DATE_DIFF_MSEC` calculate the difference A minus B in days, hours, minutes, seconds and milliseconds. Hoppin imports them as `hop_date_diff(A, B, unit)`. Inputs are reduced to millisecond precision before subtraction; whole units are truncated toward zero. A difference of less than one day therefore produces zero days even across midnight.

Hoppin timestamps have no time zone. The imported calculation compares local wall-clock values and rejects dates before 1582-10-15 rather than assuming the same historical calendar as Hop. Hop runs with a Java time zone and can resolve ambiguous or nonexistent daylight-saving times differently; verify time-zone conversions and source values when migrating. NULL input produces NULL. Existing imported `DATE_DIFF` definitions should be regenerated to use the corrected time-aware calculation.

### Hop Coalesce: empty strings

Hop Coalesce chooses the first non-NULL input, for example to use a local entity code when present and a group code otherwise. Its “treat empty strings as nulls” option (`empty_is_null`) is preserved on import. When enabled, an empty string is skipped just like NULL; a string containing spaces remains a value. When disabled, an empty string remains a value and can be selected. Numeric and other non-text values retain their types.

The imported expressions use `hop_empty_to_null(value)` to preserve this behavior, including for a single input field. Existing Coalesce import limitations, including type conversions and handling multiple outputs, still apply; verify the result against the source pipeline when migrating.

### Hop If Null: replacement by type

Hop If Null can replace missing values according to each column's data type. For example, integer amounts can default to `0` while missing entity names receive `unknown`; columns of types without a configured replacement remain unchanged. Empty text is treated as missing. The configured replacement is converted when a missing value is encountered, and a failed conversion rejects that row.

Hoppin maps Hop Integer, Number, BigNumber, String, Boolean, Date and Timestamp to its corresponding input types. Some other Hop types are represented as text by Hoppin, so type selection can differ after migration. Hop conversion masks are not reproduced in this mode: import reports a warning, and replacement values must be valid in Hoppin's normal type formats. Decimal precision and scale constraints follow the Hoppin schema. Empty-string replacement for non-string types is rejected.

```toml
[[steps]]
name = "fill missing values"
type = "if-null-type"
values = { String = "unknown", Integer = "0", Number = "0.0" }
```

### Hop Number Range

Hoppin imports Hop's Number Range transform as a calculated column. It can classify amounts into reporting bands while retaining the original input columns. A rule matches when its lower bound is less than or equal to the input and the input is less than its upper bound. All matching labels are joined with commas in rule order; the configured fallback is used for a null input or when no nonempty result is produced. Empty bounds use `-Double.MAX_VALUE` and `Double.MAX_VALUE`, as Hop does.

Hop converts values to Java doubles before comparison. Hoppin follows this behavior, including floating-point rounding: for example, integers above 2^53 may no longer be distinguishable. Do not use this transform where exact decimal boundary decisions are required without checking the results. String-to-number conversion can differ from Hop's field-specific number formats; validate those inputs and convert them explicitly where needed.

Use a new output field name. Hoppin's calculated column replaces an existing field with the same name, whereas Hop appends a field. Import rejects an output name equal to the input name and warns that the output must be new. Invalid numeric bounds are rejected. Up to 1,000 rules are supported.

### Hop Replace in String: whitespace in search text

Hoppin imports the search text of Hop Replace in String exactly as written, including leading and trailing spaces and whitespace-only text. For example, a single space can be removed from an account code, or ` JP ` can be replaced without matching `JP` embedded elsewhere. This applies to literal and regular-expression searches; missing or empty search text is still rejected.

Hop uses Java regular expressions and Hoppin uses Rust regular expressions, so Unicode, word boundaries and advanced regex constructs can differ. Other existing Replace in String limitations remain. Re-import an existing Hop definition to retain its search whitespace.

### Hop Set Value Constant

Imported Set Value Constant transforms replace values in existing columns while retaining their Hoppin input types. Values are converted from the configured text when the input schema is prepared. An invalid value or missing column therefore stops the step before rows are processed. Reimport a Hop file to replace a definition created by an older importer.

An empty-string setting produces an empty string for text columns and NULL for non-text columns. A missing or empty replacement value without that setting produces NULL. The Hop `usevar` setting controls variable expansion of the replacement text. Duplicate field names and nonempty conversion masks are rejected during import.

Hoppin's type mapping and text conversion formats do not cover every Hop type, locale, or conversion mask. Check date, numeric, null, and error-handling behavior against Hop for the source pipeline before migration.

### Hop Set Value Field

Hoppin imports Hop's Set Value Field transform as one or more `copy-field` steps. Each copies a source field into an existing target field for every row, including when the source is null. Multiple copies run in their listed order, so a later copy reads earlier updates. The schema and column order stay unchanged.

The source and target must exist and have the same Hop value type. Hoppin treats decimal fields as the same type even when their precision or scale metadata differs; no conversion or rounding is applied to the value. Use a separate cast when changing types.

```toml
[[steps]]
name = "copy account code"
type = "copy-field"
from = "new_account_code"
to = "account_code"
```

### Hop String Operations: padding

Hop String Operations can pad a company or account code on the left or right. Hoppin now preserves the entire literal padding string, including spaces, and uses Hop's UTF-16 length and padding direction. For example, padding `12` to five UTF-16 units with `ab` gives `bab12` on the left and `12aba` on the right. Empty input or an empty padding string is left unchanged.

Hoppin rejects padding that would split a UTF-16 surrogate pair and lengths above one million UTF-16 units. It also rejects variable padding text and variable padding length during import; use literal settings or review the pipeline manually. Other String Operations conversions retain their existing compatibility limitations. Re-import existing Hop definitions to use the corrected padding.

### Hop Value Mapper: whitespace in mappings

Hoppin preserves leading, trailing and whitespace-only text in Hop Value Mapper source values, target values and the default value. This lets a mapping distinguish ` X ` from `X` and retain spaces intentionally included in a mapped label.

This corrects the mapping definition; source readers can still convert empty or whitespace-only cells to NULL before the mapper sees them. Hop target types, empty-string settings and non-match behavior also have existing compatibility limitations. Check the input and output values against the original pipeline, and re-import previously converted definitions to retain their mapping whitespace.

## Splitting fields and rows

### Hop Field Splitter: enclosed values

Hop Field Splitter can split a text field without treating delimiters inside an enclosure as separators. For example, `ACME,"Tokyo, Japan",JPY` produces three fields. Hoppin retains the enclosure marks, matching Hop's default `HOP_SPLIT_FIELDS_REMOVE_ENCLOSURE=false`. Import warns that Hoppin does not apply that Hop variable; pipelines using the `true` setting need a separate conversion.

The supported enclosed-field mode requires string output fields without IDs, per-field conversions or trimming. Unsupported configurations are reported during import. Hop's Field Splitter is not the same as a general CSV reader: trailing empty pieces and unfinished enclosures follow its splitting behavior.

When enclosure and escape are both set, Hoppin follows Hop’s chunk handling: escape processing is applied only to chunks containing the enclosure. Some escaped or unfinished combinations can therefore have unexpected results or fail; verify the source data rather than assuming general CSV quoting rules.

### Hop Field Splitter: escaped delimiters

Hop Field Splitter can treat an escaped delimiter as part of the value. For example, with comma as the delimiter and backslash as the escape string, `ACME\, Japan,JPY` becomes `ACME, Japan` and `JPY`. Hoppin imports this mode using Hop's escape handling, including multi-character escape strings and its treatment of trailing empty fragments.

This mode supports string output fields without field IDs, type conversions or per-field trimming. The enclosure-only mode retains quotes as described in [the enclosed-values section](#hop-field-splitter-enclosed-values).

When enclosure and escape are both set, Hoppin follows Hop’s chunk handling: escape processing is applied only to chunks containing the enclosure. Some escaped or unfinished combinations can therefore have unexpected results or fail; verify the source data rather than assuming general CSV quoting rules.

### Hop Split Field to Rows: numbering

Hop can add a row number when it splits one field into multiple rows. Hoppin imports both numbering modes: restart at 1 for each input row, or continue from 1 across the entire transform's output. A null input is treated as an empty string in the global-numbering mode, producing one numbered output row. A trailing delimiter produces an additional numbered empty field.

The number field must be named and must not collide with a retained input or output field. When the split field is excluded, its former name may be used for the number. The global sequence is local to one transform execution; it is not a database sequence or a persistent identifier across runs.

## Grouping and reshaping

### Hop Row Denormaliser: group boundaries

Hop Row Denormaliser groups **consecutive** rows, in input order. A key that reappears after another group starts a new output row; sort by group columns first when all rows with the same key should be combined. With no group fields, all input rows form one group. Hoppin imports this transform as `hop-pivot`, preserving those boundaries and input group order; the native `pivot` step continues to group the entire input.

Non-pivot fields take their values from the last row in each group, including nulls. A `COUNT_ALL` target counts matching rows even if the source value is null. `CONCAT_COMMA` uses Hop's comma separator; its handling of null values can still differ and is reported as an import warning. Hop variables `HOP_AGGREGATION_ALL_NULLS_ARE_ZERO` and `HOP_AGGREGATION_MIN_NULL_IS_VALUED` are not applied. Target formats and conversions may also need attention; check the import report and compare representative outputs before migration.

Both pivot modes may spill aggregate states to temporary files when their memory budget is exceeded. An empty input produces no output rows.

### Hop Flattener

Hop's Flattener takes consecutive input rows in fixed-size blocks. The number of output fields determines the block size. It removes the selected source field, appends its values as the configured output fields in row order, and copies all other fields from the **last row** of each block. An incomplete final block is emitted with nulls in the unfilled fields; empty input produces no rows.

This operation does not group by account, entity or other keys. Sort and arrange input carefully so that a block never spans unrelated records. Hoppin requires at least one target and rejects duplicate target names or names that collide with another input field.

```toml
[[steps]]
name = "flatten two rows"
type = "flatten"
column = "amount"
into = ["amount_1", "amount_2"]
```

### Hop Group By: include all rows

Hop Group By can attach aggregates to each input row instead of replacing a group with one aggregate row. Hoppin imports this setting as `group-by-all`. For example, a monthly CSV can retain each entity's account details while adding the entity total to each row for reconciliation or allocation.

Groups are **consecutive**, as in Hop: sort by the group fields first if all rows for the same entity should share a total. If a key occurs again after a different key, it starts a new group. Input order is retained, and Hop's optional line number restarts at 1 for each group. An empty input returns no rows.

```toml
[[steps]]
name = "entity totals"
type = "group-by-all"
group = ["entity"]
aggregates = { total = "sum(amount)" }
line-number = "line"
memory = "64MB"
```

To retain every detail row while excluding some rows from the aggregates, set `ignore-field` to a Boolean column (Hop's “ignore aggregate” setting). A true value excludes the row; false and null include it. When every row in a group is excluded, counts are zero and the other supported aggregates are null. With this option, Hoppin supports sum, average, minimum, maximum, count all, count non-null, first, last, first and last including null, and population and sample standard deviation. Other aggregates are rejected rather than silently producing different results.

The aggregate and line-number names must not duplicate input fields. Cumulative aggregates are not supported and are reported on import. Some aggregate implementations, including exact median and percentiles, retain values and can use additional memory. Input rows and aggregate states can spill to temporary files; allow sufficient temporary disk space. The `memory` setting is an approximate buffer budget, not a process memory limit.

### Hop Group By: ignored aggregation rows

Hop Group By can exclude rows from aggregation based on a Boolean field. Hoppin imports the field as `ignore-field`: true rows do not contribute to the aggregates, while false and NULL rows do. A group containing only excluded rows remains in the result; supported counts are zero and the other supported aggregates are NULL.

The supported aggregates are sum, average, minimum, maximum, counts, first and last with or without NULLs, and population or sample standard deviation. Other aggregates, including distinct counts and concatenation, are rejected for this mode. The setting also disables Snowflake group pushdown so it cannot bypass the exclusion behavior.

Hoppin's ordinary `group-by` groups equal keys globally and orders groups by key. Hop Group By groups consecutive rows; sort by the same group keys before grouping when migrating. This change does not remove that existing difference. Re-import previously converted definitions to replace the old filtering behavior.

### Hop Repeat Fields: indicated values

Hop Repeat Fields can carry values through a group and update them when an indicator matches. For example, company or account attributes from the first row remain available on subsequent monthly detail rows until a marked update arrives. Hoppin imports `current_when_indicated` with the same first-row fallback: the first source value is kept even when its indicator does not match. A new consecutive group starts again from its own first source value.

Imported definitions use `hop-indicator` and `hop-value` in a `repeat` column. The indicator must be a string field; NULL or empty indicators cause an error, as in Hop. Non-string indicators are rejected because Hop's formatting of other types can depend on field metadata. Spaces are significant. Indicator field names can use variables, while the indicator value is compared literally, following Hop. Other Repeat Fields import limitations, including target-column and empty-value handling, remain unchanged; verify migrated output against the source pipeline.
