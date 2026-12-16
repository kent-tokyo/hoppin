# Hoppin 開発ロードマップ

[English](ROADMAP.md) | 日本語

製品の中心に据えるもの（優先順）:

1. Excel・CSV から Snowflake への簡単な連携
2. 月次・年次データの安全な洗い替え
3. **CJK に強い**: 日本語・中国語・韓国語の業務データへの徹底対応
4. Rust による高速・省メモリ処理
5. Apache Hop の既存資産を引き継げる互換性

「（Hop の不満点）」の項目は、Apache Hop の issue で繰り返し報告されている問題から来ています。詳しくは [docs/hop-pain-points.ja.md](docs/hop-pain-points.ja.md)。

**最初の実用版は 0.2.0**。日本語の Excel ファイルを読み込み、日本語の Snowflake テーブルに対して指定月だけを安全に洗い替え、結果と履歴を確認できる状態を目指す。

## 現状

現行バージョンは 0.1.3（[リリース](https://github.com/kent-tokyo/hoppin/releases)。crates.io: `hoppin`・`hoppin-core`・`hoppin-encoding`・`hoppin-csv`・`hoppin-excel`・`hoppin-db`・`hoppin-engine`・`hoppin-server`・`hoppin-snowflake`）。実装済み: CJK 文字コードの CSV 読み込みと自動判定、業務の数値表記を含む正確な型推論、Excel 読み込み（Apache POI で読めないファイルを含む）と `.xlsx` 出力、`hoppin inspect` / `convert` / `doctor` / `serve`、CSV・Excel から Snowflake（`hoppin replace --execute`）と PostgreSQL / MySQL / MariaDB / SQLite（`hoppin db load`）への期間洗い替え（`--skip-unchanged` は取込のフィンガープリントで判定）、Webhook 通知、Web UI のプレビュー版（ファイルの確認、5 言語の画面）、AI クライアント向け MCP サーバー（`hoppin mcp`）。0.2.0 の次の課題は Snowflake への一括ロード（PUT + COPY INTO）。

## 0.0.2 — 現行実装の修正（リリース済み）

- [x] `--on-missing delete` の矛盾を解消（削除対象期間と入力必須期間を分ける）
- [x] 同一月の複数ファイル処理方針を明確化
- [x] タイムゾーン境界テスト
- [x] 日本語・中国語識別子のテスト拡充
- [x] SQL 生成の回帰テスト
- [x] Cargo 警告の解消

## 0.0.3 — 安全性の修正（リリース済み）

- [x] 年月を判定できないファイルを欠損月として扱わない。全入力が判定不能なら停止
- [x] 削除だけになる実行には `--allow-delete-all` が必要
- [x] 同じファイルの重複指定は 1 回だけ読み込む
- [x] 期間カラムが登録列に無ければ計画生成を停止
- [x] 実行ごとに一意の実行 ID

## 0.1.0 — CSV・多言語エンジン（リリース済み）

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
- [x] Apache Hop との速度比較（Mac M4 で 100 万行・1000 万行。[ベンチマーク](benchmarks/README.md)）
- [ ] Hop 互換性の準備を並行して開始（内部データモデル設計、`.hpl` / `.hwf` サンプル収集）
- [x] 引用符内の改行（RFC 4180）に対応。型推論で「不明」な型を出さない（Hop の不満点）
- [x] ファイルパターンに一致するファイルがなければ既定でエラー。gzip 入力（Hop の不満点）
- [x] すべての読み込み（CSV、SQL ファイル、後の JSON / XML / HTTP）が同じ文字コード設定を使う。どの OS でもプラットフォーム既定の文字コードを使わない（Hop の不満点）
- [x] ロケールに依存しない読み込みと出力: UI 言語や OS のロケールで数値・日付の書式が変わらない（Hop の不満点）
- [x] 正確な小数（浮動小数点・指数表記にしない）（Hop の不満点）
- [x] null と空文字のルールを 1 つにし、どの OS でも同じ挙動（Hop の不満点）
- [x] エラーにファイル・シート・行・列を表示（Hop の不満点）
- [x] 出力と生成 SQL のゴールデンファイル回帰テスト（Hop の不満点）
- [x] `hoppin doctor`: バージョン、OS、使えるコネクタを表示（Hop の不満点）

## 0.2.0 — Excel・Snowflake 実行（最初の実用版）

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
- [x] Snowflake 認証・接続（キーペア・OAuth・パスワード。環境変数で指定。[Snowflake](docs/snowflake.ja.md)）
- [ ] ステージへのアップロード
- [ ] `COPY INTO`
- [x] 月次洗い替えの実行（`hoppin replace --execute`。[期間指定の洗い替え](docs/period-replace.ja.md): 月・年・`this-month,last-month`・`last-N-months`・日単位（`today,yesterday`・`last-N-days`）・`--on-missing skip|error|delete`）
- [x] 検証失敗時の中止・ロールバック・履歴管理（ファイルハッシュ・実行 ID・`--skip-unchanged`）
- [x] 成功／失敗の Webhook 通知（Slack / Teams。[通知](docs/notifications.ja.md)）
- [x] 識別子を常に引用し、大文字小文字を保つ（CJK や小文字の名前）（Hop の不満点）
- [ ] 圧縮してステージへアップロード。成功時はステージファイルを削除、失敗時は残す（設定可能）（Hop の不満点）
- [ ] `DATE`、`TIMESTAMP_NTZ / LTZ / TZ`、`BOOLEAN`、null の往復テスト（Hop の不満点）
- [x] すべてのエラー経路で接続を閉じ、ロールバックする（Hop の不満点）
- [ ] 秘密情報は環境変数・キーペアファイル・OS キーチェーンから読み、ファイル・履歴・ログに書かない（Hop の不満点。環境変数とキーペアファイルは対応済み、OS キーチェーンは今後）

## 0.2.x — PostgreSQL / MySQL / MariaDB

0.2.0 と並行して進め、0.2.0 を遅らせない。実行計画と安全ルールは Snowflake と共通なので、追加の DB は小さなコストで対応できる。[データベース](docs/databases.ja.md) を参照。

- [x] 全コネクタ共通の実行計画を SQL 方言ごとに生成（`hoppin_core::sql`）: 期間指定の洗い替えと追記、ステージの検証、件数・合計の照合、ロールバック、取込履歴
- [x] 接続: `postgres://`、`mysql://`、`mariadb://`（TLS 対応。MariaDB はサーバーのバージョンで判定）
- [x] 書き込み先: 追記と期間指定の洗い替え（1 トランザクションで DELETE → INSERT）
- [x] 読み込み元: テーブルまたはクエリを任意の出力へ。小数は正確なまま（`hoppin db export` で UTF-8 CSV）
- [x] CJK の安全性: 通信は UTF-8 / `utf8mb4`、MySQL は strict モード（黙って切り捨てない）、`hoppin db check`（UTF-8 以外のエンコーディング、𠮷 や絵文字が入らない `utf8mb3` 列、ハ = パ となる照合順序、InnoDB 以外のテーブル）
- [x] 4 つ目のバックエンドとして SQLite（`sqlite:` URL）。ローカルファイル用で、共通の取込シナリオをサーバーなしで毎 PR 実行
- [x] 実際の PostgreSQL 17・MySQL 8.4・MariaDB 11 を使うテストを CI で実行（サービスコンテナ）。同じ 10 シナリオ（洗い替え、再実行、期間外で中止、空の月で中止、制約違反・金額不一致のロールバック、追記、削除のみ など）を全バックエンドで確認
- [x] CSV ファイルからの `hoppin db load`（追記・期間指定の洗い替え。`--skip-unchanged` や Webhook を含め Snowflake と同じオプション。Excel ファイルにも対応）
- [ ] 高速な一括投入: PostgreSQL の `COPY`、MySQL の `LOAD DATA LOCAL INFILE`
- [ ] 今後の候補: SQL Server、Oracle

## 0.3.0 — Python・自動化

- [ ] PyO3・maturin
- [ ] Python API
- [ ] DataFrame 連携
- [ ] 定期実行
- [x] AI クライアント向け MCP サーバー（`hoppin mcp`）: 検査、変換、ドライラン。ロードは `--allow-execute` のときだけ
- [ ] 実行結果の JSON 出力
- [ ] リトライ・再実行
- [ ] 変数の優先順位を 1 つに明文化（CLI > 環境変数 > 環境ファイル > プロジェクト > 既定値）し、`${VAR:-default}` に対応。未定義の変数はエラー（Hop の不満点）
- [ ] `hoppin vars`: 解決後のすべての値と出どころを表示、秘密情報はマスク（Hop の不満点）
- [ ] 成功・一部失敗・失敗を終了コードで区別。黙って失敗しない（ロード履歴や Webhook のエラーも報告）（Hop の不満点）

## 0.4.0 — Web UI

プレビュー版を公開中: `hoppin serve`（Windows は `start-hoppin.bat`）で、ドロップした CSV / TSV ファイルを確認できる。

- [x] ドラッグ＆ドロップ
- [x] データプレビュー
- [ ] 文字化け検出・修正
- [ ] カラムマッピング
- [ ] Snowflake 接続設定
- [ ] 洗い替え対象の確認画面
- [ ] 実行履歴・エラー確認
- [x] 日本語・英語・簡体字・繁体字・韓国語
- [ ] プレビュー、ファイル一覧、git status は進捗表示とキャンセルのできるバックグラウンド処理。プレビューの行数制限は読み込み元まで渡す（Hop の不満点）
- [ ] 入力チェックのエラーは画面を止めずにその場に表示（Hop の不満点）

## 0.5.0 以降 — Apache Hop 互換性

- [ ] `.hpl` 読み込み
- [ ] `.hwf` 読み込み
- [ ] 標準 Transform の変換
- [ ] 変数・パラメーター移行
- [ ] 未対応機能の一覧表示（移行診断レポート）
- [ ] 移行前後の結果比較
- [ ] 互換率の自動測定
- [ ] 複数の Hop 2.x バージョンの `.hpl` / `.hwf` サンプルでテスト（サブパイプラインへのパラメータ受け渡しを含む）（Hop の不満点）

## 0.6.0 — 増分同期・スキーマ変更追従

- [ ] ロード方式: Append・Replace・Period Replace（期間洗い替え）・Upsert・Merge
- [ ] 増分同期（新規・変更されたファイル／行のみ）
- [ ] スキーマ変更への追従（列追加・型変更。確認ステップ付き）

## 1.0.0 — 本番運用

本番運用・性能最適化・障害復旧・配布（単一バイナリ、Docker）。

- [ ] 最小の非 root Docker イメージ、CI で脆弱性スキャン（Hop の不満点）
- [ ] SIGTERM でのグレースフルシャットダウン（実行中のロードを完了またはロールバック）、ヘルスチェック・レディネスのエンドポイント（Hop の不満点）
- [ ] 実行ごとにレベルを選べる構造化 JSON ログ、OpenTelemetry 出力（Hop の不満点）
- [ ] ルックアップと結合はデッドロックしない設計（Hop の不満点）
- [ ] 挙動の変更はマイナーリリースでだけ行い、必ず CHANGELOG に記載（Hop の不満点）

## ベンチマーク目標

すべて目標値で、実測ではない。開発初期から継続して測定する。基準機: Mac M4・16GB。

| 測定項目 | 目標 |
|---|---|
| CLI 起動時間 | 100ms 以内 |
| サーバー起動時間 | 1 秒以内 |
| サーバー待機時メモリ | 80MB 以下 |
| CSV 100 万行 | Apache Hop の 2 倍以上の処理速度 |
| CSV 1,000 万行 | Apache Hop の 3 倍以上の処理速度 |
| Excel 10 万行 | Apache Hop の 1.5 倍以上 |
| ピークメモリ | Apache Hop の 50% 以下 |
| 10GB CSV 単純変換時のメモリ | 512MB 以下 |
| CJK 正確性: 値一致率（日・中・韓） | 100% |
| CJK 正確性: 文字化け・欠落文字 | 0 件 |
| Snowflake ロード後の件数一致率 | 100% |
| 再実行による意図しない重複 | 0 件 |

Snowflake については、ローカル変換時間・転送時間・Snowflake 内部の処理時間を分けて測定する。

初回計測（2026-12-16、Hoppin 0.1.0 と Hop 2.20、`benchmarks/README.md`）：CSV 100 万行は 2.6〜3.6 倍（達成）、CSV 1,000 万行は 1.0〜1.8 倍（**未達**。読み込みの高速化と並列デコードが必要）、ピークメモリは Hop の 2% 未満（達成）。

2 回目の計測（2026-12-16、3 スレッド読み込み #39 / #40 の後、Mac M4）：CSV 1,000 万行は読み込み 4.0〜5.8 倍、変換 5.0〜5.3 倍（達成）。ピークメモリ約 9 MiB、変換結果はバイト一致。
