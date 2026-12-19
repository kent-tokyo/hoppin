# Hop Set Value Field

Hoppin imports Hop's Set Value Field transform as one or more `copy-field` steps. Each copies a source field into an existing target field for every row, including when the source is null. Multiple copies run in their listed order, so a later copy reads earlier updates. The schema and column order stay unchanged.

The source and target must exist and have the same Hop value type. Hoppin treats decimal fields as the same type even when their precision or scale metadata differs; no conversion or rounding is applied to the value. Use a separate cast when changing types.

```toml
[[steps]]
name = "copy account code"
type = "copy-field"
from = "new_account_code"
to = "account_code"
```
