# Hop Set Value Constant

Imported Set Value Constant transforms replace values in existing columns while retaining their Hoppin input types. Values are converted from the configured text when the input schema is prepared. An invalid value or missing column therefore stops the step before rows are processed. Reimport a Hop file to replace a definition created by an older importer.

An empty-string setting produces an empty string for text columns and NULL for non-text columns. A missing or empty replacement value without that setting produces NULL. The Hop `usevar` setting controls variable expansion of the replacement text. Duplicate field names and nonempty conversion masks are rejected during import.

Hoppin's type mapping and text conversion formats do not cover every Hop type, locale, or conversion mask. Check date, numeric, null, and error-handling behavior against Hop for the source pipeline before migration.
