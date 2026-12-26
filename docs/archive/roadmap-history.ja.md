# 過去のロードマップ（記録）

[English](roadmap-history.md) | 日本語

以前の版の状況説明、v0.8.4 後の優先順位、リリース済みの作業一覧です。現在の計画は[ロードマップ](../../ROADMAP_ja.md)にあります。

## 現状

現行バージョンは 0.8.17（[リリース](https://github.com/kent-tokyo/hoppin/releases)。crates.io: `hoppin`・`hoppin-core`・`hoppin-encoding`・`hoppin-csv`・`hoppin-excel`・`hoppin-db`・`hoppin-engine`・`hoppin-hop`・`hoppin-server`・`hoppin-snowflake`）。実装済み: CJK 文字コードの CSV 読み込みと自動判定、業務の数値表記を含む正確な型推論、Excel 読み込み（Apache POI で読めないファイルを含む）と `.xlsx` 出力、`hoppin inspect` / `convert` / `doctor` / `serve`、CSV・Excel から Snowflake（`hoppin replace --execute`）と PostgreSQL / MySQL / MariaDB / SQLite（`hoppin db load`）への期間洗い替え（`--skip-unchanged` は取込のフィンガープリントで判定）、Webhook 通知、Web UI のプレビュー版（ファイルの確認、5 言語の画面）、AI クライアント向け MCP サーバー（`hoppin mcp`）。0.3.0 で追加: 取込時の列マッピング、欧州の文字コードと数値・日付書式、期間洗い替えの変化量ガード（`--max-change`）、Apache Hop プロジェクトの解析・変換・出力比較（`hoppin hop analyze` / `import` / `compare`）、パイプライン定義ファイル（`hoppin run`）、グラフ型エンジン（分岐・合流・エラー経路・ステップの並列実行）。Phase 0〜2 は 0.3.0 でまとめてリリースし（0.3.0 は crates.io に公開できなかったため 0.3.1 として公開）、0.2.0 は欠番。0.3.1 で追加: 計算式と `calc`・`map`・`if-null` ステップ、ディスク退避付きの `sort`・`group-by`・`unique`（Phase 3）。0.4.0 で追加（Phase 3）: `join`・`lookup`・`db-lookup`・`switch`・`append`・`validate`・`sequence`・`split`・`split-rows`・`pivot`・`unpivot`・`window`（lag / lead）・`diff`。それぞれ Apache Hop の対応する Transform から変換できる。0.4.1 で追加: `dimension`（緩やかに変化するディメンション、タイプ 2）。これで Phase 3 は完了。0.5.0 で追加（Phase 4）: リトライ・並列分岐・通知付きのワークフロー、`.hwf` の取り込み、`--env-file`、`${NAME:-default}`、`hoppin vars`、`hoppin run --json`。0.5.1 で追加（Phase 4.1）: `hoppin hop analyze` のファイルごとの移行状態（Ready / Ready with warnings / Partial / Planned / Unsupported）と、Hop のコピー・移動設定の引き継ぎ。0.6.0 で追加（Phase 5）: SQL Server、Oracle、JSON、REST API 入力、Parquet、Amazon S3、SFTP。PostgreSQL の `COPY`、キーによる upsert / update / delete / insert-new、チェックポイント付きの増分読み込み、`hoppin db copy`。Web のパイプライン・ワークフローエディター。0.6.1 で追加（Phase 5.1）: 同じ時刻の行をキーで区別する増分チェックポイント、遅れて届く行を読み直す `lookback`、最初のコミット前にすべての DB 出力を検証。Web GUI では SQLite に残る実行履歴、スケジュール実行、キャンセル、接続設定の保存、ワークフローの途中再開。0.6.2 で追加（Phase 5.2）: 照合順序に関係なくバイナリ順で比べる増分の文字列キー、キーが分からないときの警告、ローカル状態を Git から除外、実際の Snowflake アカウントでのテスト（任意実行）。Web GUI では出力ごとの実行結果、停止中に過ぎたスケジュールの実行、実行履歴のエクスポート、コンピューター起動時に開始する `hoppin service`。Hop 移行では複数ファイルの一括入力、パイプラインのテスト、対応 Transform の追加。0.6.3 の新機能: パイプラインのテストを型を考慮して照合（`typed` / `strict` / `compatible`、NULL と空文字の区別、時刻の誤判定の修正）。実行できる Hop のユニットテスト 51 件中 43 件が成功。0.7.0 の新機能（Phase 7）: ワークフローのアクション間での行の受け渡し（`to-result` / `from-result`）、Hop の Formula、クロス結合、テンプレートから書く `xml-output`、チェックサム関数、`properties-input`、`file-list` でのファイル内容の読み込みと正規表現によるファイル名指定。Hop 2.20 の integration-tests のファイルの 35.0 % を取り込めるようになり（30.2 % から）、実行できる Hop のユニットテスト 61 件中 51 件が成功。0.7.1 の新機能: Formula の優先順位の修正、大きなキーグループの結合のストリーミング、パイプラインのテストファイルの厳密な読み込み。0.7.2 の新機能: 実行できる Hop のユニットテスト 61 件中 58 件が成功（95 %）。0.7.3 の新機能: Kafka、YAML 入力、`db-query`（行ごとの SQL、件数）、中央値・パーセンタイル・標準偏差、`repeat`、グループ単位・ファイル名指定の `run-each`、`${HOPPIN_DIR}`。Hop の結合テストのファイルの 40.0 % を取り込め、22.0 % は警告なし。0.8.0 の新機能（Phase 8）: Python パッケージ（`pip install hoppin`）。定義の実行、Apache Hop ファイルの取り込み（`hoppin.import_hop(...).validate()` / `.run()`）、pandas・Polars・Arrow に渡せる表への読み込み、パイプラインの組み立て。 0.8.1 で追加: Web のプレビューは DB への書き込みや書き込み API を呼ぶステップを実行しない、NULL を含む整数を pandas で正確に扱う（`Int64`）、型ごとの往復テストと MySQL / MariaDB / PostgreSQL を使う Python テスト、PyPI 公開後のインストールテスト。Hop のユニットテストは 86 件中 78 件が成功。0.8.2 で追加: Python は Arrow C stream インターフェースで行を Arrow のレコードバッチとして受け取る（`iter_batches()`・`collect_arrow()`・`collect_polars()`・`arrow_stream()`）、100 万行の `collect()` が約 2.3 秒から約 0.8 秒に、コピーなしの `to_pandas(dtype_backend="pyarrow")`、Jupyter での表表示、型ヒント。 0.8.3 では macOS の PyArrow 24 との連携で起きる異常終了を修正した。PyPI 公開前に、配布 wheel をインストールし、PyArrow の有無を切り替えて検証する。

次: 0.9.0 Apache Hop 互換性（Phase 9）→ 0.9.1 Pentaho の `.ktr` / `.kjb` の取り込み（Phase 10）→ 0.9.2 ビジュアルな列マッピング（Phase 11）→ 0.9.3 GUI でのステップのデバッグと部分実行（Phase 12）→ 1.0.0 安定性と本番運用（Phase 13）。0.8.x のパッチリリースでは精度・速度・メモリ使用量の改善を続ける。Web GUI（Phase 6）は毎リリースで少しずつ出す。主な比較対象は Apache Hop、Pentaho Data Integration（Kettle）、Talend Studio、KNIME。

0.8.5 では、エディターに定義・出力の比較、実行環境の切り替え、多言語のステップ検索、選択列の並べ替えを追加しました。MCP の定義検証と確認済みロード、Git の変更表示、サーバーのメトリクス・準備状態・リクエストログ・定期実行の失敗通知も利用できます。制約は [CHANGELOG](../../CHANGELOG.md)、固定コーパスを使った測定方法は[互換性レポート](../compatibility-reports.ja.md)を参照してください。

0.8.8 では、復旧画面からの除外行の再投入、MySQL の復旧可能な書き込み、増分取り込みの再読み込みと過去区間の照合を追加しました。整列済み CSV のキー比較と、Hop プロジェクト全体の一括変換の試行にも対応します。対応条件と手順は [CHANGELOG](../../CHANGELOG.md#088---2026-12-21) を参照してください。

0.8.10 では、0.8.9 で取り込めなくなった Apache Hop のファイルの大半（型付きの Text File Input、出力の書式と長さ、行番号と行数制限、gzip 入力）を復旧しました。

0.8.11 では残りのファイルを復旧しました（integration-tests の 2,521 件中 1,090 件、43.2% を取り込み可能）。複数文字の区切り、ファイルごとの行番号、gzip 出力、よく使う数値書式、`hoppin verify-migration` を追加し、Hop の固定出力ケース 109 件を検証しています。

0.8.12 では Apache Hop の取り込み対象を広げた（Data Grid の値を注入する Metadata Injection、更新なしの Dimension Lookup、HTTP Post の本文パラメータなど。integration-tests の 2,521 件中 1,110 件、44.0% を取り込み可能）。`hoppin verify-migration` はデータベースと Excel の出力も比較し、Web 画面からも実行できる。配布バイナリは PGO で高速化した。

0.8.13 では同じパイプラインを Apache Hop 2.20 で実行した結果と照合し（保存した出力 53 件をテスト化）、日付の比較、NULL の絞り込み、整数の割り算、丸め、型変換で見つかった差を修正した。28 桁を超える小数は丸めずにエラーにする。`cast`、整数の CSV 出力、`.xlsx` のレイアウト走査を高速化した。

0.8.14 では監視とスケジュールの機能を追加した。ワークフローのアクション `check-site`・`check-system`・`file-fresh`、`shell` の制限時間、cron 式と実行時間帯によるスケジュール、Web エディターの AI チャット（Claude・OpenAI）である。日付の書式、Formula の比較、中央値を Apache Hop に合わせ、integration-tests の 2,521 ファイル中 1,139 件（45.2 %）を取り込める。並べ替えと、CSV・JSON・Parquet・XML の出力を高速化した。

0.8.15 では `hoppin serve` のユーザーとロール、パイプラインとワークフローの誤りを指摘する設計チェック、フォルダ・タグ・検索を備えたライブラリ画面を追加した。取り込んだ Apache Hop のパイプラインは、数値と日付の書式を出力まで保つ。XML・JSON Lines・SQLite の読み込みを高速化した。

0.8.16 では Web エディターを使いやすくした。キャンバスの拡大・縮小、移動、複数選択、コピーと貼り付け、画面の言語で表示するステップの設定名、ファイルの選択画面、開いた `.toml` ファイルの上書き保存、テーマの切り替えである。Excel 出力は 15 桁を超える整数を丸めず、SQLite の指数表記の数値は数値として読み、Hop から取り込んだワークフローは値の空白を保つ。

0.8.17 では気づきにくいデータ事故を防ぐ。小さすぎて保存できない小数の計算結果は 0 にせずエラーにし、Python の実行結果で除外行がわかり、`hoppin run --check --strict` は指摘があれば失敗し、停止で中断した予約実行と見送った予約実行も記録する。Web 画面では定義に名前を付けて保存し、ライブラリ画面から実行でき、エディターはスマートフォンでも使える。Apache Hop の取り込みは XML Output と手入力の JDBC URL に対応し、型を宣言した入力の変換と書式を Hop に合わせた。データベースへの書き込みと、JSON Lines・XML の読み込みを高速化した。

0.8.9 では、一括移行時の入力検査、Snowflake のファイル別件数検査、CSV と実行記録の比較を強化しました。実装範囲は [変更履歴](../../CHANGELOG.md#089---2026-12-22)、実環境で確認する項目は [Hop 移行の残件](hop-migration-open-work.ja.md)にまとめています。

## v0.8.4 以降の優先計画

Hop の移行互換性と Snowflake 連携を優先する。以下は提案段階の目標で、後続の従来 Phase の版番号と優先順位はこの計画に合わせて見直す。互換性の達成基準は [Apache Hop 追従計画](hop-parity.ja.md)、移行時の確認項目は [Snowflake 更新の移行手順](../hop-snowflake-migration-safety.ja.md)を参照。

- [ ] 0.8.5: Hop の全対象・解析済み別の移行率、影響別警告、固定テストと依存関係の集計。Snowflake 実機試験と Talend 比較環境を準備
- [ ] 0.8.x: Hop の解析済み 2,521 件中 1,135 件以上を取り込み、既存の 1,068 件を維持。Snowflake の洗い替えと MERGE の障害復旧・再実行を検証
- [ ] 0.9.0: 同じ対象で 1,261 件以上を取り込み、全対象の警告なし 883 件以上。固定 86 件中 82 件以上一致し、選定 73 件を維持。Snowflake の Filter・計算式の SQL 化と実行計画を追加
- [ ] 0.9.1〜0.9.2: Hop 取り込み率 60% を次の目標にする。内部ステージの技術的制約を検証し、JOIN・増分処理を拡充。Talend と 5 業務を同条件で比較
- [ ] 0.9.3〜1.0: 回帰試験・移行ガイド・監査・復旧・長時間運転を整備。5 業務すべてで正確性を確認し、3 業務以上で Talend より 15% 以上改善することを別日にも再現

移行率の基準は提供された Hop 2.20.0-rc1 の暫定集計。解析不能 1 件を含む全対象は 2,522 件。固定対象の一覧を確定し、既存の 2,982 件の集計との差を確認する。Talend 比較は環境が整うまで未測定とする。Pentaho・GUI の実装済み機能は回帰試験を継続する。

## リリース済み

### 0.0.2 — 現行実装の修正

- [x] `--on-missing delete` の矛盾を解消（削除対象期間と入力必須期間を分ける）
- [x] 同一月の複数ファイル処理方針を明確化
- [x] タイムゾーン境界テスト
- [x] 日本語・中国語識別子のテスト拡充
- [x] SQL 生成の回帰テスト
- [x] Cargo 警告の解消

### 0.0.3 — 安全性の修正

- [x] 年月を判定できないファイルを欠損月として扱わない。全入力が判定不能なら停止
- [x] 削除だけになる実行には `--allow-delete-all` が必要
- [x] 同じファイルの重複指定は 1 回だけ読み込む
- [x] 期間カラムが登録列に無ければ計画生成を停止
- [x] 実行ごとに一意の実行 ID

### 0.1.0 — CSV・多言語エンジン

持ち越し: 基準機（Mac M4）での Apache Hop との速度比較、`.hpl` / `.hwf` サンプル収集。共通レコードモデル（`hoppin_core::data`）は実装済み。

- [x] CSV ストリーミング読み込み
- [x] UTF-8・BOM 対応
- [x] Shift_JIS・CP932・EUC-JP 対応
- [x] GBK・GB18030・Big5 対応
- [x] EUC-KR・CP949 対応
- [x] 文字コードの自動判定
- [x] 変換できない文字は落とさずに報告
- [x] 全角・半角の正規化（任意）
- [x] 和暦日付の解釈（例: 令和8年11月）
- [x] CJK 正確性テスト（日・簡・繁・韓のフィクスチャ、文字コードごとの往復変換）
- [x] 区切り文字の自動判定
- [x] データ型推論
- [x] 不正行の分離とエラー表示
- [x] ヘッダー行の自動判定と NULL の扱い
- [x] `hoppin inspect`（文字コード、区切り文字、行数、不正行、期間、列の型）と `hoppin convert`（リジェクトファイル付きの文字コード変換）
- [x] ベンチマーク環境（`benchmarks/run.sh`）: クラウド VM で 100 万行を約 1 秒、メモリ 13 MB
- [x] Apache Hop との速度比較（Mac M4 で 100 万行・1000 万行。[ベンチマーク](../../benchmarks/README.ja.md)）
- [ ] `.hpl` / `.hwf` サンプル収集（Phase 0 へ移動）
- [x] 引用符内の改行（RFC 4180）に対応。型推論で「不明」な型を出さない（Hop の不満点）
- [x] ファイルパターンに一致するファイルがなければ既定でエラー。gzip 入力（Hop の不満点）
- [x] すべての読み込み（CSV、SQL ファイル、後の JSON / XML / HTTP）が同じ文字コード設定を使う。どの OS でもプラットフォーム既定の文字コードを使わない（Hop の不満点）
- [x] ロケールに依存しない読み込みと出力: UI 言語や OS のロケールで数値・日付の書式が変わらない（Hop の不満点）
- [x] 正確な小数（浮動小数点・指数表記にしない）（Hop の不満点）
- [x] null と空文字のルールを 1 つにし、どの OS でも同じ挙動（Hop の不満点）
- [x] エラーにファイル・シート・行・列を表示（Hop の不満点）
- [x] 出力と生成 SQL のゴールデンファイル回帰テスト（Hop の不満点）
- [x] `hoppin doctor`: バージョン、OS、使えるコネクタを表示（Hop の不満点）

### 0.1.1〜0.1.3 — Excel・期間洗い替え・データベース

- [x] Calamine による Excel 読み込み。ストリーミングでメモリを抑える（xlsx / xlsm / xlsb / xls / ods）
- [x] Apache POI（つまり Hop）で読めない Excel への対応（[Excel 互換性](../excel-compat.ja.md)）:
  - [x] Strict OOXML の `.xlsx`、`.xlsb`、Excel 95（BIFF5）の `.xls`（コードページ指定 CP932 / CP936 / CP949 / CP950）
  - [x] 大きなシートをメモリ不足にならずに読む。POI の zip bomb 判定の代わりに独自の上限
  - [x] 和暦・CJK の日付書式を日付として判定（`ggge"年"`、`[$-411]`、`[$-1030411]`、`[DBNum1]`）
  - [x] 中身が HTML・SpreadsheetML 2003・CSV の `.xls`（中身で判定）
- [x] パスワード付きブック（Hop と同等）: `.xlsx` / `.xlsm` / `.xlsb`、`.xls`（RC4 と RC4 CryptoAPI。Excel 既定のパスワード `VelvetSweatshop` は指定なしで開く）
- [x] ふりがなを値に混ぜない、1904 年日付システム、ODS の日付
- [x] Excel 互換性のフィクスチャとテスト（`fixtures/excel/`）
- [x] シート・ヘッダー行指定
- [x] 複数シートの一括取り込み（`--sheet all` または列挙。シート名の列を追加可）、データ開始行、複数行ヘッダー（`売上_数量`）
- [x] 結合セルの補完、非表示の行・列の除外、数式は保存済みの値を読む（値が保存されていなければ警告）
- [x] Excel から CSV への `hoppin convert`。出力が入力を上書きしない。一時ファイルに書いて最後に置き換える
- [x] 全体を読む形式（`.xls`・`.ods`・暗号化ブック）のメモリ上限
- [x] `.xlsx` 出力（elixcee のストリーミング書き出しを使用）: エンジンのシンクと `hoppin convert … out.xlsx`。日付セル、列幅、太字・固定・フィルター付きのヘッダー、CJK の既定フォントに対応
- [x] 日本語・中国語・韓国語列名の維持
- [x] 全コネクタ共通の実行計画を SQL 方言ごとに生成（`hoppin_core::sql`）: 期間指定の洗い替えと追記、ステージの検証、件数・合計の照合、ロールバック、取込履歴
- [x] 接続: `postgres://`、`mysql://`、`mariadb://`（TLS 対応。MariaDB はサーバーのバージョンで判定）
- [x] 書き込み先: 追記と期間指定の洗い替え（1 トランザクションで DELETE → INSERT）
- [x] 読み込み元: テーブルまたはクエリを任意の出力へ。小数は正確なまま（`hoppin db export` で UTF-8 CSV）
- [x] CJK の安全性: 通信は UTF-8 / `utf8mb4`、MySQL は strict モード（黙って切り捨てない）、`hoppin db check`（UTF-8 以外のエンコーディング、𠮷 や絵文字が入らない `utf8mb3` 列、ハ = パ となる照合順序、InnoDB 以外のテーブル）
- [x] 4 つ目のバックエンドとして SQLite（`sqlite:` URL）。ローカルファイル用で、共通の取込シナリオをサーバーなしで毎 PR 実行
- [x] 実際の PostgreSQL 17・MySQL 8.4・MariaDB 11 を使うテストを CI で実行（サービスコンテナ）。同じ 10 シナリオ（洗い替え、再実行、期間外で中止、空の月で中止、制約違反・金額不一致のロールバック、追記、削除のみ など）を全バックエンドで確認
- [x] CSV ファイルからの `hoppin db load`（追記・期間指定の洗い替え。`--skip-unchanged` や Webhook を含め Snowflake と同じオプション。Excel ファイルにも対応）
- [x] Snowflake 認証・接続（キーペア・OAuth・パスワード。環境変数で指定。[Snowflake](../snowflake.ja.md)）
- [x] Snowflake への期間洗い替え（`hoppin replace --execute`。一時テーブルへのバッチ INSERT。[期間指定の洗い替え](../period-replace.ja.md)）
- [x] 検証失敗時の中止・ロールバック・履歴管理（ファイルハッシュ・実行 ID・`--skip-unchanged`）
- [x] 識別子を常に引用し、大文字小文字を保つ（CJK や小文字の名前）（Hop の不満点）
- [x] すべてのエラー経路で接続を閉じ、ロールバックする（Hop の不満点）
- [x] 成功／失敗の Webhook 通知（Slack / Teams。[通知](../notifications.ja.md)）
- [x] Web UI のプレビュー版: `hoppin serve`（Windows は `start-hoppin.bat`）でドロップした CSV / TSV を確認。ドラッグ＆ドロップ、データプレビュー、5 言語
- [x] AI クライアント向け MCP サーバー（`hoppin mcp`）: 検査、変換、ドライラン。ロードは `--allow-execute` のときだけ

### 0.3.0 — Hop 解析・パイプライン定義・グラフ型エンジン

Phase 0・1・2（上記。未完了の項目は各 Phase に残す）。0.2.0 と 0.3.0 に分けて計画していたものを 0.3.0 でまとめてリリース。

- [x] `hoppin hop analyze` / `import` / `compare`
- [x] パイプライン定義ファイルと `hoppin run`（CSV・Excel・データベースの入出力、6 種類の変換）
- [x] グラフ型エンジン: 複数の入出力、分岐、合流、フィルター・エラー経路、ステップの並列実行、出力の一括確定
