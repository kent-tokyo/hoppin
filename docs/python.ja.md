# Python

[English](python.md) | 日本語

`hoppin` Python パッケージは、Hoppin のエンジン（Rust）を Python から動かす。できることは次のとおり。

- パイプラインやワークフローの定義を実行する。
- Apache Hop のパイプラインとワークフローを取り込み、確認して実行する。
- CSV・Excel・JSON・Parquet・XML・データベースのテーブルを読み、pandas や Polars に渡せる表にする。
- パイプラインを 1 ステップずつ組み立てる。

行は求められるまで Python を通らないので、大きなファイルでも速く、メモリーも少なくて済む。

```sh
pip install hoppin            # Python 3.9 以降。OS ごとに wheel が 1 つで、ほかの依存はない
pip install "hoppin[pandas]"  # pandas も入れる（polars、arrow も指定できる）
```

## 定義を実行する

```python
import hoppin

r = hoppin.run("sales.toml", params={"YM": "202611"})
print(r["rows_read"], r["rows_written"])
```

`run` は `hoppin run` と同じように動き、次の引数を取る。

- `params`: `${NAME}` の値。環境変数より先に使い、その次が `env_file`、最後がファイル内の既定値。
- `env_file`: `NAME=VALUE` の行を並べたファイル。
- `full=True`: 増分入力に全行を読ませる。
- `on_rejected`: 拒否行があるときに、件数の記録以外に何をするか。`"warn"`（既定）は `hoppin.RejectedRowsWarning` を出し、`"ignore"` は何もせず、`"raise"` は `HoppinError` を送出する。`"raise"` を指定したパイプラインは何も書き込まない。ワークフローは実行後に送出するので、書き込んだ内容は残る。`Pipeline.run` も同じ引数を受け付け、`collect()` は警告を出す。

戻り値は dict で、パイプラインでは次のキーを持つ。

- `ok`、`kind`（`"pipeline"`）
- `status`: `"success"` か `"rejected_rows"`（実行は終わったが、書かれなかった行がある。`ok` は true のまま）
- `rows_read`、`rows_written`、`rows_skipped`、`rows_rejected`
- `inputs` と `outputs`（ステップと読み書き先）
- `steps`（ステップごとの件数）
- `rejects`（最初の不正行と、その場所・理由）
- `variables`

ワークフローでは `kind` が `"workflow"` になり、`status` は `"failed"` にもなり、`rows_rejected` はパイプラインの拒否行の合計、`actions` に各アクションの `ok` と `message`（パイプラインは `rows_read` と `rows_rejected` も）が入る。失敗した実行は、コマンドと同じメッセージで `hoppin.HoppinError` を送出する。`check=False` を指定すると、失敗したワークフローは例外を出さず、`ok` が false の結果を返す。

### 本番向けの厳格な設定

既定では、書かれなかった行があっても警告だけです。定期ジョブでは止めるようにします。

```python
import sys
import warnings

import hoppin

# collect() には on_rejected がないので、警告をエラーにする。
warnings.filterwarnings("error", category=hoppin.RejectedRowsWarning)

try:
    hoppin.run("monthly.toml", params={"YM": "202611"}, on_rejected="raise")
except hoppin.HoppinError as e:
    sys.exit(f"load failed: {e}")  # スケジューラに 0 以外の終了コードを返す
```

`on_rejected="raise"` を指定すると、拒否行があるパイプラインは何も書き込みません。ワークフローは実行が終わってから例外を送出します。そのため、ワークフローが実行する各パイプラインのファイルに `fail-on-rejected = true` を書いてください。そのパイプラインが失敗になり、成功したかのように先へ進まず、失敗時のホップが実行されます。

## Apache Hop のファイルを取り込む

```python
p = hoppin.import_hop("sales.hpl")      # ワークフローも可: "monthly.hwf"
print(p.notes)                          # 引き継げなかった設定
v = p.validate()                        # 入力を開き、各ステップの列を確認する
if v["ok"]:
    p.run(params={"YM": "202611"})
```

