# ベンチマーク

[English](README.md) | 日本語

[CSVStormでのCSV読み取り精度](csvstorm-2027-01-01.md)：崩れたCSV 69ファイル。

[高度なLookupの受入性能基準](reliability-lookup-2026-12-27.ja.md)：8つの一致モードと時点照合を、入力100万行・マスター10万キーで測定し、全出力行を照合しました。以下のHop比較とは別の、現在のビルドの基準値です。

**Apache Hop の代表的なパイプライン 6 種類が、Hoppin では 100 万行で 6.4〜25 倍速く動きます**（Excel は 10 万行）。1,000 万行でも 3.6〜7.0 倍速く、使うのは同じ `.hpl` ファイル、出力される行も同じです。起動は数ミリ秒で、10 GB の CSV も 13 MiB のメモリで 42 秒で変換します。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-time.ja.dark.svg">
  <img src="charts/hop-time.ja.light.svg" alt="100 万行の 6 つのパイプラインの処理時間。Hoppin は 0.23〜1.41 秒、Apache Hop は 4.93〜8.98 秒">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/hop-memory.ja.dark.svg">
  <img src="charts/hop-memory.ja.light.svg" alt="同じパイプラインのピークメモリ。Hoppin は 24〜329 MiB、Apache Hop は 528〜1,026 MiB">
</picture>

