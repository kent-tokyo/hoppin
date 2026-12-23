# 移行の検証

[English](verify-migration.md)

`hoppin verify-migration` は、保存した実行記録と出力（CSV ファイルと DB のテーブル）をまとめて比較し、1つの合否を出す。パイプラインやワークフローは再実行しない。件数が一致するだけでは合格にならないため、比較する出力を1つ以上指定する必要がある。

```toml
# checks.toml。パスはこのファイルからの相対パス
[runs]
before = "run-before.json"   # 記録の取り方は compare-runs を参照
after = "run-after.json"

[[csv]]
before = "hop/sales.csv"
after = "hoppin/sales.csv"
options = ["--key", "id", "--numeric", "amount"]   # compare-csv のオプション
```

DB のテーブルはキーで突き合わせる。

```toml
[[db]]
key = ["id"]                       # 必須（行の順序は決まっていないため）
before = { url = "${HOP_DB_URL}", table = "dwh.sales" }
after = { url = "${HOPPIN_DB_URL}", query = "SELECT id, amount, city FROM dwh.sales" }
options = ["--numeric", "amount"]  # compare-csv のオプション
```

`url` の書き方は [`db-input`](pipelines.ja.md) と同じ。パスワードは環境変数から渡す。`table` か `SELECT` の `query` を指定する。列名は両側で一致させ、選択や改名は `query` で行う。NULL と空文字は別の値として扱う。行は比較用の一時フォルダーに書き出し、終了後に削除する。

```sh
hoppin verify-migration --json checks.toml
```

| 終了コード | 判定 |
| --- | --- |
| 0 | すべて合格 |
| 1 | 比較を実行できない（入力不正・読込エラー） |
| 2 | 差異あり |
| 3 | 実行記録が不足し、差異はない |

`--max-details` を指定しない限り、CSV の値はレポートに出さない。詳細は[実行記録の比較](compare-runs.ja.md)と [CSV 比較](compare-csv.ja.md)を参照。
