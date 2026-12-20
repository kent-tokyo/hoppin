# Hop Coalesce: empty strings

Hop Coalesce chooses the first non-NULL input, for example to use a local entity code when present and a group code otherwise. Its “treat empty strings as nulls” option (`empty_is_null`) is preserved on import. When enabled, an empty string is skipped just like NULL; a string containing spaces remains a value. When disabled, an empty string remains a value and can be selected. Numeric and other non-text values retain their types.

The imported expressions use `hop_empty_to_null(value)` to preserve this behavior, including for a single input field. Existing Coalesce import limitations, including type conversions and handling multiple outputs, still apply; verify the result against the source pipeline when migrating.
