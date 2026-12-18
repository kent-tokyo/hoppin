# Apache Hop 互換性レポート

[English](hop-compat-report.md) | 日本語

実際の Hop のコードをいまの Hoppin がどれだけ引き継げるかを、Apache Hop 2.20 に同梱されているパイプラインとワークフロー（ソースリリースの `integration-tests`）で測ったもの。これらのファイルはほぼすべての Hop プラグインを使っており、Hoppin が対応する予定のないもの（Neo4j、Beam、Spark、LDAP）も多く含むため、厳しめの測定になる。ふつうのプロジェクトはこれより高くなる。

2026-12-18、0.7.0（PR #160 まで）で測定。

## まとめ

| | Hop 2.20 integration tests | Hoppin が対応予定のないプラグインを除く |
| --- | --- | --- |
| Hoppin に同等の機能がある Transform（使用数） | **78.8 %**（6,144 中 4,843） | **92.0 %**（5,262 中 4,843） |
| Hoppin に同等の機能があるワークフローアクション（使用数） | **90.8 %**（4,091 中 3,714） | **96.3 %**（3,858 中 3,714） |
| 対応している Transform の種類 / アクションの種類 | 249 中 77 / 81 中 26 | |

「使用数」はすべてのファイルのすべての Transform・アクションを数える（300 ファイルに出てくる種類は 300 と数える）。対応予定のないプラグインは Transform で 882（うち Neo4j だけで 449）、アクションで 233。

## ファイル

`hoppin hop analyze` はすべてのファイルを試しに取り込み、次のように分類する。

| 状態 | 意味 | パイプライン（1,570） | ワークフロー（951） |
| --- | --- | --- | --- |
| Ready | そのまま取り込んで実行できる | 201 | 146 |
| Ready with warnings | 取り込める。一部の設定の動作が異なる（すべて一覧表示） | 315 | 221 |
| Partial | 種類はすべて対応しているが、まだ対応していない設定がある | 293 | 425 |
| Planned | ロードマップにある種類を使っている | 0 | 0 |
| Unsupported | 対応予定のない種類を使っている、または書き直しが必要 | 761 | 159 |

0.7.0 でロードマップの Phase 7 までを公開したため、そこで予定していた種類は Partial に数える。「Unsupported」のパイプラインのほとんどは Neo4j、Beam、メタデータインジェクション、JavaScript を使っている。

取り込めるファイル（Ready と Ready with warnings）: **35.0 %**（2,521 中 883）。0.6.1 後の 17.4 %、0.6.3 の 30.2 % から上がり、0.7.0 の目標 35 % に届いた。

### Partial の原因

残っている問題がその 1 つだけのファイルの数:

| 原因 | ファイル数 |
| --- | --- |
| 子パイプラインが対応予定のない種類を使っていることだけが原因のワークフロー | 252 |
| ファイル名をフィールドから受け取る Pipeline executor | 10 |
| Vector 型を使う Data grid | 8 |
| Kafka consumer / producer | 7 + 6 |
| Database join、Execute SQL script、Mask fields、Enhanced JSON output、別の Transform の `?` 値を使う Table input | 各 6 |
| Simple mapping、フィールドや URL から読む JSON 入力、JSON normalize、YAML 入力 | 各 5 |

ほかに小さな原因として、Repeat fields、Combination lookup、SQL file output、SFTP put、Process files、File exists がある。

## 出力の照合

Hop 自身のユニットテストは、パイプラインの行をゴールデンデータセットと照合する。`hoppin hop import` で変換し、`hoppin test` で実行できる（[パイプラインのテスト](tests.ja.md)）。integration-tests の `transforms` プロジェクトでは、ユニットテスト 184 件中 182 件を取り込める。そのうちパイプラインも取り込めるのは現在 61 件で、型を考慮して照合すると（`typed`: NULL と空文字は別、数値と日付は値で、テキストは完全一致。`0.00` のような書式を持つ数値の列は、Hop の書き出しと同じく先にその桁数に丸める）**その 61 件中 51 件のテストが成功する**（84 %）。失敗する 10 件:

| テスト | 違い |
| --- | --- |
| 0006-groupby-ignore-aggregate | 数値をテキストにすると `60`（Hop は `60.0`） |
| 0019-split-field-to-rows-enclosure | Split field to rows が囲み文字を使っていない |
| 0026-replace-in-string、0026-replace-in-string-with-backslash | Replace in string の正規表現とバックスラッシュの扱い |
| 0042-formula-logical | 数値に対する `AND` / `OR` |
| 0043-checksum | バイナリのチェックサムと、ゴールデンデータ中の NULL |
| 0077-merge-rows-diff、0077-merge-rows-passthrough | Merge rows の差分フィールドと引き継ぐ列の名前が違う |
| 0084-string-to-timestamp-6306 | エラー行の Hop のエラー説明とコード |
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
