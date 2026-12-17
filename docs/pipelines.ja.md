# パイプライン定義

[English](pipelines.md) | 日本語

パイプライン定義は、パイプラインのステップを並べた TOML ファイル。Apache Hop から取り込んだパイプライン（`hoppin hop import`）も、今後 Web UI や Python で作るパイプラインも、すべてこの形式を使い、同じエンジンで実行する。

```sh
hoppin run sales.toml
hoppin run --param YM=202612 sales.toml
hoppin run --check sales.toml      # 各ステップの列を確認するだけで、何も書き出さない
```

```toml
format = 1
name = "売上明細の取込"

[parameters]
YM = "202611"

[[steps]]
name = "売上明細"
type = "excel-input"
file = "data/売上明細表_${YM}.xlsx"
sheet = "明細"

[[steps]]
name = "対象行"
type = "filter"
condition = "金額 >= 0 and 区分 in ('通常', '返品')"

[[steps]]
name = "列名"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out/売上_${YM}.csv"
```

ステップは書いた順に実行する。Phase 1 は 1 本の流れ（先頭が入力、間に変換、最後が出力）を実行する。`[[hops]]`（`from` / `to`）で順序を指定することもできる。分岐・合流はグラフ型エンジン（ロードマップ Phase 2）で対応する。相対パスは定義ファイルのフォルダーからの相対パス。

## ステップ

| 種類 | 設定 |
|---|---|
| `csv-input` | `file`。`encoding`（省略時は自動判定）、`delimiter`（自動判定。タブは `\t`）、`header`（`true` / `false`。自動判定） |
| `excel-input` | `file`。`sheet`（省略時は先頭のシート）、`header-row`（1 始まり。`0` はヘッダーなし。省略時は自動判定） |
| `db-input` | `url`。`query`（`SELECT ...`）または `table`（`schema.table`。全行を読む） |
| `select` | `columns = ["a", "b"]`: この列だけをこの順で残す |
| `remove` | `columns = ["a"]`: この列を削除 |
| `rename` | `columns = { "旧" = "新" }` |
| `constant` | `columns = { "列名" = "値" }`: 固定の文字列の列を追加 |
| `cast` | `columns = { "金額" = "decimal(12,2)" }`: `string`、`integer`、`decimal(p,s)`、`float`、`boolean`、`date`、`timestamp`。変換できない値の行はリジェクト |
| `filter` | `condition`: 条件に合う行を残す |
| `pass` | 何もしない（Hop の Dummy の位置を保つ） |
| `csv-output` | `file`。`encoding`（UTF-8）、`delimiter`（`,`） |
| `excel-output` | `file`（`.xlsx`） |
| `db-output` | `url`、`table`。`truncate`（`true`: 先にテーブルの行を削除） |

すべてのステップに `name`（重複不可）があり、`note` も書ける。入力の列は `cast` で変換するまで文字列。

## データベース

`db-input` と `db-output` は PostgreSQL（`postgres://user:password@host:5432/db`）、MySQL（`mysql://...`）、MariaDB（`mariadb://...`）、SQLite（`sqlite://path/to/file.db`）に対応する。パスワードはファイルに書かず、環境変数から値を取るパラメーターにする。

```toml
[parameters]
DWH_URL = "postgres://etl:${DWH_PASSWORD}@db.example.com:5432/dwh"

[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "public.sales"
truncate = true
```

`db-output` は既存のテーブルに 1 つのトランザクションで行を追加する（全行入るか、何も入らないか）。`truncate = true` では同じトランザクションで古い行を削除するので、失敗してもテーブルは元のまま。文字列の値は列の型に変換する（`12,000`、`▲300`、`令和8年11月4日`）。型に合わない値があれば、行と列を示してテーブルを変更する前に止まる。取り込みは `hoppin_load_history` に記録する。列は名前で対応付け、大文字小文字だけが違う場合はヒントを出す。

## 条件式

```text
金額 >= 0
区分 in ('通常', '返品') and 備考 is null
not (`売上 日` < '2026-11-01') or 区分 starts with '返'
```

`=`、`!=`（`<>`）、`<`、`<=`、`>`、`>=`、`is null`、`is not null`、`in (...)`、`contains`、`starts with`、`ends with`、`and`、`or`、`not`、かっこ。空白を含む列名はバッククォートで囲む。数値は正確な小数として比較し、データ中の業務表記（`12,000`、`▲300`、`(500)`）も数値として扱う。それ以外は文字列として比較し、日付は ISO 形式の順。空の値（NULL）との比較は偽。数値が必要な比較で値が数値でない行は、黙って除外せずリジェクトして報告する。

## パラメーター

`${NAME}` はすべての文字列の設定で使える。値は `--param NAME=VALUE`、環境変数 `NAME`、`[parameters]` の順に探す。`[parameters]` の既定値の中でも `${OTHER}` を使える。値のない名前があれば、読み込みを始める前に止まる。`--param` は `[parameters]` にある名前だけを受け付けるので、打ち間違いに気づける。

## 結果

`hoppin run` は読み込み・書き出し・フィルターで除外・リジェクトの行数と、最初のリジェクト行（ファイル・行・理由）を表示する。終了コード: 0、行のリジェクトがあれば 2、エラーは 1。CSV の出力は一時ファイルに書き、最後に置き換える。
