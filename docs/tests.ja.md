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
| `[[expect]]` | `step` と、そのステップが出すべき行の `file`（CSV、UTF-8、ヘッダー行あり）。`columns` はステップの列とファイルの列の対応、`order` は照合前に両方を並べ替える列（省略すると行の順番も照合する）。`compare`・`formats`・`types` は値の照合方法（後述） |
| `[[input]]` | `step`（入力ステップ）と `file`。そのステップは代わりに CSV ファイルを読む。`columns` はステップの列とファイルの列の対応 |

パイプラインは普段どおり実行するので、出力も書き込みます。各 `expect` ステップの行は、型を保ったまま横で取り出します（出力ステップの場合は、そのステップが受け取る行）。照合するのはファイルにある列だけなので、ステップに列が多くてもかまいません。

## 値の照合方法

期待値ファイルでは、引用符なしの空欄は NULL、`""` は空文字です。`a,,b` と `a,"",b` は別物です。1 列だけのファイルでは空行が値 NULL の 1 行になります（`v` と改行だけなら 0 行、`v`・改行・空行なら NULL の 1 行）。2 列以上なら空行は読み飛ばします。ヘッダーと値の数が合わない行や閉じていない引用符はエラーになり、その行を示します。取り込んだ行にファイルの列がない場合は NULL とは見なさず、テストは失敗します。ステップの行がまったく取り込まれなかった場合も 0 行とは見なさず、テストは失敗します。`compare` で照合の厳しさを選びます。

| `compare` | 一致とみなすもの |
| --- | --- |
| `typed`（既定） | 数値は値で（`48` と `48.0`、`001` と `1`）、真偽値（`true` と `Y`）、日付・日時は値で（`2026-11-01` と `2026/11/01`、`10:00:00` と `10:00:00.000`）。テキストは完全一致。NULL は NULL とだけ一致 |
| `strict` | 同じテキストだけ（`48` と `48.0` は不一致）。NULL は NULL とだけ一致 |
| `compatible` | `typed` に加えて、NULL と空文字、同じ数値・真偽値と読めるテキスト、桁区切り付きの数値（`444,444`） |

`01/02/2026` のような日付は 2 月 1 日とも 1 月 2 日とも読めます。`typed` は読み方が 1 つに決まるときだけ一致とみなします。`formats` で順番を指定する（`dd/MM/yyyy` か `MM/dd/yyyy`）か、どちらの読み方も認める `compatible` を使ってください。

```toml
[[expect]]
step = "by month"
file = "expected/by-month.csv"
formats = { amount = "#,##0", day = "dd/MM/yyyy" }  # ファイルでのこれらの列の書き方
types = { id = "number" }                           # ステップが出すテキスト（" 70"）を数値として読む
```

`formats` はファイルでの列の書き方です。`,` を含む数値書式なら `444,444` が 444444 と一致し、小数部のある数値書式（`#.0###`）なら、ステップの数値をその書式が表示する桁数に丸めて照合し、日付書式なら日と月の順番が決まります。`types = { 列 = "number" }` は、ステップが出すテキストを数値として読んでから照合します。Hop がゴールデンデータセットの数値フィールドを照合するときと同じです。`types = { 列 = "text" }` は、空欄を NULL とも空文字列とも一致させます。Hop はどちらも同じに書くためです。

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

データセットのフィールドの型と書式は `types` と `formats` になります。Hop 2.20 の integration-tests にある `transforms` プロジェクトでは、ユニットテスト 184 件のうち 182 件を取り込めます。そのうちパイプラインも取り込めるのは現在 61 件で、`typed` で照合して 51 件のテストが成功します。この数は[互換性レポート](hop-compat-report.ja.md)で追跡します。

## 選定した Hop ゴールデンテストの再実行

Hop 2.20.0-rc1 の単体テストから、Transform 52 件、ローカル入力を使う 17 件、JSON・XML・partitioning の 4 件を選んでいる。データベース、シェル、ネットワーク、ファイル出力は実行せず、コピー内の入力と期待値を使う。選定した 73 件だけの結果であり、Hop プロジェクト全体の出力一致率を示すものではない。取り込み前後に変換の種類とパスを検証する。

`official_golden_tests` の実行では Regex Evaluation も別のケースとして検証する。従来の固定 73 件とは合算しない。

```sh
HOPPIN_HOP_TRANSFORMS=/path/to/apache-hop/integration-tests/transforms \
  cargo test -p hoppin --test hop official_golden_tests -- --ignored
```

基準データには Apache Hop のコミット `f7b464dbf123de6832f79dc0e53a0673066c9d51` を使う。別のバージョンではテストデータが変わる場合がある。

同じ条件で調べた他の 2 件は選定対象に含めていない。`0006-groupby-basics` は単一行の標本標準偏差が Hop の NaN に対して Hoppin では NULL、`0084-string-to-timestamp-6306` はエラー文とエラーコードが異なる。外部サービスや他の実行結果を必要とするテストは、この比較には含めていない。
