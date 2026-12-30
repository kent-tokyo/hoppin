# AI アシスタントに Hoppin の定義を書かせる

[English](ai-assistant.md) | 日本語

Claude などの AI アシスタントに Hoppin のパイプラインを書いてもらう人と、アシスタント自身のためのガイドです。大事なのは、**ファイルを書いたら、実行する前に Hoppin に確認させる**（`hoppin run --check`）ことです。

## Hoppin とは

Rust 製の ETL ツールです。単一の実行ファイル（`cargo install hoppin`）または Python パッケージ（`pip install hoppin`）で使い、JVM は不要です。パイプラインはステップを並べた TOML ファイルです。0.x 系なので、`hoppin --version` で版を確認し、ステップの一覧は[パイプライン定義](pipelines.ja.md)を参照してください。存在しないステップ種別やキーを作らないでください。

## パイプライン

どのファイルも `format = 1` で始まります。`[[hops]]` がなければ、書いた順に実行されます（入力、変換、出力）。

```toml
format = 1
name = "Summarize sales"

[[steps]]
name = "Read sales"
type = "csv-input"
file = "sales.csv"

[[steps]]
name = "Type amount"
type = "cast"
columns = { amount = "integer" }

[[steps]]
name = "Sum by branch"
type = "group-by"
group = ["branch"]
aggregates = { total = "sum(amount)", orders = "count()" }

[[steps]]
name = "Write summary"
type = "csv-output"
file = "summary.csv"
```

ここでの `sales.csv` の列は `branch,amount` です。

## 確認してから実行する

```sh
hoppin inspect sales.csv          # 文字コード、列、型
hoppin run --check summary.toml   # 全ステップの列を確認。何も書き込まない
hoppin run summary.toml
```

終了コードは 0（成功）、2（除外行あり）、1（エラー）です。`--json` で結果を JSON で出力します。

## よくある間違い

- CSV の列は、`cast` か式で変換するまで文字列です。金額は `float` ではなく `decimal(p,s)` か `integer` にします。
- パスは、現在のフォルダーではなく定義ファイルからの相対パスです。
- パスワードは定義に書きません。環境変数（`HOPPIN_DB_URL`、`HOPPIN_SNOWFLAKE_*`）か `${NAME}` パラメーターを使います。
- 月単位の入れ直しは追記ではなく、[期間指定の洗い替え](period-replace.ja.md)を使います。
- Apache Hop からの変換は手で書き直さず、`hoppin hop analyze` と `hoppin hop import` を使います（[ガイド](hop-migration.ja.md)）。

## アシスタントに Hoppin を実行させる

`hoppin mcp` は Model Context Protocol のサーバーで、アシスタントがファイルを調べたりパイプラインを確認したりできます。データを変えるツールは、`--allow-execute` を付けて起動しない限り使えません。[AI クライアント（MCP）](mcp.ja.md)を参照してください。
