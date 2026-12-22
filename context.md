# context.md — 開発状況・設計判断・残課題

最終更新: 2026-12-17（0.5.0 リリース後）。リリースごとの変更点は [CHANGELOG.md](CHANGELOG.md)、今後の予定は [ROADMAP_ja.md](ROADMAP_ja.md) を参照。

## 現在の状況

- 公開済み: 0.5.0（crates.io: `hoppin`、`hoppin-core`、`hoppin-encoding`、`hoppin-csv`、`hoppin-excel`、`hoppin-db`、`hoppin-engine`、`hoppin-server`、`hoppin-snowflake`。GitHub Release に Windows 版 zip）
- CSV: CJK 文字コードの判定と変換、業務の数値表記・和暦を含む型推論、3 スレッドの読み込み（Mac M4 の 1000 万行で Apache Hop の 4〜5.8 倍、メモリ約 9 MiB）
- Excel: Calamine ＋独自処理で Apache POI が読めないファイルにも対応（[docs/excel-compat.ja.md](docs/excel-compat.ja.md)）。`.xlsx` 出力は elixcee
- 取り込み: 期間指定の洗い替え（月・年・日単位、`--tz Asia/Tokyo` などのタイムゾーン指定。[docs/period-replace.ja.md](docs/period-replace.ja.md)）を Snowflake（`hoppin replace --execute`、[docs/snowflake.ja.md](docs/snowflake.ja.md)）と PostgreSQL / MySQL / MariaDB / SQLite（`hoppin db load`、[docs/databases.ja.md](docs/databases.ja.md)）で実行。値は列の型に変換し、合計はファイルから正確に計算した値と照合。Webhook 通知（[docs/notifications.ja.md](docs/notifications.ja.md)）
- Web UI: `hoppin serve` のプレビュー版（CSV / TSV の確認、5 言語）。Windows は `start-hoppin.bat`
- AI クライアント: `hoppin mcp`（MCP サーバー。既定はドライランのみ、ロードは `--allow-execute` のときだけ）
- パイプライン（[docs/pipelines.ja.md](docs/pipelines.ja.md)）: TOML の定義を `hoppin run` で実行。グラフエンジン（分岐・合流・エラー経路）、標準の変換（calc・sort・group-by・join・lookup・db-lookup・switch・validate・pivot・window・diff など）、SCD2 の `dimension`。行をためるステップは `memory` を超えると一時ファイルへ書き出す。出力は最後にまとめて確定
- ワークフロー（[docs/workflows.ja.md](docs/workflows.ja.md)）: パイプライン・子ワークフロー・SQL・ファイル操作・通知を成功／失敗／常時のホップでつなぐ。再試行・並列実行。変数は `--param` → 環境変数 → `--env-file` → 既定値、`hoppin vars` で確認、`hoppin run --json`
- Apache Hop からの移行（[docs/hop-migration.ja.md](docs/hop-migration.ja.md)）: `hoppin hop analyze` / `import`（`.hpl` と `.hwf`）/ `compare`
- 未着手: コネクタの拡充（Snowflake PUT/COPY、PostgreSQL COPY、JSON、REST など。Phase 5）、Web GUI のキャンバス（Phase 6）、Python Binding

## 設計判断

- Rust edition 2024 / MSRV 1.85。全 crate は workspace で version・lint を共有。CLI のパッケージ名・バイナリ名は `hoppin`（ディレクトリは `crates/hoppin-cli`）。
- `hoppin-python` は PyO3 を導入するまで通常の lib crate として置く（未公開）。
- 月次データの再登録は UPDATE/MERGE ではなく「指定期間 DELETE → INSERT」を 1 トランザクションで行う（明細に安定キーが無く、削除行も反映できるため）。ロード前に一時テーブルで期間外の行・欠けた月・合計を検査し、問題があれば本テーブルを触らずに中止する。
- 実行計画と安全ルールは全コネクタ共通（`hoppin_core::sql`）。SQL 方言ごとに生成する。
- 金額は浮動小数点を使わない（合計は 128 ビットの 10 進数）。
- Webhook 通知の HTTP クライアントは `ureq`（同期・軽量）。通知の失敗はジョブの結果に影響させない。
- CI: PR では Linux 1 ジョブ（fmt・clippy・test）、DB 関連の変更時は実 DB の連携テスト。ドキュメントだけの変更では Rust のチェックを省略する。macOS / Windows のテストは夜間・手動実行・リリース時のみ。
- リリース: main のバージョンにタグが無ければ、3 OS のテスト後に自動でタグ付け・crates.io 公開・GitHub Release 作成（`.github/workflows/release.yml`）。
- コードの構成: 大きな機能は「本体ファイル＋同名ディレクトリのモジュール」に分ける。`hoppin-engine` の `definition`（`parse` は TOML の読み込み、`write` は書き出し、ステップ種類ごとのファイル付き）、`runner`（`prepare`・`substitute`・`sources`・`transforms`・`capture`）、`workflow`、`funcs`。Web UI の翻訳は `web/src/lib/i18n/` の言語ごとのファイル。

## 残課題

- Snowflake の大容量経路（`PUT` + `COPY INTO`）、PostgreSQL `COPY`・MySQL `LOAD DATA LOCAL INFILE`
- 秘密情報の OS キーチェーン対応
- Snowflake の `DATE` / `TIMESTAMP_*` / `BOOLEAN` / null の往復テスト
- Calamine の BIFF5 書式の不具合（tafia/calamine#870、修正 PR #873）が取り込まれるまで Hoppin 側の回避策を維持
