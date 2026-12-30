# データ品質の検査

[English](README.md) | 日本語

`customers.csv` は、よくある誤りを含む 7 行です。1 つのコマンドで検査します。

```sh
hoppin run check_customers.toml
```

| 出力 | 行数 | 内容 |
| --- | --- | --- |
| `out/valid.csv` | 3 | すべてのルールを満たす行 |
| `out/rejected.csv` | 4 | 不合格の行と `error_column`、`error_reason` |
| `out/duplicates.csv` | 1 | 2 回以上現れる顧客 ID |

結果は [expected/](expected) のファイルと一致します。必須、パターン、日付の範囲、許可する値、金額の下限を検査します。詳しくは[検証](../../docs/pipelines.ja.md#検証)を参照してください。ルールを満たす重複行は `valid.csv` に残るため、ロードする前に `duplicates.csv` を確認します。
