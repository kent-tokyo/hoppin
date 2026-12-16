# context.md — 開発状況・設計判断・残課題

## 現在の状況

- 2026-12-16 Day 1: リポジトリ、Rust Workspace（10 crate の雛形）、GitHub Actions CI を構築。

- 2026-12-16: 期間指定の洗い替え（月・年・今月/先月などの相対指定）の期間判定と Snowflake SQL 計画を実装。`hoppin replace-plan` でドライラン可能。詳細は `docs/period-replace.ja.md`。
- 2026-12-16: 成功・失敗時の Webhook 通知（`hoppin_core::notify` と CLI の送信処理、`hoppin notify-test`）を追加。詳細は `docs/notifications.ja.md`。

## 設計判断

- Rust edition 2024 / MSRV 1.85。全 crate は workspace で version・lint を共有。
- crate は現時点で外部依存なし（CI を軽く保つため）。Axum / Polars / Calamine / PyO3 などは実装時に追加する。
- `hoppin-python` は PyO3 を 0.3.0 で導入するまで通常の lib crate として置く。
- CLI のバイナリ名は `hoppin`。
- CI: PR では Linux 1 ジョブ（fmt・clippy・test）のみ。ドキュメントだけの変更では Rust のチェックを省略する。macOS / Windows のテストは main への push と手動実行時のみ。依存は `Swatinem/rust-cache` でキャッシュ。

- 月次データの再登録は UPDATE/MERGE ではなく「指定期間 DELETE → INSERT」を 1 トランザクションで行う（明細に安定キーが無く、削除行も反映できるため）。ロード前に一時テーブルで期間外の行・欠けた月を検査し、問題があれば本テーブルを触らずに中止する。
- Webhook 通知の HTTP クライアントは `ureq`（同期・軽量）。通知の失敗はジョブの結果に影響させない。

## 残課題

- Day 2: 日英中のテストデータ・Hop サンプル作成（`fixtures/`）
- Day 3: Apache Hop ベンチマーク（`benchmarks/`）
- Web UI（`web/`）は Day 9 に Svelte 5 + TypeScript で雛形作成。CI への追加もその時点で行う。
