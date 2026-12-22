# ベンチマーク

[English](README.md) | 日本語

Hoppin の速度とメモリ使用量、および各計測の再現方法をまとめています。どの数値にも、バージョン・計測機・方法・比較の限界を書いた記録（英語）へのリンクがあります。

## 結果の要約

### Apache Hop 2.20 との比較

| 処理 | Hoppin | Apache Hop | Hop ÷ Hoppin | 記録 |
|---|---:|---:|---:|---|
| CSV の読み込み、1,000 万行（3 文字コード） | 2.1〜2.2 秒、9 MiB | 8.7〜12.0 秒、463〜524 MB | 4.0〜5.8 倍 | [CSV](csv-hop-2026-12-16.md) |
| CSV の UTF-8 への変換、1,000 万行（3 文字コード） | 2.0〜2.5 秒、9 MiB | 10.0〜13.2 秒、456〜545 MB | 5.0〜5.3 倍 | [CSV](csv-hop-2026-12-16.md) |
| CSV → Snowflake、10 万行 | 6.3 秒、27 MB | 10.5 秒、456 MB | 1.7 倍 | [Snowflake](snowflake/results-shared-s3-100k-2026-12-19.md) |
| CSV → Snowflake、100 万行 | 7.8 秒、57 MB | 14.2 秒、514 MB | 1.8 倍 | [Snowflake](snowflake/results-shared-s3-quoted-2026-12-19.md) |
| CSV → Snowflake、1,000 万行 | 16.9 秒、68 MB | 34.6 秒、523 MB | 2.0 倍 | [Snowflake](snowflake/results-shared-s3-10m-2026-12-19.md) |
| Excel → Snowflake、10 万行 | 5.7 秒、27 MB | 11.1 秒、848 MB | 2.0 倍 | [Snowflake](snowflake/results-shared-s3-excel-2026-12-19.md) |

計測機は Mac M4（16 GB）です。次の点に注意して読んでください。

- 時間には起動時間を含みます。Hop の起動は 1.29 秒で、これを除くと CSV は読み込みが 3.4〜5.1 倍、変換が 4.3〜4.8 倍です。
- CSV の行は 2026-12-16 のビルド（cd14b53、0.2.0 より前）と、一度だけ行った Hop の計測によるものです。それ以降のビルドとの比較は、別のマシンでだけ行っています（下記）。
- Snowflake の行は、同じ S3 ステージを経由し、結果のデータも同じです。ただし、ロードの検査と履歴の記録方法は両製品で異なります。同一の実装どうしの比較ではなく、この手順どうしの比較です。
- Hop とまだ比較していないもの: Snowflake を使わない Excel 処理、結合、ソート、集計。Hop 以外の製品（Pentaho、Talend、KNIME、Polars、DuckDB）は計測していません。

### Hoppin のバージョン間の比較

すべて同じクラウド VM で計測した 100 万行（Excel は 30 万行）の 7 回の中央値です。main は未リリースの 6775336 です。この VM は 30% ほどぶれるため、意味があるのは大きな差だけです。[記録](builds-2026-12-22-sort-fix.md)

| 処理 | 0.6.0 | 0.8.10 | main |
|---|---:|---:|---:|
| CSV の読み込み（UTF-8） | 0.34 秒 | 0.32 秒 | 0.34 秒 |
| CP932 → UTF-8 の変換 | 0.32 秒 | 0.34 秒 | 0.33 秒 |
| UTF-8 → CP932 の変換 | 1.63 秒 | 1.63 秒 | 0.58 秒 |
| .xlsx → CSV の変換 | 1.72 秒 | 0.82 秒 | 0.81 秒 |
| 文字列 2 列でのソート（値の種類が少ない） | 2.76 秒 | 3.18 秒 | 2.10 秒 |
| 文字列 2 列でのソート（すべて異なる） | 3.05 秒 | 3.51 秒 | 1.95 秒 |
| 2 列での集計 | 0.92 秒 | 0.98 秒 | 0.62 秒 |
| 絞り込みと計算 | 1.83 秒 | 1.51 秒 | 1.39 秒 |

### Hoppin 単体

| 処理 | 時間 | ピークメモリ | 記録 |
|---|---:|---:|---|
| CSV → 整数への型変換 2 列 → CSV、1,000 万行（Mac M4） | 2.66 秒 | 13 MiB | [CSV の往復](csv-roundtrip-10m-2026-12-20.md) |
| 整数 1,000 万件の標準偏差（Mac M4） | 1.62 秒 | 13 MiB | [標準偏差](stddev-10m-2026-12-19.md) |
| CSV → PostgreSQL、1,000 万行（クラウド VM） | 49.3 秒 | 50 MB | [DB へのロード](load/README.md) |
| CSV → SQLite、1,000 万行（クラウド VM） | 25.4 秒 | 42 MB | [DB へのロード](load/README.md) |

## 目標と達成状況

目標は[ロードマップ](../ROADMAP_ja.md)のものです。