`import_hop` は `hoppin hop import` と同じように変換する（[Apache Hop からの移行](hop-migration.ja.md)）が、ファイルは書かない。`env_file` には Hop の環境ファイル（JSON）を渡せ、その変数はパラメーターになる。結果は次の属性を持つ。

- `kind`: `"pipeline"` か `"workflow"`。
- `toml`: Hoppin の定義。
- `notes`: 引き継げなかった設定。
- `files`: 変換したすべてのファイル。ワークフローでは、実行するパイプラインとワークフローも含む。
- `problems`: ワークフローが実行するファイルのうち、取り込めなかったもの。

メソッドは次のとおり。

- `validate(params=None)` は `ok`、`problems`（実行を止める問題。`(ファイル, メッセージ)` の形）、`notes`、`columns`（パイプラインの各ステップ後の列）を返す。何も実行しない。
- `run(params=None)` はパイプラインをメモリ上で実行する。相対パスは Hop ファイルのフォルダーからの相対になる。ワークフローは指定した定義ファイルを実行するので、先に `save()` を呼ぶ。
- `save(force=False)` は `sales.hoppin.toml`（ワークフローでは実行するファイルすべて）を Hop ファイルの隣に書き、注記を先頭のコメントに入れる。既存のファイルは `force` が true でない限り残す。

### プロジェクト全体

```python
a = hoppin.analyze_hop("hop-project/")  # フォルダー（ファイル 1 つも可）
a.counts()                              # {"ready": 120, "partial": 30, ...}
a.rate                                  # 取り込めるファイルの割合（0〜1）
for cause, n, paths in a.blockers(10):  # 先に直すもの。ファイル数の多い順
    print(n, cause)
a.to_pandas()                           # 1 ファイル 1 行
a.import_all(save=True)                 # 取り込めるファイルをすべて変換する
```

ワークフローの子ファイルが移行できない原因は、`a.dependency_blockers("workflows/main.hwf")` でたどれる。結果には原因のあるファイル、ステータス、理由、そこまでの最短経路が入る。`a.files` の `dependencies` には、解決できた直接の子ファイルごとに Action 名、パス、最終ステータスが入る。分析対象外のファイルや未解決の変数を含む参照はたどれないため、各ファイルの警告も確認する。循環参照は各ファイルを一度だけ調べる。

unsupported_types() は Hoppin に相当機能のない Transform・Action を、それを使う解析済みファイルの数で並べる。ファイルは複数の種類に重複して数えられ、ほかの障害を持つファイルも含む。対応済みの種類の未対応設定は blockers() で確認できる。

`analyze_hop` は `hoppin hop analyze` と同じ分析をし、何も書かない。`files` は各パイプライン・ワークフローの `status`（`ready`、`ready_with_warnings`、`partial`、`planned`、`unsupported`）、`notes`、`needs`、`warnings` を持つ。`blockers()` はファイルを止めている理由をまとめる。原因は Transform・Action ごとで、パイプラインを待つだけのワークフローは「runs a file that does not import」になる。`import_all(save=False, force=False)` は取り込めるファイルを取り込み、ファイルごとに `(パス, HopImport またはエラーメッセージ)` を返す。Jupyter ではステータスの表と主な原因を表示する。

## ファイルを表に読み込む

```python
t = hoppin.read_excel("売上明細表_202611.xlsx", sheet="明細")
t.columns          # ['日付', '得意先', '数量', '金額', ...]
t.schema           # {'数量': 'integer', '金額': 'decimal(12,2)', ...}
t["金額"][:3]       # 列の値
t[0]               # 1 行を dict で
df = t.to_pandas() # to_polars()、to_arrow()、to_dict()、to_dicts() も使える
```

