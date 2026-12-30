# Apache Hop 互換性レポート

[English](hop-compat-report.md) | 日本語

実際の Hop のコードをいまの Hoppin がどれだけ引き継げるかを、Apache Hop 2.20 に同梱されているパイプラインとワークフロー（ソースリリースの `integration-tests`）で測ったもの。これらのファイルはほぼすべての Hop プラグインを使っており、Hoppin が対応する予定のないもの（Neo4j、Beam、Spark、LDAP）も多く含むため、厳しめの測定になる。ふつうのプロジェクトはこれより高くなる。

2026-12-18、0.7.3（PR #175 まで）で測定。

## 最新の測定

2026-12-30 に、0.8.36 より後の開発版（コミット `f760cba5`）で、Apache Hop の `2.20.0-rc1` タグ（`f7b464d`）を対象に測った。

| 状態 | パイプライン | ワークフロー | 合計 |
| --- | ---: | ---: | ---: |
| Ready | 330 | 481 | 811 |
| Ready with warnings | 810 | 159 | 969 |
| Partial | 179 | 216 | 395 |
| Planned | 0 | 0 | 0 |
| Unsupported | 251 | 95 | 346 |

取り込めるファイルは **<!-- hop-import-rate -->70.6 %<!-- /hop-import-rate -->**（2,521 件中 1,780 件）、警告なしで取り込めるのは 32.2 %（811 件）である。変換の使用箇所の 91.2 %（6,144 件中 5,606 件）に対応する機能がある。これは取り込みの解析だけの数字である。Hop の出力との比較方法は [Differential checks](hop-differential.md) を参照。結果が変わりうる近似的な変換は数えていない。以下の節は以前の測定である。

## Phase 9 に向けた v0.8.3 の基準値

公開済み PyPI パッケージ `hoppin==0.8.3` と、Apache Hop の `2.20.0-rc1` タグのコミット `f7b464dbf123de6832f79dc0e53a0673066c9d51` で測定した。ソースリリースとのコーパスの一致は別途確認する。

| 状態 | パイプライン | ワークフロー | 合計 |
| --- | ---: | ---: | ---: |
| Ready | 296 | 283 | 579 |
| Ready with warnings | 338 | 137 | 475 |
| Partial | 186 | 377 | 563 |
| Planned | 0 | 0 | 0 |
| Unsupported | 750 | 154 | 904 |

解析できた 2,521 件のうち、警告ありを含む取り込み可能は 1,054 件（41.8%）、警告なしは 579 件（23.0%）。意図的に壊された `lint/run-linter/findings/broken.hpl` 1 件は解析できず、分母に含めていない。Transform の使用箇所は 6,144 中 4,958 箇所（80.7%）に相当機能がある。Python の障害要因集計では、取り込めない子ファイルを実行するファイルが 340 件あり、ほかの障害も併せ持つ場合を含む。これらは取り込み解析の結果で、下記の出力照合は以前の測定値。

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

Hop 自身のユニットテストは、パイプラインの行をゴールデンデータセットと照合する。`hoppin hop import` で変換し、`hoppin test` で実行できる（[パイプラインのテスト](tests.ja.md)）。integration tests の `transforms` プロジェクトでは、184 件中 182 件のユニットテストを取り込め、そのうち 86 件はパイプラインも取り込める（0.7.2 では 61 件）。**86 件中 78 件が成功**（91 %。0.7.3 では 67 件）。照合は型を考慮する（`typed`: NULL は空文字列と区別、数値と日付は値で、文字列は完全一致。`0.00` などの書式を持つ数値列は、Hop が書くとおり先にその桁数に丸める。文字列の列の空欄は、Hop が両方を同じに書くため NULL とも空文字列とも一致する）。別のパイプラインが書くファイルを読むテストは、Hop のプロジェクトと同じくそのパイプラインの後に実行する（`main-*` ワークフローを先に実行）。残る 8 件の違い:

| テスト | 違い |
| --- | --- |
| 0006-groupby-basics | 1 行の標本標準偏差が NULL。Hop は NaN（意図的な違い） |
| 0021 | ファイルを書くのが Beam のパイプラインで、取り込めない |
| 0042 | Formula の結果を整数にするときの丸めが違い、Hop は NULL を 0 として数える |
| 0084-string-to-timestamp-6306 | エラー行の Hop のエラー説明とコード |
| 0088-yaml-input-validate | Hop はリストを行に展開する |
| 0094 | ファイルを書くのが XML Output で、まだ取り込めない |
| 0118、0123 | ファイルを書く Text file output の真偽値と継承した数値の書式を引き継がない |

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
