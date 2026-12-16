# Hoppin

[English](README.md) | 日本語

Apache Hop から乗り換えられる、軽量・高速・多言語対応の Rust 製 ETL ツールです。

## リポジトリ構成

| パス | 役割 |
|---|---|
| `crates/hoppin-core` | 共通データモデル |
| `crates/hoppin-engine` | 実行エンジン |
| `crates/hoppin-hop` | Apache Hop（`.hpl` / `.hwf`）互換 |
| `crates/hoppin-excel` | Excel 処理 |
| `crates/hoppin-csv` | CSV・テキストファイル処理 |
| `crates/hoppin-encoding` | 多言語・文字コード |
| `crates/hoppin-snowflake` | Snowflake 連携 |
| `crates/hoppin-server` | Web API（Axum） |
| `crates/hoppin-cli` | CLI（パッケージ・バイナリ名 `hoppin`） |
| `crates/hoppin-python` | Python Binding（PyO3） |
| `web/` | Web UI（Svelte 5 + TypeScript） |
| `benchmarks/` | Apache Hop との性能比較 |
| `fixtures/` | Hop 互換性テスト |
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