| 目標 | 状況 |
|---|---|
| CSV 100 万行: Hop の 2 倍の速度 | 達成: 2.6〜3.6 倍（0.1.0） |
| CSV 1,000 万行: Hop の 3 倍の速度（最終目標 5 倍） | 達成: 4.0〜5.8 倍。最終目標は、変換（5.0〜5.3 倍）では到達、読み込みでは GB18030 のみ到達 |
| ピークメモリ: Hop の 50% 以下（最終目標 25%） | 達成: 上のすべての処理で約 13% 以下 |
| Excel 10 万行: Hop の 1.5 倍の速度（最終目標 3 倍） | Snowflake を使わない処理は未計測 |
| 結合・集計: Hop と同等（最終目標 2 倍） | 未計測 |
| 10 GB の CSV の単純変換を 512 MB 以下で | 10 GB では未計測。1,000 万行（0.8 GB）まではメモリが増えない |

## 自分で計測する

| スクリプト | 計測内容 |
|---|---|
| [`run.sh`](run.sh) | UTF-8・CP932・GB18030 の CSV に対する `inspect` と `convert` |
| [`compare_builds.py`](compare_builds.py) | 2 つ以上の Hoppin のビルドで CSV・Excel・ソート・集計・式を交互に計測。出力が異なれば停止 |
| [`csv_roundtrip_10m.py`](csv_roundtrip_10m.py) | 型変換を挟む CSV の往復。出力の全バイトを検査 |
| [`stddev_10m.py`](stddev_10m.py) | 標準偏差。正確な値と照合 |
| [`load/load_tests.py`](load/README.md) | SQLite・PostgreSQL・MySQL・SQL Server・Oracle へのロード。合計・重複・中断・増分も検査 |
| [`snowflake/`](snowflake/README.md) | Hoppin と Hop の Snowflake へのロード（アカウントが必要） |

```sh
benchmarks/run.sh              # 1,000,000 行。1,000 万行なら benchmarks/run.sh 10000000

cargo build --release -p hoppin
cargo build --release -p hoppin-csv --example gen_sales
python3 benchmarks/compare_builds.py \
  --generator target/release/examples/gen_sales \
  --build old=/path/to/other/hoppin --build new=target/release/hoppin \
  --rows 1000000 --runs 5 --output /tmp/builds.json
```

`run.sh` と `load_tests.py` の結果は `benchmarks/results/` に書き出され、コミットされません。CSV は `gen_sales` で生成する日本語の売上データ（`伝票番号,売上日,店舗,商品名,...`）で、半角カナ、CP932 の拡張文字、引用符で囲んだカンマを含みます。

## 記録を追加するとき

- リリースビルドを使い、コミット、計測機、OS、実行回数、比較相手のバージョンを書く。
- 1 回空回ししてから、3 回以上の中央値を載せる。ビルドどうしの比較は交互に実行する。クラウド VM は 30% ほどぶれることがあるため、それより小さい差は、多数の計測で一致しない限り誤差とみなす。
- 出力（ハッシュ・行数・合計）を毎回、計測時間の外で検査する。
- その比較で分からないことを書く。
- Linux の `measure.py` は、Python 自身のメモリ（約 13 MB）より小さい値を報告できない。`compare_builds.py` は対象プロセス自身のピークを読む。
- `<内容>-<日付>.md` として保存し、個々の計測値を同名の `.json` に入れ、下の一覧に追加する。古い記録の数値は書き換えない。

## 記録の一覧

記録はすべて英語です。

| 日付 | 記録 | 計測機 |
|---|---|---|
| 2026-12-22 | [0.6.0・0.8.10・ソート修正後の main](builds-2026-12-22-sort-fix.md) | クラウド VM |
| 2026-12-22 | [0.6.0・0.8.10・main](builds-2026-12-22.md) | クラウド VM |
| 2026-12-20 | [型変換を挟む CSV の往復、1,000 万行](csv-roundtrip-10m-2026-12-20.md) | Mac M4 |
| 2026-12-19 | [標準偏差、1,000 万行](stddev-10m-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake、共通の S3 ステージ: [10 万行](snowflake/results-shared-s3-100k-2026-12-19.md)、[100 万行](snowflake/results-shared-s3-quoted-2026-12-19.md)、[1,000 万行](snowflake/results-shared-s3-10m-2026-12-19.md)、[Excel](snowflake/results-shared-s3-excel-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake、以前の構成: [最初の計測](snowflake-2026-12-19.md)、[ステージが異なる比較](snowflake/results-hop-hoppin-2026-12-19.md)、[CSV 修正前の 100 万行](snowflake/results-shared-s3-2026-12-19.md) | Mac M4 |
| 2026-12-19 | Snowflake、Hoppin 内部の比較: [射影のプッシュダウン](snowflake/results-projection-2026-12-19.md)、[集計のプッシュダウン](snowflake/results-group-2026-12-19.md)、[1,000 万行のプロファイル](snowflake/profile-hoppin-10m-2026-12-19.md)、[decimal の実験](snowflake/results-decimal-experiment-2026-12-19.md)、[CPU の採取](snowflake/sample-cpu-100k-2026-12-19.md) | Mac M4 |
| 2026-12-17 | [DB へのロード](load/README.md) | クラウド VM |
| 2026-12-16 | [Apache Hop との CSV の比較](csv-hop-2026-12-16.md) | Mac M4 |
| 2026-12-16〜17 | [ビルド間の計測、0.1.0〜0.6.0](history-2026-12.md) | クラウド VM |
