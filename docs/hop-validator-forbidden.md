# Hop Data Validator: forbidden prefixes and suffixes

Hop Data Validator can reject field values that start or end with specified text. Hoppin imports these settings into `not-starts-with` and `not-ends-with` rules. For example, an entity or account code beginning with a reserved prefix can be routed to an error output before consolidation.

```toml
[[steps]]
name = "check account"
type = "validate"
rules = [{ column = "account", not-starts-with = "仮.", not-ends-with = "[x]" }]
```

The strings are literal and case-sensitive, including spaces and punctuation. Empty strings in these settings disable the corresponding check; each rule still needs at least one check. Variables are resolved at execution. With a boundary check configured, NULL and empty text are skipped unless `required` is set, while whitespace is treated as a value, matching Hop's default null handling. A forbidden boundary can be combined with the existing allowed pattern and other rules. Error messages and Hop's non-default empty-string configuration may differ; check migrated pipelines against the source data.
