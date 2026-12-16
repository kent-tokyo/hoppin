# Hoppin 開発ロードマップ

[English](ROADMAP.md) | 日本語

| Phase | Version | 開発内容 | 期間目安 |
|---|---|---|---:|
| 0 | 開発準備 | Hop解析・性能測定・Snowflake接続検証 | 2週 |
| 1 | 0.1.0 | Rustエンジン・CSV・基本HPL互換・Web基盤 | 3〜4週 |
| 2 | 0.2.0 | Excel・多言語・Snowflake・Quick Import | 4〜5週 |
| 3 | 0.3.0 | Python Binding・データ変換・処理保存 | 3〜4週 |
| 4 | 0.4.0 | Hopプロジェクト移行・HWF互換 | 5〜7週 |
| 5 | 0.5.0 | ビジュアルエディタ・プレビュー | 4〜5週 |
| 6 | 0.9.0 | 高速化・軽量化・障害復旧・配布 | 4〜6週 |
| 7 | 1.0.0 | 業務移行検証・正式リリース | 3〜5週 |

まずは 0.2.0 で実際の業務に試用できる状態を目指す。

### 0.2.0 Quick Import

- Excel / CSV から Snowflake への取込を最小限の設定で行う
- **期間指定の洗い替え**（月・年・`this-month,last-month` などの相対指定）: 指定月だけを 1 トランザクションで入れ替え、本テーブルに触る前にチェックする。ファイルが無い月は既定でスキップ（`--on-missing skip|error|delete`）。詳細は [docs/period-replace.ja.md](docs/period-replace.ja.md)。期間判定と SQL 計画（ドライラン）は実装済み、Snowflake 接続は未実装
- **成功／失敗の Webhook 通知**（Slack / Teams の Incoming Webhook、再送あり、ログでは URL を伏せる）。全ジョブ共通。作業中

## Apache Hop 互換性の優先度

| 優先度 | Hop機能 | 実装時期 |
|---|---|---|
| S | HPLファイル解析 | Phase 0〜1 |
| S | CSV File Input | Phase 1 |
| S | Text File Input | Phase 1 |
| S | Microsoft Excel Input | Phase 2 |
| S | Snowflake Bulk Loader | Phase 1〜2 |
| S | Select Values | Phase 1〜3 |
| S | Filter Rows | Phase 3 |
| A | String Operations | Phase 3 |
| A | 変数・パラメーター | Phase 1〜4 |
| A | HWFワークフロー | Phase 4 |
| A | DB接続メタデータ | Phase 4 |
| A | エラー処理・分岐 | Phase 4 |
| A | ノード配置・コメント | Phase 5 |
| B | Hop形式への再保存 | 1.0以降 |

未対応の処理は自動検出し、移行診断レポートを出力する。

## 性能目標（実測前の目標値。Phase 0 の Hop 実測で調整）

| 評価項目 | 開発目標 |
|---|---:|
| サーバー起動時間 | 1秒以内 |
| 待機時メモリ | 80MB以下 |
| CSV処理速度 | Hop比3倍以上 |
| Excel処理速度 | Hop比2倍以上 |
| Snowflake一括ロード | Hop比1.3倍以上 |
| 10GB CSV単純変換時のメモリ | 512MB以下 |
| 定型ファイル取込開始まで | 30秒以内 |
| 代表Hopジョブの無修正実行率 | 80%以上 |
| 対応済み処理の結果一致率 | 100% |
| 意図しない文字欠損 | 0件 |
| 再実行による二重登録 | 0件 |

## 最初の10営業日

| 日程 | タスク |
|---|---|
| Day 1 | GitHubリポジトリ・Rust Workspace・CI構築（完了） |
| Day 2 | 日英中のテストデータ・Hopサンプル作成 |
| Day 3 | Apache Hopベンチマーク |
| Day 4 | HPL解析エンジン試作 |
| Day 5 | CSV・Excel・文字コード処理試作 |
| Day 6 | Snowflake接続方式の比較 |
| Day 7 | 日本語・中国語テーブルへの実ロード検証 |
| Day 8 | 通信障害・二重登録防止検証 |
| Day 9 | Web UIプロトタイプ |
| Day 10 | 技術選定確定・0.1.0開発計画確定 |
