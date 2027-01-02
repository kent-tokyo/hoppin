# Hoppin のドキュメント

[English](README.md) | 日本語

インストールと最初の実行は[プロジェクトの README](../README_ja.md) から。

## はじめに

- [Python から使う](python.ja.md)
- [Rust から使う](rust.ja.md)
- [pure Rust の範囲](native-code.ja.md)
- [パイプライン定義](pipelines.ja.md)
- [ワークフロー](workflows.ja.md)
- [パイプラインのテスト](tests.ja.md)
- [設計チェック](design-check.ja.md)
- [互換性とアップグレード](compatibility.ja.md)
- [他のツールで起きた問題を Hoppin で確かめた結果](competitor-issues.ja.md)

## ファイルとデータ

- [Apache POI で読めない Excel](excel-compat.ja.md)
- [シート内の表を見つける](excel-tables.ja.md)
- [帳票形式のCSV](csv-structure.ja.md)
- [列の対応付け・名前変更・追加](columns.ja.md)
- [列名の対応の提案](column-suggestions.ja.md)
- [列の対応の候補](column-mapping.ja.md)

## データの取り込み

- [データの欠落と重複を防ぐ仕組み](data-integrity.ja.md)
- [期間指定の洗い替え](period-replace.ja.md)
- [データベース](databases.ja.md)
- [コネクタごとの検証状況](connectors.ja.md)
- [Snowflake](snowflake.ja.md)
- [除外行の復旧](recoverable-runs.ja.md)
- [atomic 増分の Lookback](atomic-lookback.ja.md)
- [Webhook 通知](notifications.ja.md)

## Web 画面とサーバー

- [Web UI ガイド](web-ui.ja.md)
- [ユーザーとロール](users.ja.md)
- [データリネージュと依存関係](lineage.ja.md)
- [定義ファイルの版](versions.ja.md)
- [変更の承認](approvals.ja.md)
- [監査ログ](audit.ja.md)
- [環境間の移送](promote.ja.md)
- [AI クライアント（MCP）](mcp.ja.md)
- [AI アシスタントに定義を書かせる](ai-assistant.ja.md)
- [パイプラインとワークフローの一覧](library.ja.md)
- [AI チャット](ai-chat.ja.md)
- [出力の比較](output-comparison.ja.md)
- [意図的な異常でチェックを試す](mutate.ja.md)
- [疑似テストデータ](synth.ja.md)
- [サーバー実行の監視](monitoring.ja.md)
- [ヘルスチェック](server-readiness.ja.md)
- [HTTP ログ](http-logging.ja.md)
- [定義の Git 状態](git-status.ja.md)

## 他のツールからの乗り換え

- [他のツールからの乗り換え（最初に読む）](migration.ja.md)
- [Pentaho（Kettle）の取り込み](pentaho.ja.md)
- [Pentaho の移行チュートリアル](pentaho-migration-tutorial.ja.md)
- [Talend Studio の取り込み](talend.ja.md)
- [KNIME の取り込み](knime.ja.md)
- [チュートリアル](hop-migration-tutorial.ja.md)
- [移行の手引き（仕様）](hop-migration.ja.md)
- [取り込んだ変換の挙動](hop-transforms.ja.md)
- [プロジェクト単位の移行](hop-project-compatibility.ja.md)
- [Snowflake 更新の移行](hop-snowflake-migration-safety.ja.md)
- [TextFileOutput の互換](hop-text-output-compatibility.ja.md)
- [移行の検証](verify-migration.ja.md)
- [CSV 出力の比較](compare-csv.ja.md)
- [実行記録の比較](compare-runs.ja.md)
- [移行互換性レポート](compatibility-reports.ja.md)
- [Hop サンプルの対応状況](hop-compat-report.ja.md)
- [Apache Hop の不満点](hop-pain-points.ja.md)

## 開発者向け

- [Hop との差分テスト](hop-differential.md)（英語）
- [Metadata Injection の棚卸し](hop-injection-inventory.md)（英語）

## 過去の計画と記録

置き換え済みの計画と一度きりの調査は [`archive/`](archive/) にあります。内容は作成時点のもので、現在の製品の説明ではありません。

- [汎用ETLの信頼性](generic-reliability.ja.md) / [English](generic-reliability.md): 高度なLookup・時点照合、品質ゲート、スキーマ契約、分析、突合、外部バッチ処理。
