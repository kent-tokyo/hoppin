# Hop If Null: replacement by type

Hop If Null can replace missing values according to each column's data type. For example, integer amounts can default to `0` while missing entity names receive `unknown`; columns of types without a configured replacement remain unchanged. Empty text is treated as missing. The configured replacement is converted when a missing value is encountered, and a failed conversion rejects that row.

Hoppin maps Hop Integer, Number, BigNumber, String, Boolean, Date and Timestamp to its corresponding input types. Some other Hop types are represented as text by Hoppin, so type selection can differ after migration. Hop conversion masks are not reproduced in this mode: import reports a warning, and replacement values must be valid in Hoppin's normal type formats. Decimal precision and scale constraints follow the Hoppin schema. Empty-string replacement for non-string types is rejected.

```toml
[[steps]]
name = "fill missing values"
type = "if-null-type"
values = { String = "unknown", Integer = "0", Number = "0.0" }
```
