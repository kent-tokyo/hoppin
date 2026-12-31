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

## 保存用のレポート

`hoppin verify-migration --report reconciliation.md checks.toml` は、結果を Markdown の文書にも書き出します。内容は、判定、作成日時とバージョン、チェックごとの移行前後の行数と差分の件数、比較した CSV ファイルとブックの SHA-256、署名欄です。行の値とデータベースの URL は含みません。表名、クエリ、ファイル名、エラーメッセージは含むので、外に渡す前に確認してください。

## Web 画面

`hoppin serve` の「出力を比較」ページでも同じ検証を実行できる。`serve` を起動したフォルダからの相対パスで検証ファイルを指定すると、項目ごとの判定が表示され、「詳細」にレポートが出る。

## Excel 出力

```toml
[[excel]]
before = "before/report.xlsx"
after = "after/report.xlsx"
sheets = ["Summary"]   # 省略可。既定は全シート
```

セルはシート・行・列で対応付け、保存されている値と型を比べる(整数と同じ値の小数は等しいとみなす)。
数式は保存された計算結果で比べる。書式と表示形式は比べない。
レポートには最初の 20 件の違いをシート・行・列・種類(`value`、`type`、`missing`)で示し、値は出さない。
片方にしかないシートも違いとして扱う。
