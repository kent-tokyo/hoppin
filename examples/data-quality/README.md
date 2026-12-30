# Data quality checks

English | [日本語](README.ja.md)

`customers.csv` has seven rows with typical mistakes. One command checks them:

```sh
hoppin run check_customers.toml
```

| Output | Rows | Content |
| --- | --- | --- |
| `out/valid.csv` | 3 | rows that pass every rule |
| `out/rejected.csv` | 4 | broken rows, with `error_column` and `error_reason` |
| `out/duplicates.csv` | 1 | customer IDs that appear more than once |

The results match the files in [expected/](expected). The rules check required values, patterns, a date range, allowed values and a minimum amount; see [validation](../../docs/pipelines.md#validation). A repeated row that passes the rules stays in `valid.csv`, so look at `duplicates.csv` before loading.
