# Hoppin

[![Latest release](https://img.shields.io/github/v/release/kent-tokyo/hoppin?label=release)](https://github.com/kent-tokyo/hoppin/releases/latest)
[![crates.io version](https://img.shields.io/crates/v/hoppin)](https://crates.io/crates/hoppin)
[![PyPI version](https://img.shields.io/pypi/v/hoppin)](https://pypi.org/project/hoppin/)
[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)
[![Ask DeepWiki](docs/assets/ask-deepwiki.svg)](https://deepwiki.com/kent-tokyo/hoppin)

[English](README.md) | 日本語 | [简体中文](README_zh-Hans.md)

**シングルバイナリで動く、軽量・高速な ETL ツール。** Hoppin は Rust 製の ETL ツールで、Apache Hop からの乗り換え先として設計しています。CSV・Excel・JSON・Parquet・データベース・REST API から Snowflake・PostgreSQL・MySQL・SQL Server・Oracle などへデータを取り込み、Hop から変換したパイプラインとワークフローを実行し、指定した期間のデータを安全に洗い替えます。どんな文字コードの業務ファイルも読め、日本語・中国語・韓国語のデータには特に強く対応しています。

![実行後のパイプライン編集画面。売上明細の CSV を絞り込み、支店ごとに集計して CSV に出力している。各ステップの下に行数、下部に集計結果のプレビューを表示](docs/images/pipeline-editor.ja.png)

> Hoppin は開発中（0.x、現在のリリースは 0.8.17）です。「プレビュー版」と書いたもの以外は、以下はすべて現在使えます。今後の予定は [ROADMAP_ja.md](ROADMAP_ja.md)、リリースごとの変更点は [CHANGELOG.md](CHANGELOG.md)（英語）を参照してください。

## Hoppin の特長

- **軽量・高速**: JVM 不要のシングルバイナリ。[ベンチマーク](benchmarks/README.ja.md)では Apache Hop のパイプライン 6 種類が、無修正の取り込みで 100 万行（Excel は 10 万行）で 3.6〜22 倍、1,000 万行で 1.7〜3.6 倍速く動き、10 GB の CSV も 14 MiB のメモリで 42 秒で変換
- **Apache Hop からの移行先**: `hoppin hop analyze` で Hop プロジェクトの移行に必要な作業を報告し、`hoppin hop import` で `.hpl` / `.hwf` を Hoppin のパイプライン・ワークフローに変換、`hoppin hop compare` で出力が一致するかを確認
- **ファイルから DB・DWH へ**: CSV、Excel（Apache POI で読めないファイルを含む）、JSON、Parquet、REST API、S3、SFTP から Snowflake、PostgreSQL、MySQL / MariaDB、SQL Server、Oracle、SQLite へ。一括ロード、upsert、増分読み込みに対応
- **安全な洗い替え**: 新しいデータを検証したうえで、指定した月（または日）だけを 1 トランザクションで入れ替え。取込履歴と Webhook 通知付き
- **パイプライン・ワークフロー・Web エディター**: 結合、ルックアップ、集計、ピボット、緩やかに変化するディメンション、リトライ、スケジュール実行を TOML ファイルまたはビジュアルなキャンバスで

## 多言語・CJK データ

- **レガシー文字コードの判定と変換**: Shift_JIS / CP932、EUC-JP、GBK / GB18030、Big5、EUC-KR / CP949、欧州のコードページ（ハンガリー語・ポーランド語・チェコ語の Windows-1250、Windows-1252 / Latin-1、ISO-8859-2、キリル文字、ギリシャ語、トルコ語、バルト語）、UTF-16、UTF-8（BOM 有無）に対応。ストリーミングで読み、メモリ使用量はファイルサイズに依存しない（0.1.0）
- **文字化け・データ欠損を出さない**: 不正なバイトや出力先の文字コードにない文字は行番号付きで報告し、黙って落としたり `?` に置き換えたりしない。`縺ゅ≠` のような文字化けらしき値も検出（0.1.0）
- **Snowflake の CJK 識別子**: 日本語・中国語・韓国語のテーブル名・列名をそのまま引用符付きで扱う（`hoppin replace --execute`）
- **全角・半角の正規化**: `ＡＢＣ１２３` → `ABC123`、`ｶﾞｲﾄﾞ` → `ガイド` を選択可能。CP932 出力時の波ダッシュ問題（`〜` と `～`）にも対応（0.1.0）
- **和暦の日付**: `令和8年11月4日`、`令和元年5月1日`、`R8.11.4` を日付として認識（0.1.0）
- **UI は日本語・英語・簡体字・繁体字・韓国語**（Web UI プレビュー版）

## Windows で Web UI を起動する

1. [最新版のリリース](https://github.com/kent-tokyo/hoppin/releases/latest)から `hoppin-<version>-windows-x64.zip` をダウンロードします。
2. ZIP をすべて展開し、`hoppin.exe` と同じフォルダーにある `start-hoppin.bat` をダブルクリックします。既定のブラウザーで `http://localhost:4580/` が開きます。実行ファイルと Web UI は ZIP に含まれています。
3. 終了するにはコンソール画面を閉じます。4581 番ポートを使う場合は、端末で `start-hoppin.bat 4581` を実行します。

Docker での起動は[コンテナーガイド](packaging/container/README.ja.md)、DB 取り込みの再開や拒否行の再処理は[復旧ガイド（英語）](docs/recoverable-runs.md)を参照してください。

## クイックスタート: CSV ファイル（0.1.0）

```sh
cargo install hoppin

# ファイルの中身を確認: 文字コード、区切り文字、行数、不正行、列の型
hoppin inspect 売上明細表_202611.csv
```

より速いバイナリが必要な場合は、クローンしたリポジトリでプロファイルに基づく最適化（PGO）ビルドができます（Python 3 と `rustup component add llvm-tools` が必要）。`python3 scripts/pgo_build.py build` で `target/release/hoppin` が作られます。

```text
File           売上明細表_202611.csv (63.0 MB)
Encoding       cp932 (only encoding without invalid bytes)
Delimiter      comma (,)
Header         yes
Rows           1,000,000
Columns        8
Invalid rows   0
Mojibake rows  0
Period         202611

Columns:
  name      type            nulls  max chars
  伝票番号  string              0         10
  売上日    date                0         10
  数量      integer             0          2
  ...
```

```sh
# Snowflake 用に CP932 → UTF-8。変換できない行は rejects.csv へ
hoppin convert 売上明細表_202611.csv out.csv --to utf-8 --reject rejects.csv

# Windows の Excel 用に UTF-8 → CP932（〜 − を ～ － に置き換え）
hoppin convert data.csv for_excel.csv --to cp932 --cp932-compat --crlf
```

gzip 圧縮（`.csv.gz`）のまま読めます。`'data/*.csv'` のようなパターンは OS を問わず Hoppin が展開し、1 件も一致しなければエラーにします。`hoppin doctor` でバージョン・OS・対応文字コードを表示できます（不具合報告用）。

オプション: `--encoding`（既定は自動判定）、`--lang ja|zh-Hans|zh-Hant|ko|hu|de|...`（レガシー文字コードの判別を補助）、`--locale hu|de|en-US|...` または `--decimal comma` / `--date-order dmy`（`1.234,56` や `16.12.2026` など欧州式の数値・日付。ハンガリー式の `2026.12.16.` は常に読める）、`--delimiter`、`--header auto|yes|no`、`--null`、`--normalize-width`、`--json`、`--fail-on-invalid`。詳細は `hoppin inspect --help`、`hoppin convert --help`。

先頭ゼロのコード（`007`、`0120…`）は文字列のまま扱うため、郵便番号や商品コードが数値に変わることはありません。`1,234`、`(1,234)`、`▲1,234`、`△1,234`、`¥1,234` のような金額表記は正確な小数として認識します（浮動小数点は使いません）。`--type 金額=decimal` で列の型を指定すると、合わない値の件数を表示します。`--empty-is-text` を付けると空欄を NULL ではなく空文字として扱います。

2 つの CSV 出力は `hoppin compare-csv` でフィールド単位に比較できます（[詳細](docs/compare-csv.ja.md)）。Web UI でも手元の CSV・TSV を比較できます。ファイルサイズの上限と引用符の検証ルールは CLI と異なります（[Web での比較](docs/output-comparison.ja.md)）。

## Excel ファイル

`hoppin inspect` と `hoppin convert` は Excel ファイル（`.xlsx`・`.xlsm`・`.xlsb`・`.xls`・`.ods`）も読めます。Apache POI で開けないファイルにも対応しています: Strict OOXML、コードページ指定の Excel 95 `.xls`、中身が HTML や CSV の `.xls`、パスワード付きブック、和暦の日付書式。`hoppin convert old.xls out.xlsx` は日付セル・固定した見出し行・CJK フォント付きの `.xlsx` を書き出します。詳細は [Excel 互換性](docs/excel-compat.ja.md)。

## Snowflake・データベースへの取り込み

月次ファイルのうち指定した月だけを安全に洗い替えます。ファイルをいったん一時テーブルに入れて検査し（期間外の行、空の月、正確な合計）、1 トランザクションでその月を削除・登録します。取込履歴と Webhook 通知にも対応しています。

```sh
# ドライラン: SQL を表示
hoppin replace-plan --table SALES.PUBLIC.売上明細 --month-column 対象月 \
  --columns 対象月,売上日,金額 --sum-columns 金額 \
  --period this-month,last-month 'data/売上明細表_*.xlsx'

# Snowflake で実行（接続設定は HOPPIN_SNOWFLAKE_* 環境変数）
hoppin replace --execute …同じオプション… --skip-unchanged --notify-failure https://hooks.slack.com/…

# PostgreSQL / MySQL / MariaDB / SQLite（URL は HOPPIN_DB_URL）
hoppin db load --mode replace …同じオプション…
```

詳細は [期間指定の洗い替え](docs/period-replace.ja.md)、[Snowflake](docs/snowflake.ja.md)、[データベース](docs/databases.ja.md)、[通知](docs/notifications.ja.md)。

## パイプラインとワークフロー

パイプラインは、入力・変換・出力のステップを並べた TOML ファイルです。分岐・合流・エラー経路を持つグラフとして実行します。ワークフローは、パイプライン、子ワークフロー、SQL、ファイル操作を順に実行します。

```toml
format = 1
name = "売上明細の取込"

[parameters]
YM = "202611"

[[steps]]
name = "売上明細"
type = "excel-input"
file = "data/売上明細表_${YM}.xlsx"

[[steps]]
name = "対象行"
type = "filter"
condition = "金額 >= 0"

[[steps]]
name = "出力"
type = "csv-output"
file = "out/売上_${YM}.csv"
```

```sh
hoppin run 売上.toml --param YM=202612      # パイプラインまたはワークフローを実行
hoppin run --check 売上.toml                # 各ステップの列を検査（何も書き込まない）
hoppin run --json --env-file prod.env 月次.toml
hoppin vars --env-file prod.env 月次.toml   # 実行時に使う値と、その値の出どころを一覧表示
```

- **ステップ**: CSV・Excel・データベースの入力と出力、`select`、`rename`、`cast`、`filter`、`calc`（正確な 10 進数の計算と 50 以上の関数）、`map`、`if-null`、`sort`、`group-by`、`unique`、`join`、`lookup`、`db-lookup`、`switch`、`append`、`validate`、`sequence`、`split`、`split-rows`、`json-explode`、`pivot`、`unpivot`、`window`（`lag` / `lead`）、`diff`（一致・変更・新規・削除の判定）、`dimension`（緩やかに変化するディメンション、タイプ 2）。行をためるステップは `memory`（既定 256 MB）の範囲に収め、超えた分は一時ファイルに書き出します。
- **出力の検証**: ファイルとデータベースの出力は確定前に準備・検証します。複数の出力は順に確定するため、途中で失敗すると先の出力が残る場合があります。ワークフローのアクションや外部 API の呼び出しも、後続の失敗前に反映されることがあります。再実行前に実行履歴を確認してください。
- **ワークフロー**: パイプライン・子ワークフローの実行、SQL、ファイルの確認・コピー・移動・削除、サイトの確認（ステータス、証明書の期限）、フォルダー作成、ログ、待機、Webhook 通知、成功、失敗。成功時・失敗時・常に進むホップ、`retries`・`retry-wait` による再試行、`parallel = true` による並列実行。
- **変数**: `--param`、環境変数、`--env-file`、ファイルの既定値の順に優先。`${NAME:-既定値}` で代わりの値を指定できます。`hoppin vars` ではパスワードなどを伏せて表示します。
- **結果**: 終了コードは 0（成功）、2（除外された行あり）、1（エラー）。`--json` で結果を JSON で出力し、スケジューラーやスクリプトから扱えます。

詳しくは [パイプライン定義](docs/pipelines.ja.md)、[ワークフロー](docs/workflows.ja.md)、[パイプラインのテスト](docs/tests.ja.md)（`hoppin test`: ステップの行を期待する CSV と照合）。`hoppin run --check` と Web の編集画面は、結果に表れない失敗や行の二重登録など、設計の間違いになりそうな箇所も警告します。[設計チェック](docs/design-check.ja.md)を参照してください。バージョンアップについては[互換性の方針](docs/compatibility.ja.md)を参照してください。

定義ファイル候補の Git 上の変更は `hoppin git status` で確認できます（[詳細](docs/git-status.ja.md)）。

`hoppin lineage` と Web 画面の「つながり」で、各ジョブが読み書きするテーブルとファイル、依存関係を確認できます（[詳細](docs/lineage.ja.md)）。

## Python

```python
import hoppin

hoppin.run("sales.toml", params={"YM": "202611"})        # パイプライン・ワークフローを実行
hoppin.import_hop("sales.hpl").run(params={"YM": "202611"})  # Apache Hop のファイルを取り込んで実行
df = hoppin.read_excel("売上.xlsx", sheet="明細").to_pandas()
(hoppin.scan_csv("orders.csv", encoding="cp932")         # パイプラインを組み立てる
    .cast(金額="decimal(12,0)")
    .group_by(["支店"], 合計="sum(金額)")
    .write_db("postgres://app:${PG_PASSWORD}@db/sales", "支店別売上", mode="upsert"))
```

行は求められるまで Hoppin のエンジンの中にあり、表は pandas・Polars・Arrow に変換できる。詳しくは [Python](docs/python.ja.md)。

## Apache Hop からの移行

[Apache Hop 移行チュートリアル](docs/hop-migration-tutorial.ja.md)では、サンプルの変換から Hop と Hoppin の出力比較までを試せます。

```sh
hoppin hop analyze ./hop-project            # .hpl / .hwf 1 ファイルでも可
hoppin hop analyze --json --env dev-env.json ./hop-project
hoppin hop import sales.hpl                 # -> sales.hoppin.toml
hoppin hop import monthly.hwf               # ワークフローと、そこから実行するパイプラインをすべて変換
hoppin run sales.hoppin.toml                # 変換したパイプラインを実行
hoppin hop compare --hop ~/tools/hop sales.hpl  # Hop と Hoppin の出力を比較
```

すべてのパイプラインとワークフローを、プロジェクト設定（`project-config.json`、環境ファイル、`metadata/rdbms` の接続）と合わせて読み込み、Hoppin への移行に必要なことを報告します。各パイプライン・ワークフローが現在のバージョンでそのまま移行できるか（Ready / Ready with warnings / Partial / Planned / Unsupported）、Transform・アクションの種類ごとの Hoppin の対応状況、ロードマップの各 Phase で対応できるパイプライン・ワークフローの数、確認が必要な設定（未定義の変数、定義のない接続、実行対象なのに存在しないパイプライン）です。ファイルの変更や実行はしません。`hoppin hop import` はパイプラインを [パイプライン定義](docs/pipelines.ja.md) に、ワークフローを [ワークフロー](docs/workflows.ja.md)（そこから実行するパイプライン・ワークフローも含む）に変換し、`hoppin run` で実行できます。`hoppin hop compare` は Hop と Hoppin の両方で実行して出力を比較します。詳しくは [Apache Hop からの移行](docs/hop-migration.ja.md)。Hop 自身のサンプルプロジェクトをいまどれだけ引き継げるかは [互換性レポート](docs/hop-compat-report.ja.md) を参照。

`hoppin hop import --dry-run --json ./hop-project` で、変換ファイルを書き出す前にプロジェクト全体を確認できます。[一括移行の手順](docs/hop-project-compatibility.ja.md)と [Snowflake 更新の移行手順](docs/hop-snowflake-migration-safety.ja.md)を参照してください。

業務ジョブを移行するときは、[一括変換で使える保護設定](docs/hop-project-compatibility.ja.md)を確認します。変換後は [CSV の出力](docs/compare-csv.ja.md)と [実行記録](docs/compare-runs.ja.md)を照合できます。複数ファイルをまとめて反映する手順は [Snowflake 更新の移行ガイド](docs/hop-snowflake-migration-safety.ja.md)を参照してください。

## Web UI（プレビュー版）

「復旧」画面では、保存した実行の除外行を修正し、検証とプレビューを行ってから再投入できます。[除外行を修正して再投入する手順](docs/recoverable-runs.ja.md)を参照してください。

ステップの一覧は、画面の表示言語を切り替えなくても、対応する各言語の名称で検索できます。

```sh
hoppin serve --open        # http://localhost:4580/
```

![Web UI で CSV ファイルを開いた画面。Shift_JIS（CP932）と判定され、1,200 行・5 列の件数、各列の型、先頭の行を表示](docs/images/check-file.ja.png)

構造化された [HTTP リクエストログ](docs/http-logging.ja.md) は `HOPPIN_HTTP_LOG=json` で有効にできます。

CSV / TSV ファイルをドロップすると、Hoppin がどう読むかを表示します。判定した文字コードとその確度、区切り文字、列の型、取り分けた行、文字化けの疑い、先頭 200 行です。文字コードと区切り文字は画面で変更できます。Excel ファイル（`.xlsx`・`.xlsm`・`.xlsb`・`.xls`・`.ods`）では、行番号と列記号つきでシートそのものを表示します。タブでシートを切り替え、行番号のクリックで見出し行を選び、セルをドラッグするとその範囲（`B3:F200`）だけを読みます。Hoppin の読み取り結果も並べて表示します。

「パイプライン」画面はビジュアルエディターです。一覧からステップを追加し、ドラッグで配置してつなぎ（ホップごとに送る行を「すべて・条件に合う行・合わない行・エラーの行」から選択）、各ステップの設定を入力します。Hoppin のパイプラインファイルや Apache Hop の `.hpl`（Hop での配置どおりに描画）を開けます。変更のたびに Hoppin 自身のパーサーで確認し、`hoppin run` で実行できる `.hoppin.toml` をダウンロードできます。ステップの「行をプレビュー」は、そのステップと前のステップだけを実行し、ホップごとに先頭の行を表示します（何も書き込みません）。「実行」はパイプライン全体を実行し、各ステップを通った行数を実行中からキャンバスに表示します。過去の実行は「履歴」に並び、開く・再実行する・CSV や JSON で書き出すことができます。履歴は `hoppin serve` を起動したフォルダの `.hoppin/history.sqlite` に 90 日間保存されます（パスワードは保存しません。`--history FILE`、`--keep-days N`、`--no-history` で変更できます）。失敗した実行は、ロールバックしたのか一部だけ書き込んだのか（どの出力に行が入ったか、再実行でどう復旧するか）を表示します。「停止」で実行を中断でき、すでに確定した出力や外部サービスへの操作がある場合は実行履歴で確認できます。失敗したワークフローは失敗したアクションから再開でき、除外された行はすべて CSV でダウンロードできます。「定期実行」では、開いているパイプラインやワークフローを一定の分・時間ごと、毎日・指定曜日・毎月（複数の日や第 N 曜日も可）、または `0 9 * * 1-5` のような cron 式で実行できます。保存前に次の実行予定を確認できます。毎日などは、複数の時刻を指定するか、開始から終了の時間帯で繰り返せます（`hoppin serve` の起動中のみ。停止中に逃した回は、再開時に 1 回だけ実行するか飛ばすかをスケジュールごとに選べ、逃した回数を表示します）。パスワードは定期実行に保存しないため、`hoppin serve` の環境変数で渡すか、資格情報ストアに保存してください。データベース接続は他のパイプラインでも使えるよう保存でき、パスワードはコンピューターの資格情報ストア（macOS のキーチェーン、Windows の資格情報マネージャー、Linux の Secret Service）に保存できます（`--no-keychain` で無効化）。「新規」→「ワークフロー」で、ワークフローも同じキャンバスで編集・実行できます。「新規」からはテンプレートも選べ、「検索」でフォルダ内のパイプラインを探して開けます。「テスト」ではフォルダ内のパイプラインテスト（`*.test.toml`）を一覧・実行し、違う行と列を表示します。列の選択・削除・名前変更・型変換のステップでは、入ってくる列を一覧表示し、表で選択・名前変更・型指定ができます。実行が失敗すると止まったステップを強調表示します。変更は元に戻す・やり直す（Ctrl+Z / Ctrl+Shift+Z）ことができ、ステップを自動で並べ直すこともできます。データベース接続（PostgreSQL・MySQL・MariaDB・SQLite）も接続テスト付きで画面から設定でき、パスワードは画面内だけに保持してファイルには書きません。相対パスは `hoppin serve` を起動したフォルダから読みます。データ中の文字はその言語の字形（日本語・簡体字・繁体字・韓国語）で表示し、画面は ja / en / zh-Hans / zh-Hant / ko に対応しています。サーバーは既定で `127.0.0.1` を待ち受けます（`--host` で変更可能）。このコンピューターの外からも接続できる状態で待ち受けるときは、アクセストークンが必要です。起動時にランダムなトークン付きの URL を表示します。固定したい場合は `HOPPIN_SERVE_TOKEN` を設定します（英数字・`-`・`_` で 16 文字以上。設定するとループバックでも必要になります）。`--no-auth` で確認を無効にできます。プログラムからは `Authorization: Bearer <トークン>` を送ります。通信は暗号化されない HTTP なので、信頼できないネットワークでは TLS プロキシを手前に置いてください。パイプラインのステップは設定に応じて外部サービスへアクセスします。

エディターでは、指定した出力先の列名に対して[列名の対応を提案](docs/column-suggestions.ja.md)できます。

定期実行を誰も起動しなくても動かすには、`hoppin service install --folder DIR` で `hoppin serve` をコンピューターの起動時に自分のアカウントで立ち上げます（Linux は systemd ユーザーユニット、macOS は launchd エージェント、Windows は起動時のタスク スケジューラ タスク。`--dry-run` で設定内容を確認、`hoppin service uninstall` で削除）。`hoppin serve --folder DIR` は現在のフォルダではなく DIR で動作します。

1 つの `hoppin serve` を複数の人で使う場合は、`hoppin users add NAME --admin` でユーザー名とパスワードによるログインを有効にできます。パイプライン、ワークフロー、フォルダごとに、閲覧・実行・編集の権限をロールで個別に設定します。[ユーザーとロール](docs/users.ja.md)を参照してください。

UI の開発方法は [web/README.md](web/README.md) を参照してください。

サーバーの [ヘルスチェックとレディネス](docs/server-readiness.ja.md) で HTTP の応答と履歴ストアの読み取り状態を確認できます。

[一覧](docs/library.ja.md) 画面には、フォルダにあるパイプラインとワークフローが並びます。検索、フォルダ・タグ・最後の実行結果での絞り込み、並べ替え、タグ付け、移動ができます。

パイプライン画面には [AI チャット](docs/ai-chat.ja.md) もあります。Claude か OpenAI が開いている処理を解説し、変更を提案します。提案は差分を確認してから適用します。API キーは **設定** 画面で登録します。

## AI クライアント（MCP）

`hoppin mcp` は標準入出力で動く [Model Context Protocol](https://modelcontextprotocol.io/) サーバーです。Claude などの AI クライアントから、ファイルの検査、変換、ロードの計画、パイプラインとワークフローの確認と実行、Apache Hop プロジェクトの解析と取り込みを Hoppin で実行できます。Claude Desktop の設定（`claude_desktop_config.json`）:

```json
{
  "mcpServers": {
    "hoppin": { "command": "hoppin", "args": ["mcp", "--root", "/Users/me/data"] }
  }
}
```

Claude Code: `claude mcp add hoppin -- hoppin mcp --root ~/data`

| ツール | 内容 |
| --- | --- |
| `doctor` | バージョン、文字コード、接続先 |
| `inspect` | CSV / TSV / Excel ファイルの読み取り結果（JSON） |
| `convert` | 新しい CSV / .xlsx ファイルを書き出す（上書きしない） |
| `replace_plan` | Snowflake の期間洗い替えのドライラン |
| `db_check` | CJK の文字が失われるデータベース設定の確認 |
| `db_load_plan` | データベースへのロードのドライラン |
| `pipeline_check` | パイプラインやワークフローを実行せずに確認（`hoppin run --check`） |
| `pipeline_preview` | ローカルの入力を使って指定ステップをプレビュー。列型と件数、経路ごとに最大 100 行を返す |
| `hop_analyze` | Apache Hop のプロジェクトやファイルを Hoppin へ移す見通し（JSON） |
| `hop_import` | Hop のパイプライン、ワークフロー、ユニットテストを Hoppin の定義に変換（新しいファイルだけ） |
| `pipeline_steps` | パイプラインとワークフローのステップ種別、役割、設定項目を一覧表示 |
| `pipeline_validate` | 保存前の TOML やエディター形式の定義を検証。指定ステップをローカルデータで確認できる |
| `load_prepare`、`load_execute` | 端末で確認するためのロード計画を保存し、承認済みの計画を実行 |
| `load_run_status`、`load_run_history` | 承認済みロードの進捗や実行結果を取得 |
| `run_execute`、`test_execute` | `--allow-execute` を付け、`--review-dir` を指定していないセッションでパイプライン、ワークフロー、テストを実行 |

たとえば `pipeline_preview` に `{"definition":"sales.hoppin.toml","step":"月別集計"}` を渡すと、月別集計の結果を確認できます。`--allow-execute` は不要です。一時ディレクトリを使い、パイプラインの出力先には書き込みません。入力は設定したルート内のローカルファイルに限り、パラメーターには `params` または定義の既定値を使います。

保存前の定義は、`pipeline_validate` の `source` に TOML を渡すか、`pipeline` にエディター形式の定義を渡して検証できます。`step` を指定するとローカルデータでそのステップを確認し、警告とステップごとの拒否行数を返します。必要に応じて `base_dir` と `params` も指定できます。ステップを指定しない場合は、入力ファイルを開かずに定義を検証します。

確認済みの計画でロードするには、`--root DATA --review-dir REVIEWS --allow-execute` で起動します。計画と履歴の保存先には、データルートと重ならない既存の専用ディレクトリを指定します（Unix は `chmod 700 REVIEWS`）。`load_prepare` に `kind: "database"` と `db_load_plan` の引数、または `kind: "snowflake"` と `replace_plan` の引数を渡します。担当者は端末で `hoppin mcp review REVIEWS PLAN_ID` を実行し、SQL・入力・接続先・対象期間を確認して計画 ID を入力します。その後、MCP の `load_execute` に `plan_id` を渡すと、承認した入力のコピーを使って一度だけロードします。進捗、失敗箇所、取得できた拒否行数は実行後も `load_run_status` と `load_run_history` から確認できます。従来の `replace_execute` と `db_load_execute` はこの手順に移行します。実行中にホストが停止した場合は、接続先の状態を確認してから新しい計画を作成してください。

既定は安全側です。データを変更するツールは、`--allow-execute` を付けて起動しない限り提供しません。オプションはツールごとの許可リストで確認するため、クライアントが `--execute` を足すことはできません。`convert` と `hop_import` は新しいファイルだけを書きます。`--root DIR` を指定すると、すべてのパスをそのフォルダー内に限定します。パイプライン、ワークフロー、テストの中に書かれたファイルや、そこから実行する定義も対象です（実行中にしか決まらない `${NAME}` を含むパスは拒否します）。`shell` アクションを含むワークフローは実行しません。接続設定はクライアントがサーバーを起動するときの環境変数（`env` に設定する `HOPPIN_DB_URL`、`HOPPIN_SNOWFLAKE_*`）からだけ読むため、パスワードが会話に入ることはありません。

## ドキュメント

インストール手順とコマンドの実行例は、[Hoppin CLI ガイド（英語）](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md)にまとめています。用途別の解説と Rust API リファレンスへのリンクも掲載しています。[crates.io](https://crates.io/crates/hoppin) からインストールできます。

## リポジトリ構成

| パス | 役割 |
|---|---|
| `crates/hoppin-core` | 共通データモデル |
| `crates/hoppin-engine` | 実行エンジン |
| `crates/hoppin-hop` | Apache Hop（`.hpl` / `.hwf`）互換 |
| `crates/hoppin-excel` | Excel の読み込みと `.xlsx` 出力 |
| `crates/hoppin-csv` | CSV・テキストファイル処理 |
| `crates/hoppin-encoding` | 多言語・文字コード |
| `crates/hoppin-snowflake` | Snowflake 連携 |
| `crates/hoppin-db` | PostgreSQL / MySQL / MariaDB / SQLite 連携 |
| `crates/hoppin-server` | Web UI サーバーと API（Axum、UI を同梱） |
| `crates/hoppin-cli` | CLI（パッケージ・バイナリ名 `hoppin`） |
| `crates/hoppin-python` | Python Binding（PyO3） |
| `web/` | Web UI（Svelte 5 + TypeScript） |
| `packaging/windows/` | `start-hoppin.bat` と Windows 版 zip の説明 |
| `benchmarks/` | [ベンチマーク](benchmarks/README.ja.md)（結果・目標・スクリプト） |
| `fixtures/` | 文字コード別の CJK テストファイル、Hop 互換性テスト |
| `docs/` | 仕様・設計メモ |
| `ROADMAP_ja.md` | [ロードマップ](ROADMAP_ja.md) |
| `CHANGELOG.md` | [変更履歴](CHANGELOG.md)（英語） |
| `context.md` | 開発状況・設計判断・残課題 |

## ビルド

```sh
cargo build --workspace
cargo test --workspace
cargo run -p hoppin -- --version
```

## ライセンス

Apache License 2.0。詳細は [LICENSE](LICENSE) を参照してください。
