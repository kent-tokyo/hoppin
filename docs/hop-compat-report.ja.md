# Apache Hop 互換性レポート

[English](hop-compat-report.md) | 日本語

実際の Hop のコードをいまの Hoppin がどれだけ引き継げるかを、Apache Hop 2.20 に同梱されているパイプラインとワークフロー（ソースリリースの `integration-tests`）で測ったもの。これらのファイルはほぼすべての Hop プラグインを使っており、Hoppin が対応する予定のないもの（Neo4j、Beam、Spark、LDAP）も多く含むため、厳しめの測定になる。ふつうのプロジェクトはこれより高くなる。

2026-12-17、0.6.1 以降の `main` ブランチ（Phase 7 の途中）で測定。

## まとめ

| | Hop 2.20 integration tests | Hoppin が対応予定のないプラグインを除く |
| --- | --- | --- |
| Hoppin に同等の機能がある Transform（使用数） | **75.0 %**（6,144 中 4,609） | **87.6 %**（5,262 中 4,609） |
| Hoppin に同等の機能があるワークフローアクション（使用数） | **82.1 %**（4,091 中 3,357） | **87.0 %**（3,858 中 3,357） |
| 対応している Transform の種類 / アクションの種類 | 249 中 61 / 81 中 25 | |

「使用数」はすべてのファイルのすべての Transform・アクションを数える（300 ファイルに出てくる種類は 300 と数える）。対応予定のないプラグインは Transform で 882（うち Neo4j だけで 449）、アクションで 233。

## ファイル

`hoppin hop analyze` はすべてのファイルを試しに取り込み、次のように分類する。

| 状態 | 意味 | パイプライン（1,570） | ワークフロー（951） |
| --- | --- | --- | --- |
| Ready | そのまま取り込んで実行できる | 121 | 21 |
| Ready with warnings | 取り込める。一部の設定の動作が異なる（すべて一覧表示） | 193 | 123 |
| Partial | 種類はすべて対応しているが、まだ対応していない設定がある | 488 | 338 |
| Planned | ロードマップにある種類を使っている | 7 | 310 |
| Unsupported | 対応予定のない種類を使っている、または書き直しが必要 | 761 | 159 |

「Planned」のワークフローのほとんどは `RunPipelineTests`（Hop のユニットテスト、357 回、ロードマップ Phase 6）待ち。「Unsupported」のパイプラインのほとんどは Neo4j、Beam、メタデータインジェクション、JavaScript を使っている。

## 大きな未対応

| 種類 | 使用数 | 予定 |
| --- | --- | --- |
| RunPipelineTests（アクション） | 357 | Phase 6: データセットで Hop のユニットテストを実行 |
| Neo4j の Transform とアクション | 599 | 予定なし |
| JavaScript（ScriptValueMod、EVAL） | 134 | 代入だけのスクリプトは `calc` に変換する（サンプルの約半分）。それ以外は `calc` / `filter` の式で書き直す |
| メタデータインジェクション | 70 | 書き直し（Hoppin の定義はただの TOML なので、生成すればよい） |
| Pipeline / Workflow executor | 72 | 予定あり |

## 再現方法

```sh
# Apache Hop のソースリリース（apache-hop-2.20.0-src）か git のチェックアウト
hoppin hop analyze --json apache-hop-2.20.0/integration-tests > report.json
hoppin hop analyze apache-hop-2.20.0/integration-tests        # 読みやすいまとめ
```

同じコマンドを自分のプロジェクトのフォルダーで実行すると、移行に必要なことがファイルごとにわかる。`hoppin hop import` は各ファイルの隣に Hoppin の定義を書き、引き継げなかった設定をすべて表示する。`hoppin hop compare` は同じパイプラインを Hop と Hoppin で実行して出力を比べる。

## 推移

| 日付 | ビルド | Transform | アクション |
| --- | --- | --- | --- |
| 2026-12-16 | Phase 0（`hop analyze` 公開） | 32.9 % | |
| 2026-12-17 | 0.6.0 / 0.6.1 | 44.3 % | |
| 2026-12-17 | 0.6.1 以降の main（Phase 7: Data grid、Abort、Log、ファイル一覧、変数、REST、ワークフローのチェック、Shell、Synchronize after merge） | 73.4 % | 82.1 % |
| 2026-12-17 | main（Phase 7: JavaScript を `calc` に変換、Get data from XML） | 75.0 % | 82.1 % |
