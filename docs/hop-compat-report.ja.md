# Apache Hop 互換性レポート

[English](hop-compat-report.md) | 日本語

実際の Hop のコードをいまの Hoppin がどれだけ引き継げるかを、Apache Hop 2.20 に同梱されているパイプラインとワークフロー（ソースリリースの `integration-tests`）で測ったもの。これらのファイルはほぼすべての Hop プラグインを使っており、Hoppin が対応する予定のないもの（Neo4j、Beam、Spark、LDAP）も多く含むため、厳しめの測定になる。ふつうのプロジェクトはこれより高くなる。

2026-12-18、0.7.3（PR #175 まで）で測定。

## まとめ

| | Hop 2.20 integration tests | Hoppin が対応予定のないプラグインを除く |
| --- | --- | --- |
| Hoppin に同等の機能がある Transform（使用数） | **80.6 %**（6,144 中 4,953） | **93.8 %**（5,278 中 4,953） |
| Hoppin に同等の機能があるワークフローアクション（使用数） | **91.3 %**（4,091 中 3,737） | **96.9 %**（3,858 中 3,737） |
| 対応している Transform の種類 / アクションの種類 | 249 中 92 / 81 中 30 | |

「使用数」はすべてのファイルのすべての Transform・アクションを数える（300 ファイルに出てくる種類は 300 と数える）。対応予定のないプラグインは Transform で 882（うち Neo4j だけで 449）、アクションで 233。

## ファイル

`hoppin hop analyze` はすべてのファイルを試しに取り込み、次のように分類する。

| 状態 | 意味 | パイプライン（1,570） | ワークフロー（951） |
| --- | --- | --- | --- |
| Ready | そのまま取り込んで実行できる | 281 | 274 |
| Ready with warnings | 取り込める。一部の設定の動作が異なる（すべて一覧表示） | 324 | 130 |
| Partial | 種類はすべて対応しているが、まだ対応していない設定がある | 214 | 393 |
| Planned | ロードマップにある種類を使っている | 0 | 0 |
| Unsupported | 対応予定のない種類を使っている、または書き直しが必要 | 751 | 154 |

0.7.0 でロードマップの Phase 7 までを公開したため、そこで予定していた種類は Partial に数える。「Unsupported」のパイプラインのほとんどは Neo4j、Beam、メタデータインジェクション、JavaScript を使っている。

取り込めるファイル（Ready と Ready with warnings）: **40.0 %**（2,521 中 1,009）。0.7.0 の 35.0 % から上がり、0.7.3 の目標 40 % に届いた。警告なしで取り込めるファイル: **22.0 %**（2,521 中 555）。0.7.0 の 13.8 % から上がった（目標 20 %）。

### Partial の原因

残っている問題がその 1 つだけのファイルの数:

| 原因 | ファイル数 |
| --- | --- |
| 子パイプラインが対応予定のない種類を使っていることだけが原因のワークフロー | 251 |
| Mask fields、Enhanced JSON output | 各 6 |
| Combination lookup、SQL file output、SFTP put、File exists、Process files | 各 4 |
| 複数ファイルに分けて書く Text file output、更新しない Dimension lookup、Files from result、XML input stream、Add XML、SQL Server bulk loader | 各 3 |

ほかに小さな原因として、Calculator の変数置換、前の結果のフィールドを評価する Simple evaluation、結果の行ごとに実行するワークフローのパイプライン、別の Transform の一覧と照合する Data validator、Zip files がある。

## 出力の照合

Hop 自身のユニットテストは、パイプラインの行をゴールデンデータセットと照合する。`hoppin hop import` で変換し、`hoppin test` で実行できる（[パイプラインのテスト](tests.ja.md)）。integration tests の `transforms` プロジェクトでは、184 件中 182 件のユニットテストを取り込め、そのうち 86 件はパイプラインも取り込める（0.7.2 では 61 件）。**86 件中 67 件が成功**（77 %）。照合は型を考慮する（`typed`: NULL は空文字列と区別、数値と日付は値で、文字列は完全一致。`0.00` などの書式を持つ数値列は、Hop が書くとおり先にその桁数に丸める）。0.7.2 の 61 件は引き続き 58 件が成功し、失敗の多くは新たに実行できるようになった 25 件から出ている。

| テスト | 違い |
| --- | --- |
| 0021、0029、0094、0108、0118、0123 | 別のパイプラインが先に書くファイルを読む。そのパイプラインを先に実行すれば成功する |
| 0006（2 件） | 整数の平均が小数を保つ。Hop は整数に切り捨てる（意図的な違い） |
| 0015-checksum-append | チェックサムがほかの追加列の後に付く |
| 0042 | 浮動小数点の結果の末尾の桁が異なる |
| 0043-checksum | バイナリのチェックサムと、ゴールデンデータ中の NULL |
| 0074（2 件） | メタデータだけで照合するマスク、パイプラインにないステップを指定するテスト |
| 0077-merge-rows | 結合した行の順序 |
| 0084-string-to-timestamp-6306 | エラー行の Hop のエラー説明とコード |
| 0087 | JavaScript で置き換えたフィールド |
| YAML 入力（2 件） | Hop はリストを行に展開する。ファイル末尾の `\|` ブロックが最後の改行を保つ |
| 0116-vector-lazy-conversion | ベクトルを `[1,2,3]` と書く（Hop は `[1.0,2.0,3.0]`） |

ロードマップの「出力の一致」目標はこの数で追跡する。

## 大きな未対応

| 種類 | 使用数 | 予定 |
| --- | --- | --- |
| Neo4j の Transform とアクション | 599 | 予定なし |
| JavaScript（ScriptValueMod、EVAL） | 134 | 代入だけのスクリプトは `calc` に変換する（サンプルの約半分）。それ以外は `calc` / `filter` の式で書き直す |
| メタデータインジェクション | 70 | 書き直し（Hoppin の定義はただの TOML なので、生成すればよい） |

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
| 2026-12-17 | main（Phase 7: JavaScript を `calc` に変換、Get data from XML、Pipeline / Workflow executor） | 76.2 % | 82.1 % |
| 2026-12-17 | main（Phase 7: パイプラインのユニットテスト、`run-tests`） | 76.2 % | 90.8 % |
| 2026-12-17 | main（Phase 7: 複数ファイルを 1 つの入力として読む、SQL ファイルの実行、Concat fields、Coalesce） | 76.5 % | 90.8 % |
| 2026-12-18 | 0.6.3（フィールドから読む JSON、HTTP client / post、Set variables、型を考慮したテスト照合） | 77.1 % | 90.8 % |
| 2026-12-18 | 0.7.0（Rows to / from result、Formula、クロス結合、Advanced XML output、チェックサム、Properties input、ファイルの内容; ファイルの 35.0 % を取り込める） | 78.8 % | 90.8 % |
| 2026-12-18 | 0.7.3（Kafka、YAML 入力、行ごとの SQL と件数、中央値・パーセンタイル・標準偏差、Simple mapping、JSON normalize。ファイルの 40.0 % を取り込め、22.0 % は警告なし） | 80.6 % | 91.3 % |