型はそのまま引き継ぐ。整数列は pandas の NULL を持てる `Int64` になる（空の値は `<NA>`、2^53 を超える整数も全桁を保つ）。真偽値列は `boolean`、タイムスタンプは `datetime64` になり、正確な小数は `decimal.Decimal` のまま。`to_polars()` と `to_arrow()` も対応する型（`Int64` / `int64`、`Decimal` / `decimal128`、`Date` / `date32`、`Datetime` / `timestamp[us]`）を使う。データベースが小数点以下の桁数を返さない小数列は、値が収まる桁数にする。行は Hoppin のエンジンからメモリー上で受け取り、一時ファイルは使わない。

| 関数 | 読むもの |
|---|---|
| `read_csv(file, encoding=None, delimiter=None, header=None)` | CSV・テキスト。文字コード（UTF-8、Shift_JIS / CP932、EUC-JP、GBK、Big5、EUC-KR など）・区切り文字・ヘッダーは省略すると自動判定。列はすべてテキストになるので、数値や日付には `cast` を使う |
| `read_excel(file, sheet=None, header_row=None, range=None)` | `.xlsx`、`.xlsm`、`.xls`、`.xlsb`、`.ods`。セルの型をそのまま使う |
| `read_json(file, format=None, path=None)` | JSON Lines か配列（`path`: 行の配列がある場所） |
| `read_parquet(file, columns=None)` | Parquet |
| `read_xml(file, loop, fields)` | `loop` の要素ごとに 1 行 |
| `read_db(url, query=None, table=None)` | PostgreSQL、MySQL / MariaDB、SQLite、SQL Server、Oracle |

値は次の Python の型で返る。

| Hoppin の型 | Python の型 |
|---|---|
| `integer` | `int` |
| `decimal(p,s)` | `decimal.Decimal`（誤差なし） |
| `float` | `float` |
| `boolean` | `bool` |
| `string` | `str` |
| `date` | `datetime.date` |
| `timestamp` | `datetime.datetime` |
| NULL | `None` |

[パイプライン定義](pipelines.ja.md)にあるステップの設定は、どれもキーワード引数で渡せる。設定名の `-` は `_` と書く。たとえば `header_row=2` は設定 `header-row = 2` になる。

## Arrow、polars、大きな結果

pyarrow 14 以降があれば（`pip install "hoppin[arrow]"`）、行はエンジンから Arrow のレコードバッチとして Arrow C stream インターフェースで渡される。一時ファイルも、値ごとの Python オブジェクトも作らない。`to_pandas()`、`to_polars()`、`to_arrow()` は Arrow から変換し、パイプラインはバッチを読む間も自分のスレッドで動く。pyarrow がなければ、これまでどおり Python の値で受け取る。

```python
p = hoppin.scan_csv("orders.csv").cast(amount="decimal(12,2)")

p.collect_arrow()                # pyarrow.Table
p.collect_polars()               # polars.DataFrame
for batch in p.iter_batches(batch_size=100_000):
    ...                          # pyarrow.RecordBatch（パイプラインの実行中に届く）
s = p.arrow_stream()             # Arrow を読めるライブラリならどれでも: pyarrow.table(s)、polars.DataFrame(s)、DuckDB
t = p.collect()
t.to_pandas(dtype_backend="pyarrow")   # Arrow 型の pandas: 小数は正確なまま、Python オブジェクトを作らない
```

`iter_batches` はメモリーに数バッチしか持たないので、メモリーに収まらない結果もバッチごとに処理できる。途中でやめるとパイプラインも止まる。ストリームは 1 回だけ読める。パイプラインのエラーは、エンジンのメッセージのまま `HoppinError` になる。`to_pandas()` は正確な小数を `decimal.Decimal` オブジェクトにするため、大きな小数列ではそこが遅い。`dtype_backend="pyarrow"` なら `decimal128` のまま保つ。Jupyter では、`Table` が先頭 10 行を列の型つきの HTML 表で表示する。