このページのどの数値にも、バージョン・計測機・方法・比較の限界を書いた記録（英語）へのリンクがあります。[自分で計測する](#自分で計測する)こともできます。

## 結果の要約

### Apache Hop 2.20 と同じパイプラインでの比較

Hoppin 0.8.33 が各 `.hpl` ファイルを無修正で取り込んで実行しました。4 CPU の Linux クラウド VM で計測した中央値で、起動時間を含みます。出力の行は毎回照合しています。[記録](hop-2026-12-29-0.8.33.md)

| パイプライン | Hoppin、100 万行 | Hop、100 万行 | 速度 | Hoppin、1,000 万行 | Hop、1,000 万行 | 速度 |
|---|---:|---:|---:|---:|---:|---:|
| Excel → CSV（10 万行） | 0.23 秒 | 5.69 秒 | **25.0 倍** | – | – | – |
| CSV、CP932 → UTF-8 | 0.31 秒 | 5.27 秒 | **16.9 倍** | 3.16 秒 | 22.20 秒 | **7.0 倍** |
| 2 列での集計（合計と件数） | 0.34 秒 | 4.93 秒 | **14.7 倍** | 3.40 秒 | 15.25 秒 | **4.5 倍** |
| 10 万行のマスタを参照 | 0.64 秒 | 6.73 秒 | **10.5 倍** | 4.84 秒 | 24.74 秒 | **5.1 倍** |
| 絞り込みと計算 | 0.67 秒 | 6.32 秒 | **9.4 倍** | 6.40 秒 | 30.31 秒 | **4.7 倍** |
| 文字列 2 列でのソート | 1.41 秒 | 8.98 秒 | **6.4 倍** | 14.55 秒 | 53.06 秒 | **3.6 倍** |

起動には Hop が 2.8 秒、Hoppin が 5 ミリ秒かかり、小さなジョブほどこの差が効きます。起動時間を除くと、100 万行で 4.4〜13 倍、1,000 万行で 3.5〜6.1 倍です。

この時間は[0.8.18 の記録](hop-2026-12-26-0.8.18.md)と直接は比べられません。計測した VM が異なります。

### CSV のコマンドと Snowflake へのロード（Apache Hop 2.20 との比較）

`hoppin inspect` と `hoppin convert` はパイプラインのエンジンを通らないため、CSV の読み込みや変換では最速です。計測機は Mac M4（16 GB）です。

| 処理 | Hoppin | Apache Hop | Hop ÷ Hoppin | 記録 |
|---|---:|---:|---:|---|
| CSV の読み込み、1,000 万行（3 文字コード） | 2.1〜2.2 秒、9 MiB | 8.7〜12.0 秒、463〜524 MB | 4.0〜5.8 倍 | [CSV](csv-hop-2026-12-16.md) |
| CSV の UTF-8 への変換、1,000 万行（3 文字コード） | 2.0〜2.5 秒、9 MiB | 10.0〜13.2 秒、456〜545 MB | 5.0〜5.3 倍 | [CSV](csv-hop-2026-12-16.md) |
| CSV → Snowflake、10 万行 | 6.3 秒、27 MB | 10.5 秒、456 MB | 1.7 倍 | [Snowflake](snowflake/results-shared-s3-100k-2026-12-19.md) |
| CSV → Snowflake、100 万行 | 7.8 秒、57 MB | 14.2 秒、514 MB | 1.8 倍 | [Snowflake](snowflake/results-shared-s3-quoted-2026-12-19.md) |
| CSV → Snowflake、1,000 万行 | 16.9 秒、68 MB | 34.6 秒、523 MB | 2.0 倍 | [Snowflake](snowflake/results-shared-s3-10m-2026-12-19.md) |
| Excel → Snowflake、10 万行 | 5.7 秒、27 MB | 11.1 秒、848 MB | 2.0 倍 | [Snowflake](snowflake/results-shared-s3-excel-2026-12-19.md) |

- 時間には起動時間を含みます（この Mac で Hop は 1.29 秒）。これを除くと CSV は読み込みが 3.4〜5.1 倍、変換が 4.3〜4.8 倍です。
- CSV の行は 2026-12-16 のビルド（cd14b53、0.2.0 より前）によるものです。
- Snowflake の行は、同じ S3 ステージを経由し、結果のデータも同じです。ただし、ロードの検査と履歴の記録方法は両製品で異なります。

### Polars 2.2.0・DuckDB 2.0.1 との比較

100 万行では、4 CPU をすべて使う Polars と DuckDB が、次のどの処理でも Hoppin より速い結果でした。Hoppin 0.8.34 はほとんどの処理でメモリが少なく、10 万行では起動が 5 ミリ秒なので専用ステップが最速です。CSV を読んで CSV を書き、出力の行は同じです。[記録](engines-2026-12-30.md)

| 処理（100 万行） | Hoppin の専用ステップ | Polars | Hoppin の `sql` | DuckDB |
|---|---:|---:|---:|---:|
| 行の絞り込み | 0.53 秒 | 0.30 秒 | 1.25 秒 | 0.41 秒 |
| 2 列の計算 | 0.73 秒 | 0.28 秒 | 1.65 秒 | 0.43 秒 |
| 2 列で集計 | 0.32 秒 | 0.21 秒 | 1.56 秒 | 0.26 秒 |
| 文字列 3 列でソート | 1.31 秒 | 0.36 秒 | 2.30 秒 | 0.50 秒 |
| 10 万行の表を左結合 | 1.15 秒 | 0.31 秒 | 1.60 秒 | 0.43 秒 |
| 3 列の重複除去 | 0.48 秒 | 0.22 秒 | 0.95 秒 | 0.26 秒 |
| グループ内の直前の値 | 1.52 秒 | 0.46 秒 | 3.51 秒 | 0.67 秒 |

### Faucet 1.19.0 との比較

Faucet も Rust 製のネイティブプログラムなので、この差は Java や起動時間によるものではありません。クラウド VM での 100 万行の計測で、対象は出力の 2 処理だけです。[記録](faucet-2026-12-26.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/faucet-time.ja.dark.svg">
  <img src="charts/faucet-time.ja.light.svg" alt="CSV → JSON Lines は Hoppin 0.45 秒、Faucet 2.40 秒。SQLite → JSON Lines は Hoppin 0.95 秒、Faucet 17.71 秒">
</picture>

| 処理 | Hoppin | Faucet | 速度 |
|---|---:|---:|---:|
| SQLite → JSON Lines | 0.95 秒、20 MiB | 17.71 秒、61 MiB | **18.7 倍** |
| CSV → JSON Lines | 0.45 秒、19 MiB | 2.40 秒、63 MiB | **5.4 倍** |

Pentaho、Talend、KNIME、Polars、DuckDB は計測していません。

### 0.8.11 から 0.8.17 への変化

同じクラウド VM で 100 万行（Excel は 30 万行）を交互に 7 回ずつ計測した中央値です。PGO は Windows の ZIP、コンテナイメージ、ほとんどの Python wheel で使う、プロファイルに基づく最適化ビルドです。[記録](builds-0.8.17-2026-12-26.md)

| 処理 | 0.8.11 | 0.8.17 | 0.8.17 PGO | 速度（PGO） |
|---|---:|---:|---:|---:|
| 絞り込みと計算 | 1.80 秒 | 1.16 秒 | 0.97 秒 | 1.9 倍 |
| 2 列での集計 | 0.75 秒 | 0.55 秒 | 0.42 秒 | 1.8 倍 |
| .xlsx → CSV の変換 | 1.09 秒 | 0.74 秒 | 0.67 秒 | 1.6 倍 |
| 文字列 2 列でのソート（すべて異なる） | 1.94 秒 | 1.44 秒 | 1.37 秒 | 1.4 倍 |
| SQLite → CSV | 1.26 秒 | 0.91 秒 | 0.90 秒 | 1.4 倍 |
| 文字列 2 列でのソート（値の種類が少ない） | 2.09 秒 | 1.67 秒 | 1.59 秒 | 1.3 倍 |
| CP932 → UTF-8 の変換 | 0.29 秒 | 0.27 秒 | 0.24 秒 | 1.2 倍 |
| UTF-8 → CP932 の変換 | 0.55 秒 | 0.52 秒 | 0.47 秒 | 1.2 倍 |
| CSV → .xlsx の変換 | 0.34 秒 | 0.35 秒 | 0.31 秒 | 1.1 倍 |
| CSV の読み込み（UTF-8） | 0.30 秒 | 0.31 秒 | 0.31 秒 | 同じ |

以前のリリースは [0.8.10 と 0.8.11](builds-0.8.11-2026-12-23.md)、[0.6.0 と 0.8.10](builds-2026-12-22-sort-fix.md) を参照してください。

### Hoppin 単体

| 処理 | 時間 | ピークメモリ | 記録 |
|---|---:|---:|---|
| 10 GB の CSV を CP932 → UTF-8 に変換、1 億 5,200 万行（クラウド VM） | 42.3 秒 | 13 MiB | [起動とメモリ](footprint-2026-12-26.md) |
| `hoppin serve` の起動から応答まで（クラウド VM） | 11 ミリ秒 | 待機時 19 MiB | [起動とメモリ](footprint-2026-12-26.md) |
| CSV → 整数への型変換 2 列 → CSV、1,000 万行（Mac M4） | 2.66 秒 | 13 MiB | [CSV の往復](csv-roundtrip-10m-2026-12-20.md) |
| 整数 1,000 万件の標準偏差（Mac M4） | 1.62 秒 | 13 MiB | [標準偏差](stddev-10m-2026-12-19.md) |
| CSV → PostgreSQL、1,000 万行（クラウド VM） | 49.3 秒 | 50 MB | [DB へのロード](load/README.md) |
| CSV → SQLite、1,000 万行（クラウド VM） | 25.4 秒 | 42 MB | [DB へのロード](load/README.md) |

## 目標と達成状況

目標は[ロードマップ](../ROADMAP_ja.md)のものです。

| 目標 | 状況 |
|---|---|
| CSV 100 万行: Hop の 2 倍の速度 | 達成: 取り込んだパイプラインで 18.0 倍、コマンドで 2.6〜3.6 倍（0.1.0） |
| CSV 1,000 万行: Hop の 3 倍の速度（最終目標 5 倍） | 最終目標まで達成: 取り込んだパイプラインで 8.5 倍、コマンドで 4.0〜5.8 倍 |
| Excel 10 万行: Hop の 1.5 倍の速度（最終目標 3 倍） | 最終目標まで達成: 27.0 倍 |
| 結合・集計: Hop と同等（最終目標 2 倍） | 最終目標まで達成: マスタ参照 5.5〜11.6 倍、集計 4.0〜9.9 倍 |
| ピークメモリ: Hop の 50% 以下（最終目標 25%） | 達成: ほとんどのパイプラインで 4〜11%、ソートは 25〜33% |
| 10 GB の CSV の単純変換を 512 MB 以下で | 達成: 13 MiB |
| コマンドの起動を 100 ms 以内で | 達成: 3.5 ms |
| サーバーの起動を 1 秒以内、待機時のメモリを 80 MB 以下で | 達成: 11 ms、19 MiB |

## 自分で計測する

| スクリプト | 計測内容 |
|---|---|
| [`run.sh`](run.sh) | UTF-8・CP932・GB18030 の CSV に対する `inspect` と `convert` |
| [`compare_builds.py`](compare_builds.py) | 2 つ以上の Hoppin のビルドで CSV・Excel・SQLite・ソート・集計・式を交互に計測。出力が異なれば停止 |
| [`compare_hop.py`](compare_hop.py) | 同じ `.hpl` ファイルを Apache Hop と Hoppin で計測。行が異なれば停止 |
| [`compare_faucet.py`](compare_faucet.py) | CSV と SQLite から JSON Lines への出力を Faucet と Hoppin で計測。行が異なれば停止 |
| [`footprint.py`](footprint.py) | 起動時間、待機中のサーバーのメモリ、10 GB の変換 |
| [`csv_roundtrip_10m.py`](csv_roundtrip_10m.py) | 型変換を挟む CSV の往復。出力の全バイトを検査 |
| [`stddev_10m.py`](stddev_10m.py) | 標準偏差。正確な値と照合 |
| [`load/load_tests.py`](load/README.md) | SQLite・PostgreSQL・MySQL・SQL Server・Oracle へのロード。合計・重複・中断・増分も検査 |
| [`snowflake/`](snowflake/README.md) | Hoppin と Hop の Snowflake へのロード（アカウントが必要） |

公開のたびに `Performance history` ワークフローが直前の版と速度を比べ、結果を
[`bench-history` ブランチ](https://github.com/kent-tokyo/hoppin/tree/bench-history)
に追記します(このブランチは、追加後の最初の公開でできます)。記録には中央値と最速・最遅を残します。10% を超えて遅く、倍の回数で測り直しても遅い処理があれば、結果を記録したあとにワークフローを失敗にします。同じソースから作った 2 つのビルドでも 5% ほど差が出ます。

```sh
benchmarks/run.sh              # 1,000,000 行。1,000 万行なら benchmarks/run.sh 10000000

cargo build --release -p hoppin
cargo build --release -p hoppin-csv --example gen_sales
python3 benchmarks/compare_builds.py \
  --generator target/release/examples/gen_sales \
  --build old=/path/to/other/hoppin --build new=target/release/hoppin \
  --rows 1000000 --runs 5 --output /tmp/builds.json
```

`run.sh` と `load_tests.py` の結果は `benchmarks/results/` に書き出され、コミットされません。同じ条件（PGO の有無をそろえる）で 2 つの版を比べるには、GitHub Actions の **Benchmark** ワークフローを実行します（週 1 回も動きます）。最新リリースとブランチを同じランナーでビルドし、15% を超えて遅い処理があれば失敗します。CSV は `gen_sales` で生成する日本語の売上データ（`伝票番号,売上日,店舗,商品名,...`）で、半角カナ、CP932 の拡張文字、引用符で囲んだカンマを含みます。

## 記録を追加するとき

- リリースビルドを使い、コミット、計測機、OS、実行回数、比較相手のバージョンを書く。
- 1 回空回ししてから、3 回以上の中央値を載せる。ビルドどうしの比較は交互に実行する。クラウド VM は 30% ほどぶれることがあるため、それより小さい差は、多数の計測で一致しない限り誤差とみなす。
- 出力（ハッシュ・行数・合計）を毎回、計測時間の外で検査する。
- その比較で分からないことを書く。
- Linux の `measure.py` は、Python 自身のメモリ（約 13 MB）より小さい値を報告できない。`compare_builds.py` は対象プロセス自身のピークを読む。
- `<内容>-<日付>.md` として保存し、個々の計測値を同名の `.json` に入れ、下の一覧に追加する。古い記録の数値は書き換えない。
- このページのグラフは `python3 benchmarks/charts.py` が JSON の記録から描く。

## 記録の一覧

記録はすべて英語です。

| 日付 | 記録 | 計測機 |
|---|---|---|
| 2026-12-31 | [インストールから初回実行まで、0.8.40（英語）](first-run-2026-12-31.md) | クラウド VM |
| 2026-12-30 | [Polars 2.2.0・DuckDB 2.0.1 と Hoppin 0.8.34 の比較](engines-2026-12-30.md) | クラウド VM |
| 2026-12-30 | [`fuzzy-lookup` の高速化前後](fuzzy-2026-12-30.md) | クラウド VM |
| 2026-12-29 | [JSON Lines への出力、Faucet 1.19.0 と Hoppin 0.8.33](faucet-2026-12-29.md) | クラウド VM |
| 2026-12-29 | [Apache Hop 2.20 と Hoppin 0.8.33 で同じパイプラインを実行](hop-2026-12-29-0.8.33.md) | クラウド VM |
| 2026-12-26 | [Apache Hop 2.20 と Hoppin 0.8.18 で同じパイプラインを実行](hop-2026-12-26-0.8.18.md) | クラウド VM |
| 2026-12-26 | [Apache Hop 2.20 と Hoppin 0.8.17 で同じパイプラインを実行](hop-2026-12-26.md) | クラウド VM |
| 2026-12-26 | [JSON Lines への出力、Faucet 1.19.0 と Hoppin 0.8.17](faucet-2026-12-26.md) | クラウド VM |
| 2026-12-26 | [起動、待機中のサーバー、10 GB のファイル、0.8.17](footprint-2026-12-26.md) | クラウド VM |
| 2026-12-26 | [0.8.11 と 0.8.17、通常ビルドと PGO](builds-0.8.17-2026-12-26.md) | クラウド VM |
| 2026-12-23 | [Apache Hop 2.20 と Hoppin 0.8.11 で同じパイプラインを実行](hop-2026-12-23.md) | クラウド VM |
| 2026-12-23 | [JSON Lines への出力、Faucet 1.19.0 と Hoppin 0.8.11](faucet-2026-12-23.md) | クラウド VM |
| 2026-12-23 | [起動、待機中のサーバー、10 GB のファイル](footprint-2026-12-23.md) | クラウド VM |
| 2026-12-23 | [プロファイルに基づく最適化の有無、0.8.11](pgo-0.8.11-2026-12-23.md) | クラウド VM |
| 2026-12-23 | [0.8.10・0.8.11](builds-0.8.11-2026-12-23.md) | クラウド VM |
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
