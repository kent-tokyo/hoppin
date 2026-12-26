# Hoppin 開発ロードマップ

[English](ROADMAP.md) | 日本語

**最初の目標は Apache Hop に追いつくこと。** Hoppin はファイル読み込み・CJK 対応・安全なデータ投入では既に先行しているが、汎用 ETL として重要なデータ変換、処理の組み合わせ、ワークフロー管理が足りない。そこで開発の中心を ETL 機能に移し、Hop ファイル互換・共通パイプライン定義・グラフ型実行エンジンを最優先にする。差異の分析、変換機能の一覧、到達基準は [Apache Hop 追従計画](docs/hop-parity.ja.md) を参照。

開発目標は 3 段階:

| 段階 | 目標 |
|---|---|
| 第 1 段階 | Apache Hop で行っている一般的な業務を Hoppin へ移行できる |
| 第 2 段階 | Apache Hop より高速・軽量・直感的に操作できる |
| 第 3 段階 | CJK 対応、Snowflake、Python、AI 連携で独自の優位性を確立する |

第 2・第 3 段階の一部（CSV の高速化、CJK 文字コード、期間洗い替え、MCP）は既に先行している。これらは維持しつつ、新しい開発は第 1 段階を優先する。

「（Hop の不満点）」の項目は、Apache Hop の issue で繰り返し報告されている問題から来ています。詳しくは [docs/hop-pain-points.ja.md](docs/hop-pain-points.ja.md)。

## 現状

