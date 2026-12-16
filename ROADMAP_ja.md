# Hoppin 開発ロードマップ

[English](ROADMAP.md) | 日本語

製品の中心に据えるもの（優先順）:

1. Excel・CSV から Snowflake への簡単な連携
2. 月次・年次データの安全な洗い替え
3. **CJK に強い**: 日本語・中国語・韓国語の業務データへの徹底対応
4. Rust による高速・省メモリ処理
5. Apache Hop の既存資産を引き継げる互換性

**最初の実用版は 0.2.0**。日本語の Excel ファイルを読み込み、日本語の Snowflake テーブルに対して指定月だけを安全に洗い替え、結果と履歴を確認できる状態を目指す。

## 現状

現行バージョンは 0.0.3（[リリース](https://github.com/kent-tokyo/hoppin/releases)。crates.io: `hoppin`・`hoppin-core`・`hoppin-snowflake`）。実装済み: Workspace と CI、期間解析と洗い替え SQL 計画（ドライラン、`hoppin replace-plan`）とその安全チェック、Webhook 通知。データの読み込み（CSV・Excel・Snowflake 実行）は未実装。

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

## 0.1.0 — CSV・多言語エンジン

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
- [ ] Apache Hop との速度比較
- [ ] Hop 互換性の準備を並行して開始（内部データモデル設計、`.hpl` / `.hwf` サンプル収集）

## 0.2.0 — Excel・Snowflake 実行（最初の実用版）

- [ ] Calamine による Excel 読み込み。ストリーミングでメモリを抑える（xlsx / xlsm / xlsb / xls / ods）
- [ ] Apache POI（つまり Hop）で読めない Excel への対応（[Excel 互換性](docs/excel-compat.ja.md)）:
  - [ ] Strict OOXML の `.xlsx`、`.xlsb`、Excel 95（BIFF5）の `.xls`（コードページ指定 CP932 / CP936 / CP949 / CP950）
  - [ ] 大きなシートをメモリ不足にならずに読む。POI の zip bomb 判定の代わりに独自の上限
  - [ ] 和暦・CJK の日付書式を日付として判定（`ggge"年"`、`[$-411]`、`[$-1030411]`、`[DBNum1]`）
  - [ ] 中身が HTML・SpreadsheetML 2003・CSV の `.xls`（中身で判定）
- [ ] パスワード付きブック（Hop と同等）
- [ ] ふりがなを値に混ぜない、1904 年日付システム、ODS の日付
- [ ] Excel 互換性のフィクスチャとテスト（`fixtures/excel/`）
- [ ] シート・ヘッダー行指定
- [ ] 日本語・中国語・韓国語列名の維持
- [ ] Snowflake 認証・接続
- [ ] ステージへのアップロード
- [ ] `COPY INTO`
- [ ] 月次洗い替えの実行（[期間指定の洗い替え](docs/period-replace.ja.md): 月・年・`this-month,last-month`・`last-N-months`・`--on-missing skip|error|delete`）
- [ ] 検証失敗時の中止・ロールバック・履歴管理（ファイルハッシュ・実行 ID）
- [ ] 成功／失敗の Webhook 通知（Slack / Teams。作業中）

## 0.2.x — PostgreSQL / MySQL / MariaDB

0.2.0 と並行して進め、0.2.0 を遅らせない。実行計画と安全ルールは Snowflake と共通なので、追加の DB は小さなコストで対応できる。[データベース](docs/databases.ja.md) を参照。

- [x] 全コネクタ共通の実行計画を SQL 方言ごとに生成（`hoppin_core::sql`）: 期間指定の洗い替えと追記、ステージの検証、件数・合計の照合、ロールバック、取込履歴
- [x] 接続: `postgres://`、`mysql://`、`mariadb://`（TLS 対応。MariaDB はサーバーのバージョンで判定）
- [x] 書き込み先: 追記と期間指定の洗い替え（1 トランザクションで DELETE → INSERT）
- [x] 読み込み元: テーブルまたはクエリを任意の出力へ。小数は正確なまま（`hoppin db export` で UTF-8 CSV）
- [x] CJK の安全性: 通信は UTF-8 / `utf8mb4`、MySQL は strict モード（黙って切り捨てない）、`hoppin db check`（UTF-8 以外のエンコーディング、𠮷 や絵文字が入らない `utf8mb3` 列、ハ = パ となる照合順序、InnoDB 以外のテーブル）
- [x] 実際の PostgreSQL 17・MySQL 8.4・MariaDB 11 を使うテストを CI で実行（サービスコンテナ）
- [ ] CSV / Excel ファイルからの `hoppin db load`（追記・期間指定の洗い替え。Snowflake と同じオプション）
- [ ] 高速な一括投入: PostgreSQL の `COPY`、MySQL の `LOAD DATA LOCAL INFILE`
- [ ] 今後の候補: SQL Server、Oracle

## 0.3.0 — Python・自動化

- [ ] PyO3・maturin
- [ ] Python API
- [ ] DataFrame 連携
- [ ] 定期実行
- [ ] 実行結果の JSON 出力
- [ ] リトライ・再実行

## 0.4.0 — Web UI

- [ ] ドラッグ＆ドロップ
- [ ] データプレビュー
- [ ] 文字化け検出・修正
- [ ] カラムマッピング
- [ ] Snowflake 接続設定
- [ ] 洗い替え対象の確認画面
- [ ] 実行履歴・エラー確認
- [ ] 日本語・英語・簡体字・繁体字・韓国語

## 0.5.0 以降 — Apache Hop 互換性

- [ ] `.hpl` 読み込み
- [ ] `.hwf` 読み込み
- [ ] 標準 Transform の変換
- [ ] 変数・パラメーター移行
- [ ] 未対応機能の一覧表示（移行診断レポート）
- [ ] 移行前後の結果比較
- [ ] 互換率の自動測定

## 0.6.0 — 増分同期・スキーマ変更追従

- [ ] ロード方式: Append・Replace・Period Replace（期間洗い替え）・Upsert・Merge
- [ ] 増分同期（新規・変更されたファイル／行のみ）
- [ ] スキーマ変更への追従（列追加・型変更。確認ステップ付き）

## 1.0.0 — 本番運用

本番運用・性能最適化・障害復旧・配布（単一バイナリ、Docker）。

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