5 列（整数、小数、文字列、日付、浮動小数点）100 万行で（4 コア、Linux）、`collect()` は Parquet ファイルから約 0.5 秒、型変換つきの CSV ファイルから約 0.8 秒（0.8.1 では約 1.9 秒）。そのあとの `to_pandas(dtype_backend="pyarrow")` は約 1 ミリ秒、`to_pandas()` は小数列を除けば 0.03 秒（小数列を `decimal.Decimal` オブジェクトにすると 0.4 秒）。

## パイプラインを組み立てる

`scan_csv`、`scan_excel`、`scan_json`、`scan_parquet`、`scan_xml`、`scan_db` は、何も読まずにパイプラインを始める。各メソッドはステップを 1 つ足した新しいパイプラインを返すので、1 つのパイプラインを何通りにも続けられる。`collect()`、`write_...` メソッド、`run()` を呼ぶまでは何も実行しない。

```python
orders = (
    hoppin.scan_csv("orders.csv", encoding="cp932")
    .cast(金額="decimal(12,0)", 日付="date")
    .filter("金額 >= 0 and 区分 in ('通常', '返品')")
    .calc(税込="round(金額 * 1.1)")
)

stores = hoppin.scan_excel("stores.xlsx").select("店舗コード", "店舗名")

(orders
    .lookup(stores, keys="店舗コード", values=["店舗名"])
    .group_by(["店舗名"], 売上="sum(税込)", 件数="count()")
    .sort("売上 desc")
    .write_excel("店舗別売上.xlsx"))
```

| メソッド | ステップ |
|---|---|
| `filter(condition)` | `filter` |
| `select(*columns)` | `select` |
| `remove(*columns)` | `remove` |
| `rename({...})` または `rename(old="new")` | `rename` |
| `calc(new="式")` | `calc` |
| `cast(column="decimal(12,2)")` | `cast` |
| `constant(column="text")` | `constant` |
| `if_null({...}, all=None)` | `if-null` |
| `sort(*columns)` | `sort` |
| `group_by(group, name="sum(x)")` | `group-by` |
| `unique(*columns)` | `unique` |
| `join(other, keys, how="inner")` | `join` |
| `lookup(other, keys, values)` | `lookup` |
| `append(other)` | `append` |
| `step(type, **settings)` | 任意のステップ |

式と集計関数はパイプライン定義と同じ（[計算式](pipelines.ja.md#計算式)）。

パイプラインの実行と結果の取り出しには、次のものを使う。

- **行を受け取る:** `collect()` は行を `Table` として返す。`table.report` で実行の内容がわかる。
- **列を確かめる:** `columns` は最後のステップの後の列、`check()` は各ステップの後の列を返す。どちらも行は読まない。
- **書き出す:**
  - `write_csv(file, encoding=None)`、`write_excel(file, sheet=None)`、`write_json(file)`、`write_parquet(file)` はファイルに書く。
  - `write_db(url, table, mode=None, keys=None, truncate=None)` はテーブルに 1 トランザクションで取り込む。`mode` は `upsert`・`update`・`delete`・`insert-new`。
- **定義として使う:**
  - `to_toml()` はパイプライン定義を返し、`save(path)` はそれをファイルに書く。
  - 保存したパイプラインは、出力で終わっていれば `hoppin run`・サーバー・Web UI で Python なしに実行できる。
- **パラメーター:** `params(NAME="value")` で `${NAME}` の既定値を決める。`collect`・`run`・`write_...` も `params={...}` を取る。

パスワードはコードに書かない。`"postgres://app:${PG_PASSWORD}@db/sales"` と書けば、`${PG_PASSWORD}` は実行時に環境変数から読む。

## エラー

問題はどれも `hoppin.HoppinError` になる。メッセージはコマンドラインと同じく、どこが悪いかと直し方を示す。

- ファイルがない
- 列名の誤り（意図したと思われる名前も示す）
- 設定の誤り
- 型に合わない値

## ソースからビルドする

```sh
pip install maturin
cd crates/hoppin-python
maturin develop          # Rust 部分をビルドし、有効な virtualenv にパッケージを入れる
python -m pytest tests
```