現行バージョンは 0.8.17（[リリース](https://github.com/kent-tokyo/hoppin/releases)。crates.io: `hoppin`・`hoppin-core`・`hoppin-encoding`・`hoppin-csv`・`hoppin-excel`・`hoppin-db`・`hoppin-engine`・`hoppin-hop`・`hoppin-server`・`hoppin-snowflake`）。実装済み: CJK 文字コードの CSV 読み込みと自動判定、業務の数値表記を含む正確な型推論、Excel 読み込み（Apache POI で読めないファイルを含む）と `.xlsx` 出力、`hoppin inspect` / `convert` / `doctor` / `serve`、CSV・Excel から Snowflake（`hoppin replace --execute`）と PostgreSQL / MySQL / MariaDB / SQLite（`hoppin db load`）への期間洗い替え（`--skip-unchanged` は取込のフィンガープリントで判定）、Webhook 通知、Web UI のプレビュー版（ファイルの確認、5 言語の画面）、AI クライアント向け MCP サーバー（`hoppin mcp`）。0.3.0 で追加: 取込時の列マッピング、欧州の文字コードと数値・日付書式、期間洗い替えの変化量ガード（`--max-change`）、Apache Hop プロジェクトの解析・変換・出力比較（`hoppin hop analyze` / `import` / `compare`）、パイプライン定義ファイル（`hoppin run`）、グラフ型エンジン（分岐・合流・エラー経路・ステップの並列実行）。Phase 0〜2 は 0.3.0 でまとめてリリースし（0.3.0 は crates.io に公開できなかったため 0.3.1 として公開）、0.2.0 は欠番。0.3.1 で追加: 計算式と `calc`・`map`・`if-null` ステップ、ディスク退避付きの `sort`・`group-by`・`unique`（Phase 3）。0.4.0 で追加（Phase 3）: `join`・`lookup`・`db-lookup`・`switch`・`append`・`validate`・`sequence`・`split`・`split-rows`・`pivot`・`unpivot`・`window`（lag / lead）・`diff`。それぞれ Apache Hop の対応する Transform から変換できる。0.4.1 で追加: `dimension`（緩やかに変化するディメンション、タイプ 2）。これで Phase 3 は完了。0.5.0 で追加（Phase 4）: リトライ・並列分岐・通知付きのワークフロー、`.hwf` の取り込み、`--env-file`、`${NAME:-default}`、`hoppin vars`、`hoppin run --json`。0.5.1 で追加（Phase 4.1）: `hoppin hop analyze` のファイルごとの移行状態（Ready / Ready with warnings / Partial / Planned / Unsupported）と、Hop のコピー・移動設定の引き継ぎ。0.6.0 で追加（Phase 5）: SQL Server、Oracle、JSON、REST API 入力、Parquet、Amazon S3、SFTP。PostgreSQL の `COPY`、キーによる upsert / update / delete / insert-new、チェックポイント付きの増分読み込み、`hoppin db copy`。Web のパイプライン・ワークフローエディター。0.6.1 で追加（Phase 5.1）: 同じ時刻の行をキーで区別する増分チェックポイント、遅れて届く行を読み直す `lookback`、最初のコミット前にすべての DB 出力を検証。Web GUI では SQLite に残る実行履歴、スケジュール実行、キャンセル、接続設定の保存、ワークフローの途中再開。0.6.2 で追加（Phase 5.2）: 照合順序に関係なくバイナリ順で比べる増分の文字列キー、キーが分からないときの警告、ローカル状態を Git から除外、実際の Snowflake アカウントでのテスト（任意実行）。Web GUI では出力ごとの実行結果、停止中に過ぎたスケジュールの実行、実行履歴のエクスポート、コンピューター起動時に開始する `hoppin service`。Hop 移行では複数ファイルの一括入力、パイプラインのテスト、対応 Transform の追加。0.6.3 の新機能: パイプラインのテストを型を考慮して照合（`typed` / `strict` / `compatible`、NULL と空文字の区別、時刻の誤判定の修正）。実行できる Hop のユニットテスト 51 件中 43 件が成功。0.7.0 の新機能（Phase 7）: ワークフローのアクション間での行の受け渡し（`to-result` / `from-result`）、Hop の Formula、クロス結合、テンプレートから書く `xml-output`、チェックサム関数、`properties-input`、`file-list` でのファイル内容の読み込みと正規表現によるファイル名指定。Hop 2.20 の integration-tests のファイルの 35.0 % を取り込めるようになり（30.2 % から）、実行できる Hop のユニットテスト 61 件中 51 件が成功。0.7.1 の新機能: Formula の優先順位の修正、大きなキーグループの結合のストリーミング、パイプラインのテストファイルの厳密な読み込み。0.7.2 の新機能: 実行できる Hop のユニットテスト 61 件中 58 件が成功（95 %）。0.7.3 の新機能: Kafka、YAML 入力、`db-query`（行ごとの SQL、件数）、中央値・パーセンタイル・標準偏差、`repeat`、グループ単位・ファイル名指定の `run-each`、`${HOPPIN_DIR}`。Hop の結合テストのファイルの 40.0 % を取り込め、22.0 % は警告なし。0.8.0 の新機能（Phase 8）: Python パッケージ（`pip install hoppin`）。定義の実行、Apache Hop ファイルの取り込み（`hoppin.import_hop(...).validate()` / `.run()`）、pandas・Polars・Arrow に渡せる表への読み込み、パイプラインの組み立て。 0.8.1 で追加: Web のプレビューは DB への書き込みや書き込み API を呼ぶステップを実行しない、NULL を含む整数を pandas で正確に扱う（`Int64`）、型ごとの往復テストと MySQL / MariaDB / PostgreSQL を使う Python テスト、PyPI 公開後のインストールテスト。Hop のユニットテストは 86 件中 78 件が成功。0.8.2 で追加: Python は Arrow C stream インターフェースで行を Arrow のレコードバッチとして受け取る（`iter_batches()`・`collect_arrow()`・`collect_polars()`・`arrow_stream()`）、100 万行の `collect()` が約 2.3 秒から約 0.8 秒に、コピーなしの `to_pandas(dtype_backend="pyarrow")`、Jupyter での表表示、型ヒント。 0.8.3 では macOS の PyArrow 24 との連携で起きる異常終了を修正した。PyPI 公開前に、配布 wheel をインストールし、PyArrow の有無を切り替えて検証する。

次: 0.9.0 Apache Hop 互換性（Phase 9）→ 0.9.1 Pentaho の `.ktr` / `.kjb` の取り込み（Phase 10）→ 0.9.2 ビジュアルな列マッピング（Phase 11）→ 0.9.3 GUI でのステップのデバッグと部分実行（Phase 12）→ 1.0.0 安定性と本番運用（Phase 13）。0.8.x のパッチリリースでは精度・速度・メモリ使用量の改善を続ける。Web GUI（Phase 6）は毎リリースで少しずつ出す。主な比較対象は Apache Hop、Pentaho Data Integration（Kettle）、Talend Studio、KNIME。

0.8.5 では、エディターに定義・出力の比較、実行環境の切り替え、多言語のステップ検索、選択列の並べ替えを追加しました。MCP の定義検証と確認済みロード、Git の変更表示、サーバーのメトリクス・準備状態・リクエストログ・定期実行の失敗通知も利用できます。制約は [CHANGELOG](CHANGELOG.md)、固定コーパスを使った測定方法は[互換性レポート](docs/compatibility-reports.ja.md)を参照してください。

0.8.8 では、復旧画面からの除外行の再投入、MySQL の復旧可能な書き込み、増分取り込みの再読み込みと過去区間の照合を追加しました。整列済み CSV のキー比較と、Hop プロジェクト全体の一括変換の試行にも対応します。対応条件と手順は [CHANGELOG](CHANGELOG.md#088---2026-12-21) を参照してください。

0.8.10 では、0.8.9 で取り込めなくなった Apache Hop のファイルの大半（型付きの Text File Input、出力の書式と長さ、行番号と行数制限、gzip 入力）を復旧しました。

0.8.11 では残りのファイルを復旧しました（integration-tests の 2,521 件中 1,090 件、43.2% を取り込み可能）。複数文字の区切り、ファイルごとの行番号、gzip 出力、よく使う数値書式、`hoppin verify-migration` を追加し、Hop の固定出力ケース 109 件を検証しています。

0.8.12 では Apache Hop の取り込み対象を広げた（Data Grid の値を注入する Metadata Injection、更新なしの Dimension Lookup、HTTP Post の本文パラメータなど。integration-tests の 2,521 件中 1,110 件、44.0% を取り込み可能）。`hoppin verify-migration` はデータベースと Excel の出力も比較し、Web 画面からも実行できる。配布バイナリは PGO で高速化した。

0.8.13 では同じパイプラインを Apache Hop 2.20 で実行した結果と照合し（保存した出力 53 件をテスト化）、日付の比較、NULL の絞り込み、整数の割り算、丸め、型変換で見つかった差を修正した。28 桁を超える小数は丸めずにエラーにする。`cast`、整数の CSV 出力、`.xlsx` のレイアウト走査を高速化した。

0.8.14 では監視とスケジュールの機能を追加した。ワークフローのアクション `check-site`・`check-system`・`file-fresh`、`shell` の制限時間、cron 式と実行時間帯によるスケジュール、Web エディターの AI チャット（Claude・OpenAI）である。日付の書式、Formula の比較、中央値を Apache Hop に合わせ、integration-tests の 2,521 ファイル中 1,139 件（45.2 %）を取り込める。並べ替えと、CSV・JSON・Parquet・XML の出力を高速化した。

0.8.15 では `hoppin serve` のユーザーとロール、パイプラインとワークフローの誤りを指摘する設計チェック、フォルダ・タグ・検索を備えたライブラリ画面を追加した。取り込んだ Apache Hop のパイプラインは、数値と日付の書式を出力まで保つ。XML・JSON Lines・SQLite の読み込みを高速化した。

0.8.16 では Web エディターを使いやすくした。キャンバスの拡大・縮小、移動、複数選択、コピーと貼り付け、画面の言語で表示するステップの設定名、ファイルの選択画面、開いた `.toml` ファイルの上書き保存、テーマの切り替えである。Excel 出力は 15 桁を超える整数を丸めず、SQLite の指数表記の数値は数値として読み、Hop から取り込んだワークフローは値の空白を保つ。

0.8.17 では気づきにくいデータ事故を防ぐ。小さすぎて保存できない小数の計算結果は 0 にせずエラーにし、Python の実行結果で除外行がわかり、`hoppin run --check --strict` は指摘があれば失敗し、停止で中断した予約実行と見送った予約実行も記録する。Web 画面では定義に名前を付けて保存し、ライブラリ画面から実行でき、エディターはスマートフォンでも使える。Apache Hop の取り込みは XML Output と手入力の JDBC URL に対応し、型を宣言した入力の変換と書式を Hop に合わせた。データベースへの書き込みと、JSON Lines・XML の読み込みを高速化した。

0.8.9 では、一括移行時の入力検査、Snowflake のファイル別件数検査、CSV と実行記録の比較を強化しました。実装範囲は [変更履歴](CHANGELOG.md#089---2026-12-22)、実環境で確認する項目は [Hop 移行の残件](docs/hop-migration-open-work.ja.md)にまとめています。

## v0.8.4 以降の優先計画

Hop の移行互換性と Snowflake 連携を優先する。以下は提案段階の目標で、後続の従来 Phase の版番号と優先順位はこの計画に合わせて見直す。互換性の達成基準は [Apache Hop 追従計画](docs/hop-parity.ja.md)、移行時の確認項目は [Snowflake 更新の移行手順](docs/hop-snowflake-migration-safety.ja.md)を参照。

- [ ] 0.8.5: Hop の全対象・解析済み別の移行率、影響別警告、固定テストと依存関係の集計。Snowflake 実機試験と Talend 比較環境を準備
- [ ] 0.8.x: Hop の解析済み 2,521 件中 1,135 件以上を取り込み、既存の 1,068 件を維持。Snowflake の洗い替えと MERGE の障害復旧・再実行を検証
- [ ] 0.9.0: 同じ対象で 1,261 件以上を取り込み、全対象の警告なし 883 件以上。固定 86 件中 82 件以上一致し、選定 73 件を維持。Snowflake の Filter・計算式の SQL 化と実行計画を追加
- [ ] 0.9.1〜0.9.2: Hop 取り込み率 60% を次の目標にする。内部ステージの技術的制約を検証し、JOIN・増分処理を拡充。Talend と 5 業務を同条件で比較
- [ ] 0.9.3〜1.0: 回帰試験・移行ガイド・監査・復旧・長時間運転を整備。5 業務すべてで正確性を確認し、3 業務以上で Talend より 15% 以上改善することを別日にも再現

移行率の基準は提供された Hop 2.20.0-rc1 の暫定集計。解析不能 1 件を含む全対象は 2,522 件。固定対象の一覧を確定し、既存の 2,982 件の集計との差を確認する。Talend 比較は環境が整うまで未測定とする。Pentaho・GUI の実装済み機能は回帰試験を継続する。

## 計画

| Phase | 開発内容 | リリース | 期間目安 |
|---|---|---|---|
| 0 | Apache Hop 互換性の解析・比較基盤 | 0.3.0 | 1〜2 週 |
| 1 | 共通パイプライン定義・`.hpl` 実行 | 0.3.0 | 2〜3 週 |
| 2 | グラフ型エンジン・分岐・合流 | 0.3.0 | 3〜4 週 |
| 3 | JOIN・集計・標準変換機能 | 0.4.0 | 4〜6 週 |
| 4 | ワークフロー・`.hwf` 実行・変数 | 0.5.0 | 3〜4 週 |
| 4.1 | 移行の精度: 診断の状態表示、ファイル操作の設定、異常系テスト | 0.5.1 | 1 週 |
| 5 | DB・外部接続・差分更新 | 0.6.0 | 4〜6 週 |
| 5.1 | 信頼性: 増分チェックポイント、コミット前の出力検証 | 0.6.1 | 完了 |
| 5.2 | 信頼性の仕上げ: 文字列キーの順序、出力ごとの実行結果、停止中のスケジュール、Snowflake 実機テスト | 0.6.2 | 完了 |
| 6 | Web GUI・テスト・運用管理（並行。毎リリースで出す） | 0.6.x → 0.7.0 | 継続 |
| 7 | Apache Hop 互換性: ファイル取り込み率、出力の一致、Hop 自身のテスト | 0.7.0 | 3〜4 週 |
| 8 | Python バインディング、Arrow での受け渡し、精度と速度 | 0.8.0 → 0.8.x | 完了（0.8.3） |
| 9 | Apache Hop 互換性: 取り込み 50%、出力一致 100 件、子パイプライン | 0.9.0 | 3〜4 週 |
| 10 | Pentaho の `.ktr` / `.kjb` の取り込み（`hoppin kettle analyze` / `import`） | 0.9.1 | 2〜3 週 |
| 11 | ビジュアルな列マッピング（Talend の tMap 相当） | 0.9.2 | 3〜4 週 |
| 12 | GUI でのステップのデバッグと部分実行（KNIME 相当） | 0.9.3 | 2〜3 週 |
| 13 | 安定性と本番運用、配布、移行事例 | 1.0.0 | 3〜4 週 |

1 名専任・既存コードを活用した場合の概算。代表的なバッチ ETL 業務を対象とし、Hop の全プラグインの網羅は含めない。Snowflake の一括投入は並行トラック（後述）として進め、準備ができたリリースに入れる。

## Phase 0 — Apache Hop 互換性の解析（0.3.0）

- [x] `.hpl` の解析（Transform、ホップ、エラー処理、パラメーター）
- [x] `.hwf` の解析（アクション、成功・失敗・無条件のホップ）
- [x] 接続設定・変数・パラメーター・プロジェクトの依存関係の解析（`project-config.json`、環境ファイル、`metadata/rdbms`、入れ子のプロジェクト）
- [x] 未対応の Transform・アクションの自動検出（オプションは `import` で）
- [x] `hoppin hop analyze ./hop-project/`: 互換性レポート（パイプライン数、ワークフロー数、使用ステップ数、対応ステップ数、ステップ対応率、無修正で実行できるパイプライン、要修正パイプライン）
- [x] `hoppin hop import sales.hpl`: Hoppin のパイプライン定義へ変換
- [x] `hoppin hop compare sales.hpl`: Hop と Hoppin で実行して出力を比較（テキスト / Excel 出力。テーブルは今後）
- [ ] 複数の Hop 2.x バージョンの `.hpl` / `.hwf` サンプル（サブパイプラインへのパラメータ受け渡しを含む）（Hop の不満点。Hop 2.20 自身の 2,982 ファイルで確認済み）

## Phase 1 — 共通パイプライン定義・`.hpl` 実行（0.3.0）

Hop から取り込んだ処理、Web GUI で作った処理、手書きの定義、Python から作った処理を、すべて同じ Rust エンジンで実行する。

- [x] パイプライン定義ファイル（保存・バージョン管理・再利用）: TOML、[docs/pipelines.ja.md](docs/pipelines.ja.md)
- [x] 検証と実行計画（ステップごとの列、存在しない設定・列は「did you mean」付き、循環。`hoppin run --check`）
- [x] 定義ファイルと取り込んだ `.hpl` を `hoppin run` で実行（`hoppin hop import`）
- [x] 最初に対応する `.hpl` の Transform: CSV / Excel 入力、テキスト / Excel 出力、Select Values、Filter Rows、Add Constants、Dummy、テーブル入力・出力
- [ ] 既存の高速な CSV 処理を維持。エンジンを汎用化しても単純な変換は遅くしない

## Phase 2 — グラフ型エンジン（0.3.0）

- [x] 1 パイプラインに複数の入力・出力（ステップの有向非巡回グラフ）
- [x] ステップ間を上限付きキューでつなぎ並列実行（バックプレッシャー）。分岐のない流れは 1 スレッドのまま
- [x] 分岐（コピー・振り分け）、合流（ストリームの結合）、条件による経路（フィルターの true / false、Switch / Case）
- [x] ステップごとのエラー経路（不正行は止めずにリジェクト出力へ）
- [x] ソート・JOIN・集計のメモリ上限と一時ディスクへの退避
- [x] ルックアップと結合はデッドロックしない設計（Hop の不満点）。2 つの入力を届いた順に読む

## Phase 3 — 標準変換機能（0.4.0）

P0:

- [x] 列操作: Select Values、Rename、Add Constants（`select`・`remove`・`rename`・`constant`・`cast`。取込時の列マッピング・列追加もある）
- [x] Calculator、四則演算、条件式（`calc` ステップ、[計算式](docs/pipelines.ja.md#計算式)）
- [x] 文字列: Trim、Replace、Substring、正規表現
- [x] If Null、デフォルト値設定（`if-null`、`coalesce`）
- [x] Value Mapper、コード変換（`map`）
- [x] 日付: 日付計算、年月抽出、書式変換
- [x] Filter Rows、Switch / Case（`filter`・`switch`。取込時の合計・小計・空行の除外は実装済み、`--skip-total-rows`、#56）
- [x] Append Streams、Union（`append`。Union は合流）
- [x] Sort Rows（`sort`）
- [x] Unique Rows（`unique`）
- [x] Group By: 合計、件数、平均、最小、最大（`group-by`。重複なし件数、最初・最後、連結も）
- [x] Merge Join: Inner / Left / Right / Full（`join`）
- [x] Stream Lookup（`lookup`）
- [x] Database Lookup（`db-lookup`）
- [x] Data Validator: 必須・範囲・形式（`validate`）

P1:

- [x] Add Sequence、行番号（`sequence`）
- [x] Pivot、Unpivot（`pivot`、`unpivot`。取込時に月の列を行へ変換する `--unpivot` は #56）
- [x] 列分割、複数行への展開（`split`、`split-rows`）
- [x] Lag、Lead（`window`）
- [x] Merge Rows（差分）、変更検出（`diff`。期間洗い替えの変化量ガードは `--max-change`、#53）

P2:

- [x] SCD Type 2（`dimension`）

## Phase 4 — ワークフロー・`.hwf`（0.5.0）

- [x] Hop と同じく、パイプラインエンジンとは別のワークフローエンジン
- [x] 成功・失敗・無条件の分岐
- [x] アクション: ファイル存在確認、ファイル移動・コピー、SQL 実行、パイプライン実行、子ワークフロー実行、通知（Webhook）
- [x] 子パイプライン・子ワークフローへのパラメーター引き渡し
- [x] リトライ、並列実行と完了待ち
- [x] 取り込んだ `.hwf` の実行
- [x] 変数の優先順位を 1 つに明文化（CLI > 環境変数 > 環境ファイル > 既定値。プロジェクト単位の値はプロジェクト機能とともに）し、`${VAR:-default}` に対応。未定義の変数はエラー（Hop の不満点）
- [x] `hoppin vars`: 解決後のすべての値と出どころを表示、秘密情報はマスク（Hop の不満点）
- [x] 成功・一部失敗・失敗を終了コードで区別。黙って失敗しない（Hop の不満点）
- [x] 実行結果の JSON 出力

## Phase 4.1 — 移行の精度（0.5.1）

- [x] `hoppin hop analyze` で、現行版で動くもの（試しの変換による Ready / Ready with warnings / Partial / Planned / Unsupported）を、予定を含む対応範囲と分けて表示
- [x] Copy / Move files の設定: 複数の元フォルダー、サブフォルダー、コピー先がファイル、同名ファイルがあるときの動作
- [x] テスト: ワークフロー失敗時の終了コード、リトライで二重に書き込まないこと、並列分岐の失敗
- [ ] このリポジトリ外の Hop プロジェクトでの移行テスト

## Phase 5 — 接続先の拡充・差分更新（0.6.0）

作業の順番: MySQL Bulk Load、PostgreSQL `COPY`、Upsert・Merge、チェックポイント付きの増分同期、DB 間直接転送、JSON・JSON Lines、REST API、その後 Oracle、SQL Server、SFTP・S3・Parquet。Snowflake PUT・COPY は並行して進める（モックで検証）。共通のロード試験: 100 万行・1,000 万行、日本語のテーブル名・中国語の列名、DECIMAL の精度、主キーの重複、期間洗い替えの途中停止、増分ロードの再実行、最大メモリ使用量。

| 接続先・形式 | 優先度 |
|---|---|
| Snowflake PUT・COPY INTO | P0（並行トラック。0.6.0 で S3 の外部ステージ経由の `COPY INTO` として対応） |
| PostgreSQL `COPY` | P0（完了: `db-output`） |
| MySQL Bulk Load | P0（完了: 1 つのトランザクションでテーブルに直接ロード。`LOAD DATA LOCAL INFILE` はドライバーが未対応のため後日） |
| DB 間直接転送 | P0（完了: `hoppin db copy`） |
| JSON・JSON Lines | P0（完了: `json-input`・`json-output`） |
| REST API | P0（完了: `rest-input`。カーソル・ページ番号・`Link` ヘッダーでのページ送りに対応した JSON API） |
| SQL Server | P1（完了: データベース機能すべて、`sqlserver://`。Hop の MSSQL 接続を取り込み） |
| Oracle | P1（完了: データベース機能すべて、`oracle://`（サービス名）、Oracle Client 不要。Hop の Oracle 接続を取り込み） |
| Amazon S3 | P1（完了: すべてのファイルステップで `s3://`。AWS の環境変数の認証情報、S3 互換のエンドポイント） |
| SFTP | P1（完了: すべてのファイルステップで `sftp://`。known_hosts で検証、パスワードまたは鍵でサインイン） |
| Parquet | P1（完了: `parquet-input`、`parquet-output`。Hop の Parquet output を取り込み） |
| XML | P1 |
| Google Sheets、BigQuery、Azure Blob Storage | P2 |
| Kafka | P3 |

- [x] 一括ロード: `db-output` は PostgreSQL で `COPY` を使い、行の追加ではステージテーブルを経由せず、トランザクション内でテーブルへ直接ロードする。100 万行で PostgreSQL 4.5 秒 → 2.8 秒、MySQL 8.4 秒 → 6.3 秒。Apache Hop の PostgreSQL / MySQL Bulk Loader は `db-output` に変換する
- [x] キーによる Upsert・更新・削除（`db-output` の `mode`。Hop の Insert / update・Update・Delete を変換）
- [ ] ロード方式: Append・Replace・Period Replace（実装済み）・Upsert（実装済み）・Merge（Synchronize after merge）
- [x] データベースからの増分同期: `db-input` の `incremental`。チェックポイントは実行成功後に保存、`hoppin run --full` で全件
- [x] データベース間のコピー: `hoppin db copy`。`--create`（DB ごとに型を対応付け）、Upsert、増分に対応
- [ ] ファイルの増分同期（新規・変更されたファイルのみ）
- [ ] スキーマ変更への追従（列追加・型変更。確認ステップ付き）

### 今後追加するデータベース

SQL Server と Oracle は実装済み。Snowflake の一括ロードを実環境で確認した後、Databricks、BigQuery の順に検討する。Databricks で毎月使う入力ファイルと検証用のワークスペースが先にそろえば、Databricks を前倒しする。

- [ ] Databricks: Excel・CSV のデータを Unity Catalog のボリュームに置き、ステージで検証する。SQL ウェアハウスから `REPLACE WHERE` を実行し、既存の Delta テーブルの指定月を洗い替える
- [ ] BigQuery: ステージ表に一括投入し、行数と設定した集計値を照合する。指定月の削除と挿入を一つのトランザクションで実行する
- [ ] 各接続先の公開前に、実環境で CJK の識別子と値、検証エラーや空の入力での中止、指定月以外の行の保持、重複のない再実行を確認する

Microsoft Fabric Warehouse と Amazon Redshift は、具体的な取り込み手順と検証に使える一時保存先がそろった段階で検討する。Azure SQL Database は認証と一括投入を実環境で確認してから対応先に加える。

## Phase 5.1 — 信頼性（0.6.1）

- [x] 最後の行の時刻とキーを保存する増分チェックポイント（`incremental-key`。省略時は主キー）、`lookback`、`incremental-nulls`
- [x] 最初のコミット前にすべての DB 出力が行を読み込んで検証する。壊れた状態ファイルでは実行を止める

## Phase 5.2 — 信頼性の仕上げ（0.6.2）

- [x] ローカルの状態（`.hoppin/` の実行履歴、テスト結果）を Git に入れない。CI で確認
- [x] 文字列キーは列の照合順序に関係なく両側ともバイナリ順で比べる（大文字小文字、アクセント、全角半角、かな、CJK、複合キー）。キーが分からないときは警告
- [x] GUI に出力ごとの実行結果を表示: すべて書き込み済み、ロールバック、一部だけ書き込み（再実行が必要）、キャンセル
- [x] `hoppin serve` 停止中に過ぎたスケジュールを起動時に一度実行。実行履歴のエクスポート
- [x] 実際の Snowflake アカウントでのテスト（明示的に有効にしたときだけ。通常の CI では実行しない）

## Phase 6 — Web GUI・テスト・運用管理（0.6.x → 0.7.0）

GUI は Phase 1 から段階的に作り、ここで完成させる。目標は Apache Hop より使いやすい GUI。Phase 5 と並行して、いまから着手する。

プレビュー版あり（`hoppin serve`: ドラッグ＆ドロップ、データプレビュー、5 言語）。

- [ ] キャンバス: ドラッグ＆ドロップでパイプライン・ワークフローを構築
- [ ] ステップ検索（日本語・英語・中国語）
- [ ] 任意のステップの途中結果のプレビュー。行数制限は読み込み元まで渡す（Hop の不満点）
- [ ] 列マッピング: 自動対応と手動修正
- [ ] 実行監視: ステップごとの件数・速度・エラー
- [ ] デバッグ: エラー発生箇所と対象データを表示
- [ ] Undo / Redo
- [ ] 変更前後の定義・出力の差分
- [ ] 環境管理: 開発・検証・本番の切り替え
- [ ] パイプラインの単体テスト: 任意のステップの入力と期待結果で自動検証（Hop にある機能）
- [ ] `.hpl` / `.hwf` を開いて編集
- [ ] 日本語・英語・簡体字・繁体字・韓国語
- [ ] 時間のかかる処理（プレビュー、ファイル一覧、git status）は進捗表示とキャンセルのできるバックグラウンド処理。入力チェックのエラーは画面を止めずにその場に表示（Hop の不満点）
- [ ] 既存の画面を維持: 文字化け検出、Snowflake 接続設定、洗い替え対象の確認、実行履歴
- [ ] SIGTERM でのグレースフルシャットダウン、ヘルスチェック・レディネス、構造化 JSON ログ、OpenTelemetry（Hop の不満点）

## Phase 7 — Apache Hop 互換性（0.7.0）

Apache Hop 2.20 自身の integration-tests で測定し（[互換性レポート](docs/hop-compat-report.ja.md)）、リリースごとに公開する。

- [x] パイプラインのテストと Hop のユニットテスト（`hoppin test`、Run pipeline unit tests）、XML 入力、Pipeline / Workflow executor、JavaScript から `calc` への変換、Synchronize after merge
- [x] Partial のファイル（0.6.1 時点で 846 件、0.7.0 で 718 件）を原因別に分類し、多いものから直す
- [x] Transform の追加（Hop でよく使われるものから）、XML 出力
- [ ] Metadata injection の代替（パラメーター付きのテンプレート）
- [ ] Hop との出力の一致: 取り込んだパイプラインで Hop 自身のユニットテスト、`hoppin hop compare`
- [ ] このリポジトリ外の Hop プロジェクト（目標 100 件）

| 指標 | 0.6.1 | 0.7.0 目標 | 0.7.0 結果 | 0.7.3 結果 | 1.0.0 |
|---|---:|---:|---:|---:|---:|
| 対応のある Transform 使用数 | 73.4% | 80% | 78.8% | 80.6% | 90% |
| 対応のある Action 使用数 | 82.1% | 90% | 90.8% | 91.3% | 95% |
| 対応予定のないプラグインを除く Transform 使用数 | 85.7% | 92% | 92.0% | 93.8% | 97% |
| 警告なしで取り込めるファイル | 未測定 | — | 13.8% | 22.0%（目標 20%） | — |
| 取り込めるファイル（警告付きを含む） | 17.4% | 35% | 35.0% | 40.0%（目標 40%） | 60% |
| 外部プロジェクトの移行成功率 | 未測定 | 70% | 未測定 | 未測定 | 90% |
| 対応済み機能の出力一致率（成功する Hop ユニットテスト） | 未測定 | 99.9% | 84%（61 件中 51 件） | 77%（86 件中 67 件） | 100% |

## Phase 8 — Python バインディング（0.8.0）

- [x] PyO3 + maturin、`pip install hoppin`（PyPI の Trusted Publishing は登録済み）
- [x] Python からパイプライン・ワークフローを実行。Hoppin の読み込み機能で Excel・CSV を読む
- [x] Python でパイプラインを組む（`hoppin.read_excel(...).filter(...).group_by(...)`）、DB への upsert
- [x] Polars / Arrow、pandas との受け渡し。Jupyter（0.8.2: Arrow C stream、`iter_batches()`、`collect_arrow()` / `collect_polars()`、一時ファイルなし）
- [x] NULL を含む整数を pandas で正確に、型の往復テスト、Python からの DB テスト、PyPI 公開後のインストールテスト（0.8.1）
- [x] Web のプレビューは DB に書き込まない（0.8.1）

## Phase 9 — Apache Hop 互換性（0.9.0）

- [ ] 取り込めるファイル: 40% → 50%。警告なし: 22% → 35%
- [ ] 出力の一致: 成功する Hop ユニットテストを 100 件以上に（0.8.1 で 78 件）
- [ ] 子パイプラインだけが原因で Partial のワークフロー、親子ファイルの依存関係
- [ ] Mask Fields、Enhanced JSON Output、SFTP の put / get アクション
- [ ] Python: 多数の Hop ファイルをまとめて診断（フォルダーに対する `hoppin.import_hop`）

### 注釈とコメント

- [ ] Hop の Note を文章・位置・大きさ・表示設定とともに取り込む。Hoppin で表示できない設定も保持し、移行時に知らせる。Note は実行結果に影響しない
- [ ] パイプライン・ワークフローのエディターで Note を作成・表示・編集し、Transform・Action やその設定にも説明を残せるようにする。Note の検索可能な一覧を用意し、選択した場所に移動できるようにする
- [ ] Hop の `.hpl` / `.hwf` ファイルを使い、Note の読み込みと保存をテストする。日本語・改行・複数の Note・位置や表示設定を含める。Hop 形式への書き出しを追加する場合は、保存したファイルを Hop でも確認する
- [ ] Hop ファイルの編集・保存時に、手書きの XML コメントをどう扱うか明文化する。対応する場合は保持し、失われる場合は保存前に警告する

## Phase 10 — Pentaho Data Integration の取り込み（0.9.1）

Pentaho Data Integration（Kettle）は Apache Hop の元になったツールなので、`.ktr`（トランスフォーメーション）と `.kjb`（ジョブ）の取り込みには Hop の取り込み処理の大部分を再利用できる。

- [ ] `hoppin kettle analyze` / `hoppin kettle import`: `hoppin hop` と同じ状態レポートと TOML 出力
- [ ] Kettle のステップ名・ジョブエントリー名を Hop の対応するものに変換。Kettle だけのステップは一覧にする
- [ ] リポジトリ接続と共有オブジェクト（`shared.xml`）はパラメーターにし、パスワードは書き出さない

## Phase 11 — ビジュアルな列マッピング（0.9.2）

Talend の tMap のようなマッピング編集画面を Web GUI に作る。

- [ ] 入力列・式・出力列・出力の型を並べて表示。ドラッグ＆ドロップ
- [ ] 型変換、ルックアップと結合、NULL の扱い、条件を同じ画面で
- [ ] マッピング結果の行をその場でプレビュー

## Phase 12 — ステップのデバッグと部分実行（0.9.3）

- [ ] 選んだステップまでパイプラインを実行し、どのステップの行も確認できる（KNIME 相当）
- [ ] 前のステップの行をキャッシュし、途中のステップから再実行
- [ ] 行の条件で止めるブレークポイント

## Phase 13 — 安定性と本番運用（1.0.0）

- Prometheus 向けの実行メトリクスは `GET /metrics` で取得できる（[監視](docs/monitoring.ja.md)）。監査ログとスケジュール実行の失敗通知は今後対応する。

[Docker イメージを手元でビルド](packaging/container/README.ja.md)できます。CI では非 root での起動、組み込み Web UI、修正済みの重大な脆弱性を検査します。公式レジストリへの公開は今後の項目です。

- [ ] 公式 Docker イメージ（最小、非 root、CI で脆弱性スキャン。Hop の不満点）
- [ ] `hoppin serve` の Windows サービス・systemd・launchd 設定
- [ ] 監査ログ、Prometheus メトリクス、スケジュール実行の失敗通知
- [ ] パイプライン・ワークフローの Git 管理支援
- [ ] 大きなデータでの省メモリ、DB ルックアップのキャッシュ、SQL のバッチ実行、Kafka のオフセット
- [ ] 同じマシンでの Apache Hop・Pentaho・Polars・DuckDB とのベンチマーク公開、移行事例の公開
- [ ] 下記の到達基準を測定
- [ ] 挙動の変更はマイナーリリースでだけ行い、必ず CHANGELOG に記載（Hop の不満点）

## 並行トラック — Snowflake 一括投入と安全性

上の Phase を待たずに進める。

- [ ] 秘密情報は環境変数・キーペアファイル・OS キーチェーンから読み、ファイル・履歴・ログに書かない（Hop の不満点。環境変数とキーペアファイルは対応済み、OS キーチェーンは今後）
- [x] 圧縮してステージへアップロード、`COPY INTO`。成功時はステージファイルを削除、失敗時は残す（Hop の不満点。0.6.0 で S3 の外部ステージを使う `--stage` として対応。`PUT` を使う内部ステージは現在のドライバーでは不可）
- [ ] `DATE`、`TIMESTAMP_NTZ / LTZ / TZ`、`BOOLEAN`、null の往復テスト（Hop の不満点）

## 並行トラック — MCP による AI 連携

1. [x] **出力先への書き込みを伴わないステップ別プレビュー。** `pipeline_preview` は Web エディターと同じ処理を使い、列型と件数、経路ごとに最大 100 行のサンプルを返す。入力ファイルは設定したルート内に限定する。外部サービスに接続するステップやプレビューの外に書き込むステップの実行を止める。
2. [x] **定義の作成支援と構造化された診断。** ステップの一覧と設定項目を公開し、作成した定義を保存前に検証できるようにする。エラー、警告、拒否行数をステップごとに構造化して返す。
3. [x] **確認した計画に基づく実行と履歴。** 確認した入力、出力先、対象期間に承認をひもづけてロードを実行する。実行 ID から進捗、失敗箇所、拒否行数を参照できるようにする。

## 後回しにするもの

第 1 段階に届くまで優先度を下げる:

- AI によるパイプライン自動生成
- 分散処理、Spark・Flink 連携
- リアルタイムストリーミング
- 独自の高度なスケジューラ（定期実行は cron / タスクスケジューラとワークフローで行う）
- Java プラグインの完全互換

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
- [x] Apache Hop との速度比較（Mac M4 で 100 万行・1000 万行。[ベンチマーク](benchmarks/README.ja.md)）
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
- [x] Apache POI（つまり Hop）で読めない Excel への対応（[Excel 互換性](docs/excel-compat.ja.md)）:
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
- [x] Snowflake 認証・接続（キーペア・OAuth・パスワード。環境変数で指定。[Snowflake](docs/snowflake.ja.md)）
- [x] Snowflake への期間洗い替え（`hoppin replace --execute`。一時テーブルへのバッチ INSERT。[期間指定の洗い替え](docs/period-replace.ja.md)）
- [x] 検証失敗時の中止・ロールバック・履歴管理（ファイルハッシュ・実行 ID・`--skip-unchanged`）
- [x] 識別子を常に引用し、大文字小文字を保つ（CJK や小文字の名前）（Hop の不満点）
- [x] すべてのエラー経路で接続を閉じ、ロールバックする（Hop の不満点）
- [x] 成功／失敗の Webhook 通知（Slack / Teams。[通知](docs/notifications.ja.md)）
- [x] Web UI のプレビュー版: `hoppin serve`（Windows は `start-hoppin.bat`）でドロップした CSV / TSV を確認。ドラッグ＆ドロップ、データプレビュー、5 言語
- [x] AI クライアント向け MCP サーバー（`hoppin mcp`）: 検査、変換、ドライラン。ロードは `--allow-execute` のときだけ

### 0.3.0 — Hop 解析・パイプライン定義・グラフ型エンジン

Phase 0・1・2（上記。未完了の項目は各 Phase に残す）。0.2.0 と 0.3.0 に分けて計画していたものを 0.3.0 でまとめてリリース。

- [x] `hoppin hop analyze` / `import` / `compare`
- [x] パイプライン定義ファイルと `hoppin run`（CSV・Excel・データベースの入出力、6 種類の変換）
- [x] グラフ型エンジン: 複数の入出力、分岐、合流、フィルター・エラー経路、ステップの並列実行、出力の一括確定

## Apache Hop に追いついたと判断する基準

機能数だけでは実際の業務で使えるか分からない。以下を開発目標にする（未測定）:

| 評価項目 | 初期到達目標 | 最終目標 |
|---|---|---|
| 代表的な Hop ジョブの無修正実行率 | 80% | 95% 以上 |
| 対応宣言した機能の結果一致率 | 100% | 100% |
| 必須業務の移行成功率 | 100% | 100% |
| CJK 文字の欠損 | 0 件 | 0 件 |
| 再実行による意図しない重複 | 0 件 | 0 件 |

## ベンチマーク目標

すべて目標値で、実測ではない。開発初期から継続して測定する。基準機: Mac M4・16GB。

| 測定項目 | 目標 |
|---|---|
| CLI 起動時間 | 100ms 以内 |
| サーバー起動時間 | 1 秒以内 |
| サーバー待機時メモリ | 80MB 以下 |
| CSV 100 万行 | Apache Hop の 2 倍以上の処理速度 |
| CSV 1,000 万行 | Apache Hop の 3 倍以上の処理速度（最終目標 5 倍） |
| Excel 10 万行 | Apache Hop の 1.5 倍以上（最終目標 3 倍） |
| ピークメモリ | Apache Hop の 50% 以下（最終目標 25%） |
| JOIN・集計 | Apache Hop と同等（最終目標 2 倍） |
| GUI 起動時間 | 2 秒以内（最終目標 1 秒） |
| 10GB CSV 単純変換時のメモリ | 512MB 以下 |
| CJK 正確性: 値一致率（日・中・韓） | 100% |
| CJK 正確性: 文字化け・欠落文字 | 0 件 |
| Snowflake ロード後の件数一致率 | 100% |
| 再実行による意図しない重複 | 0 件 |

Snowflake については、ローカル変換時間・転送時間・Snowflake 内部の処理時間を分けて測定する。

初回計測（2026-12-16、Hoppin 0.1.0 と Hop 2.20、`benchmarks/README.md`）：CSV 100 万行は 2.6〜3.6 倍（達成）、CSV 1,000 万行は 1.0〜1.8 倍（**未達**。読み込みの高速化と並列デコードが必要）、ピークメモリは Hop の 2% 未満（達成）。

2 回目の計測（2026-12-16、3 スレッド読み込み #39 / #40 の後、Mac M4）：CSV 1,000 万行は読み込み 4.0〜5.8 倍、変換 5.0〜5.3 倍（達成）。ピークメモリ約 9 MiB、変換結果はバイト一致。

3 回目の計測（2026-12-23、Hoppin 0.8.11 と Hop 2.20 で同じ `.hpl` ファイルを実行、クラウド VM）：Excel 10 万行は 21.8 倍（最終目標まで達成）、マスタ参照 1.8〜3.7 倍と集計 3.6〜9.7 倍（達成）、取り込んだパイプラインでの CSV 変換は 100 万行で 3.8 倍（達成）、1,000 万行で 1.7 倍（**未達**）、ピークメモリは Hop の 2〜28%（達成）。CLI の起動 2.9 ms、サーバーの起動 7 ms、待機時のサーバー 21 MiB、10 GB の CSV 変換 14 MiB（すべて達成）。
