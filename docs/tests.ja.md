# パイプラインのテスト

テストは、パイプラインを実行し、指定したステップが出力した行を CSV ファイルの期待する行と照合します。Apache Hop のパイプラインユニットテスト（ゴールデンデータセット）と同じ考え方です。テストはパイプラインの隣に置き、変更のたびに実行するか、リリース前にワークフローから実行します。

## テストファイル

```toml
# sales.test.toml
format = 1
name = "sales by month"
pipeline = "sales.hoppin.toml"

[parameters]
YM = "202611"

[[expect]]
step = "by month"
file = "expected/by-month.csv"
columns = { amount = "total" }   # ステップの列 = ファイルの列（名前が違う場合）
order = ["month"]                 # 照合の前に両方をこの列で並べ替える

[[input]]
step = "orders"                   # このステップは自分の入力の代わりにこの行を読む
file = "data/orders.csv"
```

| キー | 意味 |
| --- | --- |
| `pipeline` | 実行するパイプライン定義（パスはテストファイルからの相対） |
| `[parameters]` | パイプラインのパラメーター（と使っている `${NAME}`）の値 |
| `[[expect]]` | `step` と、そのステップが出すべき行の `file`（CSV、UTF-8、ヘッダー行あり）。`columns` はステップの列とファイルの列の対応、`order` は照合前に両方を並べ替える列（省略すると行の順番も照合する） |
| `[[input]]` | `step`（入力ステップ）と `file`。そのステップは代わりに CSV ファイルを読む。`columns` はステップの列とファイルの列の対応 |

パイプラインは普段どおり実行するので、出力も書き込みます。各 `expect` ステップの行は横で取り出します（出力ステップの場合は、そのステップが受け取る行）。値は、テキストが同じとき、同じ数値のとき（`48` と `48.0`）、同じ真偽値のとき（`true` と `Y`）、書き方の違う同じ日付・日時のとき（`2026-11-01` と `2026/11/01`）に一致とみなします。空のセルは NULL と一致します。照合するのはファイルにある列だけなので、ステップに列が多くてもかまいません。

## テストの実行

```sh
hoppin test sales.test.toml        # 1 つのテスト
hoppin test tests/                 # フォルダー以下のすべての *.test.toml
hoppin test --json tests/          # 結果を JSON で
```

テストごとに PASS か FAIL を表示し、違いを示します: 行と列と両方の値、行数の違い、ステップにない列。行が足りず、実行中にリジェクトされた行がある場合は、最初のリジェクト行とその理由も表示します。すべて成功すれば終了コード 0、それ以外は 1 です。`--param NAME=VALUE` と `--env-file FILE` は `hoppin run` と同じです（テスト自身の `[parameters]` より優先）。

ワークフローでは、`run-tests` アクションがテストを実行し、1 つでも失敗すると失敗します。

```toml
[[actions]]
name = "tests"
type = "run-tests"
files = ["tests/sales.test.toml", "tests/stock.test.toml"]
```

Web エディター（`hoppin serve`）の「テスト」では、`hoppin serve` を起動したフォルダのテストファイルを一覧し、1 つまたはすべてを実行して違いを表示します。テスト対象のパイプラインは名前から開けます。エディターで入力したパスワードと資格情報ストアに保存したパスワードが使われます。

## Apache Hop から

`hoppin hop import` は、Hop のパイプラインユニットテスト（`metadata/unit-test/<名前>.json`）を、隣の `<名前>.test.toml` に変換します。ゴールデン・入力データセット（`metadata/dataset/*.json` と、プロジェクトのデータセットフォルダーの CSV）とフィールドの対応も引き継ぎ、テスト対象のパイプラインも取り込みます。テストを実行するワークフロー（`Run pipeline unit tests`）を取り込むと、そのテストも取り込み、アクションは `run-tests` になります。変数の値は `[parameters]` になります。データベースの置き換えは引き継がず（注記が出ます）、Transform を除外・迂回する tweak のあるテストはまだ取り込めません。

Hop 2.20 の integration-tests にある `transforms` プロジェクトでは、ユニットテスト 184 件のうち 182 件を取り込めます。そのうちパイプラインも取り込めるのは現在 53 件で、そのうち 38 件のテストが成功します。この数は[互換性レポート](hop-compat-report.ja.md)で追跡します。
