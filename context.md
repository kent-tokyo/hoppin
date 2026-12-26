# context.md — 開発状況・設計判断・残課題

最終更新: 2026-12-26（0.8.17）。リリースごとの変更は [CHANGELOG.md](CHANGELOG.md)、予定は [ROADMAP_ja.md](ROADMAP_ja.md)、使い方の資料は [docs/README.ja.md](docs/README.ja.md) を参照。

## 現在の状況

- 公開物: crates.io の `hoppin` ほか各クレート、PyPI の `hoppin`、GitHub Release の Windows 版 zip とコンテナイメージの定義
- 読み込み: CSV（CJK・欧州の文字コード）、Excel（`.xlsx` は elixcee、ほかは Calamine と独自処理）、JSON、XML、Parquet、データベース、REST API、S3、SFTP
- 実行: グラフ型エンジンのパイプラインと、ワークフロー（`hoppin run`）。期間指定の洗い替え、テスト、設計チェック
- 出力先: CSV / Excel / JSON / XML / Parquet、PostgreSQL / MySQL / MariaDB / SQL Server / Oracle / SQLite、Snowflake
- 移行: Apache Hop の解析・取り込み・比較、限られた範囲の Pentaho の取り込み
- 周辺: Web UI（ユーザーとロール、定期実行、一覧、AI チャット）、Python、MCP

## 設計判断

- Rust edition 2024 / MSRV 1.85。全 crate は workspace で version と lint を共有。CLI のパッケージ名とバイナリ名は `hoppin`（ディレクトリは `crates/hoppin-cli`）。
- 月次データの再登録は UPDATE/MERGE ではなく「指定期間 DELETE → INSERT」を 1 トランザクションで行う（明細に安定キーが無く、削除行も反映するため）。ロード前に一時テーブルで期間外の行、欠けた月、合計を検査し、問題があれば本テーブルを触らない。
- 実行計画と安全ルールは全コネクタ共通（`hoppin_core::sql`）。SQL 方言ごとに生成する。
- 金額は浮動小数点を使わない（10 進数。範囲を超える結果は丸めずエラー）。
- Webhook の HTTP クライアントは `ureq`。通知の失敗はジョブの結果に影響させない。
- CI: PR は Linux（fmt・clippy・test）と、変更に応じて実 DB の連携テスト。macOS / Windows は夜間・手動・リリース時のみ。
- リリース: main のバージョンにタグが無ければ、3 OS のテスト、全 OS の Python wheel（`python-wheels.yml`、公開時と同じ PGO）と Windows zip のビルドと動作試験を行い、判定（`scripts/release_gate.py`）に通ってからタグ付け、crates.io、GitHub Release を公開する（`release.yml`）。PyPI には `release-python.yml` が同じ実行の wheel を上げる（作り直さない）。macOS の実行機が 3 回取れなければ他の OS を先に公開し、sdist は全 wheel がそろってから出す。公開状況は `release-status.yml` が確認し、3 時間そろわなければ issue を作る。
- 大きな機能は「本体ファイルと同名ディレクトリのモジュール」に分ける。Web UI の翻訳は `web/src/lib/i18n/` の言語ごとのファイル。
- 置き換え済みの計画と調査記録は `docs/archive/` に置き、内容は更新しない。

## 残課題

- ロードマップの未完了項目（[ROADMAP_ja.md](ROADMAP_ja.md)）
- Snowflake の実アカウントでの検証（`DATE` / `TIMESTAMP_*` / `BOOLEAN` / null の往復を含む）。CI はモックのみ
- ベンチマークは Pentaho / Talend / KNIME / Polars / DuckDB を未測定
