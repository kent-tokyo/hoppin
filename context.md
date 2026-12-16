# context.md — 開発状況・設計判断・残課題

## 現在の状況

- 2026-12-16 Day 1: リポジトリ、Rust Workspace（10 crate の雛形）、GitHub Actions CI を構築。

## 設計判断

- Rust edition 2024 / MSRV 1.85。全 crate は workspace で version・lint を共有。
- crate は現時点で外部依存なし（CI を軽く保つため）。Axum / Polars / Calamine / PyO3 などは実装時に追加する。
- `hoppin-python` は PyO3 を 0.3.0 で導入するまで通常の lib crate として置く。
- CLI のバイナリ名は `hoppin`。
- CI: fmt・clippy は Linux のみ、test は Linux / macOS / Windows。依存は `Swatinem/rust-cache` でキャッシュ。

## 残課題

- Day 2: 日英中のテストデータ・Hop サンプル作成（`fixtures/`）
- Day 3: Apache Hop ベンチマーク（`benchmarks/`）
- Web UI（`web/`）は Day 9 に Svelte 5 + TypeScript で雛形作成。CI への追加もその時点で行う。
