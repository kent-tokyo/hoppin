# Hoppin

[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)

[English](README.md) | 日本語

**CJK に強い ETL ツール。** Hoppin は、日本語・中国語・韓国語の業務データを前提に作った、軽量・高速な Rust 製 ETL ツールです。Apache Hop からの乗り換え先として設計しています。

> Hoppin は開発初期（0.0.x）です。以下は設計上の目標で、時期は [ROADMAP_ja.md](ROADMAP_ja.md) を参照してください。

## CJK データに Hoppin を選ぶ理由

- **レガシー文字コードの判定と変換**: Shift_JIS / CP932、EUC-JP、GBK / GB18030、Big5、EUC-KR / CP949、UTF-8（BOM 有無）に対応（0.1.0 予定）
- **文字化け・データ欠損を出さない**: 変換はすべて検証し、変換できない文字は報告する。黙って落とさない（予定）
- **Snowflake の CJK 識別子**: 日本語・中国語・韓国語のテーブル名・列名をそのまま引用符付きで扱う（SQL 生成は実装済み、実行は 0.2.0 予定）
- **全角・半角の正規化**: 数字・英字・カタカナの正規化を選択可能に（予定）
- **和暦の日付**: 「令和8年11月」などの日付を解釈（予定）
- **UI は日本語・英語・簡体字・繁体字・韓国語**（0.4.0 予定）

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
