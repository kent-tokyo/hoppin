# Apache Hop からの移行

[English](hop-migration.md) | 日本語

サンプルで移行の流れを試すには、[Apache Hop 移行チュートリアル](hop-migration-tutorial.ja.md)を参照してください。

Hoppin の最初の目標は、いま Apache Hop で動いている業務を Hoppin で動かせるようにすること（[ロードマップ](../ROADMAP_ja.md)、[追従計画](archive/hop-parity.ja.md)）。その第一歩として、Hop プロジェクトに何が必要かを調べる。Hop 自身のサンプルプロジェクトをいまどれだけ引き継げるかは [互換性レポート](hop-compat-report.ja.md) にまとめている。

Hop の Workflow から呼ぶ Pipeline・Workflow は、子の終了を待たずに進めたり、待機時間を制限したりできる。Hoppin はこれらの設定を取り込む。タイムアウト後の停止は協調的で、バックグラウンドの副作用や途中までの結果は異なる場合がある。この範囲を検証するまでは解析上 *Partial* とする。

## `hoppin hop analyze`

```sh
hoppin hop analyze ./hop-project
hoppin hop analyze ./hop-project/pipelines/sales.hpl
hoppin hop analyze --env ./environments/dev.json --json ./hop-project > report.json
```

画面の **Hop 移行** では、この JSON をブラウザー内で開き、全ファイル・解析済み別の取り込み率、警告なし率、警告の影響、ファイル別の診断を確認できる。Hop カバレッジ成果物の `fixed-output-results.json` も開けるが、その一致率と実行率は解析ファイルとは別の固定テストケースとして表示する。同時に開いただけでは同じ実行の結果とは限らないため、比較前にリビジョンと対象群を確認する。この画面自体はプロジェクトの解析やテストの実行を行わない。

フォルダー以下のすべての `.hpl`（パイプライン）と `.hwf`（ワークフロー）、およびプロジェクト設定を読み込み、次を表示する。

- **件数**: パイプライン、ワークフロー、Transform（うち現在 Hoppin に同等機能があるもの）、ワークフローのアクション。
- **このバージョンの Hoppin での状態**: パイプライン・ワークフローを次に分けて数える。*Ready*（`hoppin hop import` で変換でき、引き継がない設定がない。変換方法だけを示し結果が Hop と同じメモは残る）、*Ready with warnings*（変換できるが、引き継がない設定があるか、変数・ファイルの確認が必要。理由はメモに示す）、*Partial*（どの部分にも対応しているが、設定のために取り込みが止まるか、ワークフローが実行するファイルが Ready でないか、既知の実行結果の差がある。先に手直しが必要）、*Planned*（後の Phase が必要）、*Unsupported*（書き直しが必要）。Ready・Ready with warnings・Partial は、各ファイルを `hoppin hop import` と同じように変換して（何も書き出さずに）判定する。
- **ロードマップの各 Phase 完了後に対応できる数（予定の機能を含む）**: 各 Phase が終わった時点で、すべての部分に対応できるパイプライン・ワークフローの数（累計）。ファイルは、その中で最も後の Phase を必要とする部分に合わせて数える。*rewrite/other* は、書き直しが必要な部分（JavaScript、Java、シェルスクリプト、メタデータインジェクション）か、ロードマップにないプラグインを含むファイル。
- **Transform・アクションの種類**: 使用数、ファイル数、Hoppin の対応状況。*equivalent*（現在 Hoppin に同等機能があり、`hoppin hop import` で変換する）、*planned: Phase N*、*needs a rewrite*、*not planned* のいずれか。
- **接続**: 名前、使用数、データベースの種類、Hoppin の対応状況（現在は PostgreSQL・MySQL・MariaDB・SQL Server・Oracle・SQLite・Snowflake。BigQuery は Phase 5）。
- **ファイル**: パイプライン・ワークフローごとに、状態とその理由、Phase 別の必要事項、警告。

ファイルの変更や実行、データベースへの接続はしない。

### パイプラインが後の Phase を必要とする理由

| 理由 | Phase |
|---|---|
| すべての Transform に同等機能があり、1 入力から 1 出力への 1 本の流れ | 1 |
| 分岐・合流（出力や入力が 2 つある Transform、複数の入力、true / false の行を別々の Transform へ送るフィルター） | 2 |
| エラー行を別の Transform へ送る（エラー処理） | 2 |
| Merge Join、Group By、Sort Rows、Stream Lookup、Calculator などの Transform | 3 |
| サブパイプライン、変数（Get / Set Variables、Pipeline Executor） | 4 |
| JSON、XML、REST、Parquet、一括ローダー、Insert / Update | 5 |
| すべてのワークフロー（ワークフローエンジンは Phase 4） | 4 以降 |

### 警告

- **未定義の変数**: `${NAME}` や `%%NAME%%` のうち、ファイル自身のパラメーター、それを実行するパイプライン・ワークフローのパラメーター、プロジェクト変数（`project-config.json`）、プロジェクト内のどこかの Set Variables で設定される変数、`--env` で渡した環境ファイルの変数、Hop の組み込み変数（`PROJECT_HOME`、`Internal.*`、`HOP_*`、Java のシステムプロパティ）のどれでもないもの。シェルの環境変数や、`--env` で渡していない Hop の環境から来る変数はここに表示される。
- **未定義の接続**: Transform やアクションが使う接続に、`metadata/rdbms/` のファイルがない。
- **存在しないファイルの実行**: Pipeline / Workflow アクションや Executor 系の Transform が指定する `.hpl` / `.hwf` がない（`${PROJECT_HOME}` と現在フォルダーの変数を置き換えた後で確認。他の変数を含むパスは確認しない）。

### プロジェクト

指定したパスか、その上にある最も近い `project-config.json` のフォルダーをプロジェクトとし、その `metadataBaseFolder` と `config.variables` を使う。下のフォルダーに別の `project-config.json` があれば別のプロジェクトとして扱い、そのファイルには専用の `PROJECT_HOME`・変数・接続を使う。`project-config.json` がなければ、指定したフォルダーをプロジェクトとし、その下に `metadata/` があれば使う。

### Hop 自身のファイルで確認済み

解析処理と Transform・アクションの一覧は、Apache Hop 2.20 のソースリリースに含まれるすべての `.hpl` と `.hwf`（パイプライン 1,945、ワークフロー 1,037、Transform 249 種類、アクション 81 種類。大半は統合テスト）で確認した。統合テスト（68 プロジェクト、2,521 ファイル）の解析は約 0.5 秒。読み込めなかったのは、Hop のリンターのテスト用にわざと壊してある 1 ファイルだけ。

レポートは **Database / file work** も別に数える。その定義と実行先がすべて、RDB とファイルだけを使う定義の件数だ。グラフ DB・NoSQL、キュー、Beam / Spark、クラウドのアプリ、AI モデルを使う定義はこの行から除く（`--json` の `other_systems` に使っているものが出る）。

## `hoppin hop import`

プロジェクト全体を試すには、`hoppin hop import --dry-run --json ./hop-project` を実行します。単独の定義と、ワークフローからたどれる子定義の変換結果を確認できます。エラーや警告を確認したら、`hoppin hop import ./hop-project` で変換できる定義を元のファイルと同じ場所に保存します。[プロジェクト一括移行の確認項目](hop-project-compatibility.ja.md)を参照してください。

Text File Input の複数ヘッダーとフッターは、CSV 入力の `skip-leading` と `skip-trailing` に引き継ぎます。ヘッダーを使う場合は、最後のヘッダーレコードが列名になります。件数は CSV を解析した後のレコード単位です。ヘッダーやフッターに引用符で囲んだ複数行の値がある場合は、移行前後の出力を照合してください。

Regex Evaluation は、文字列全体の一致判定と新しい文字列キャプチャ列を `calc` に変換する。空文字は Hop の既定設定と同じく NULL として扱う。Java と Rust の正規表現は特に Unicode の扱いが異なる場合があるため、移行前に出力を比較する。既存キャプチャ列の置換、文字列以外や書式付きのキャプチャ列、正規等価・コメント・Unix 改行モード、Hop 変数を含むパターンは取り込めない。Hop で列を置換しない場合、出力列名は新しい名前にする。

Select Values が名前を変更せずトリムもしない Timestamp の年を含む書式付き変換を 1 件だけ行う場合、英字と空白だけの不正な文字列のエラー経路では、Hop の JDBC 形式の説明文を再現する。それ以外の変換エラーは Hoppin の説明文を残す。生成する説明文の改行は取り込みを行った OS の形式なので、別の OS に定義を移す場合はエラー文を再確認する。

```sh
hoppin hop import sales.hpl                 # 同じフォルダーに sales.hoppin.toml を書く
hoppin hop import -o jobs/sales.toml --env ./environments/prod.json sales.hpl
hoppin run sales.hoppin.toml
```

パイプラインを [パイプライン定義](pipelines.ja.md) に変換する。取り込めるのは CSV input、Text file input（1 ファイル）、Microsoft Excel input（1 シート）、Select Values（選択・名前変更・削除・型変更）、Filter Rows（`=`、`<>`、`<`、`>`、`IS NULL`、`IN LIST`、`CONTAINS`、`STARTS WITH`、`ENDS WITH`、入れ子の AND / OR / NOT。true / false の送り先は `when = "true"` / `when = "false"` のホップになる）、Add Constants、Dummy、Data grid（Binary のフィールドは注記付きで文字列のまま）、Generate rows（決まった行数）、Abort、Write to log、Detect empty stream、Get file names（1 フォルダー。マスクは `*` / `?` に変換、できなければ `regex`）、Load file content in memory（`content = true` の `file-list`。テキストのみ、1 ファイルかフォルダーとマスク）、Properties input（`.properties` ファイル。`properties-input`）、Get variables（入力がなければ 1 行、あれば各行に追加）、Formula（`calc` として。IF、AND、CONCATENATE、SUM、DATE、TODAY などのよく使う関数と `&`、`^`、`%`。NA、ISNA、IFNA は NULL の判定になる。IFERROR などそれ以外の関数は、その名前を示して取り込みを止める）、Copy rows to result と Get rows from result（`to-result` と `from-result` として）、Set variables（`set-variables` として。どのスコープもパイプラインを実行するワークフローになる）、REST client・HTTP client・HTTP post（`LIST` など独自のメソッドも含めて `http` として。ログイン、プロキシ、トラストストアは引き継がない。HTTP post のフィールドからのボディパラメーターとファイルの送信は取り込みを止める）、Blocking transform（何もしないステップとして。出力は最後にまとめて書くため）、Calculator（四則演算、平方根、丸め、NVL、日付、大文字・小文字と文字数。文字列同士の加算は Hop と同じく連結。一時フィールドは後で削除）、String operations、Replace in string、Strings cut、Set field value to a constant、Null if、Value mapper、If null（フィールド指定・全フィールド）、Sort rows、Sorted merge（`sort` として。入力はホップで合流する）、Group by と Memory group by（中央値、パーセンタイル、標準偏差、NULL を含む最初・最後の値も。整数の平均は小数を残す。Hop は切り捨てる）、Unique rows と Unique rows (HashSet)、Merge join、Stream lookup、Switch / case、Append streams、Data validator、Database lookup、Text file output、Excel writer、JSON normalize input（ファイルから。`json-input` として。レコードのパスは `path`、入れ子のキーはドット区切りの列、配列は JSON テキストのまま。ほかの区切り文字、深さの上限、配列の扱いは取り込みを止める）、YAML input（ファイルから。`format = "yaml"` の `json-input` として。パスだけのキーは各文書またはリストの各項目のキー）、JSON input（ファイルから。`$.data.items[*].name` のように 1 つの配列を読む JSONPath。その中の配列 1 つまでは `$.data.orders[*].lines[*].sku` のように読め、`explode` になる）、Table input、Table output で、つなぎ方は自由（複数の入力・出力、分岐、合流、エラー処理）。行を振り分ける（distribute）Transform は `send = "distribute"` になり、コピーが既定。エラー処理は `when = "error"` のホップになり、エラー行には Hop のエラーフィールド名の代わりに `error_step`、`error_column`、`error_reason` の列が付く。どのホップにもつながっていない Transform は、注記を付けて除外する。出るホップだけがある REST client と HTTP client は、Hop と同じくリクエストを 1 回送る。パイプラインのパラメーターと、使っているプロジェクト変数・`--env` の変数は `[parameters]` になる。`${Internal.Entry.Current.Folder}` は定義ファイル自身のフォルダーになる。

値を変換する Transform は [計算式](pipelines.ja.md#計算式) を使う `calc`・`map`・`if-null` ステップになる。Hop との違い: `trim` は全角空白も除く。Calculator の変換マスクと If null のマスクは使わない（値は入力データと同じ規則で読む）。計算式にまだ対応する関数がない Calculator の種類（ハッシュ、あいまい一致、ファイルの検査、XML エスケープなど）は、その名前を示して取り込みを止める。

Sort rows・Group by・Unique rows は `sort`・`group-by`・`unique` ステップになる（[並べ替えと集計](pipelines.ja.md#並べ替えと集計)）。Hop との違い: 文字列は文字コード順に並べるので、大文字・小文字を区別しない並べ替えと照合順序は引き継がない（注記を出す）。Hoppin の `unique` は隣り合う重複だけでなくすべての重複を除く（並べ替えた後なら結果は同じ）。Group by の「全行を含める」、行番号、累積・百分位の集計、Unique rows のカウンター列と重複時のエラーは、その名前を示して取り込みを止める。

Join rows（直積）は `how = "cross"` の `join` ステップ（入力が 3 つ以上なら、メインの入力を先頭にした連鎖）と、その条件を表す後ろの `filter` になる。キーのない Merge join も直積の `join` になる。XML Output (Advanced) は要素ツリーから `template` を組み立てた `xml-output` ステップになる（ループ、グループ化、属性、文書断片。`0.00` などの数値書式と日付書式は前に置く `calc` になる。分割、zip、フィールドへの出力、UTF-8 以外の文字コードは取り込みを止める）。Neo4j Cypher、Cypher Builder、Neo4j Output、Neo4j Graph Output は `neo4j-cypher` ステップに（Graph Output はプロジェクトのメタデータからグラフモデルを読む。フィールドの値で選ぶラベルとリレーションは引き継ぐ。座標型のプロパティ、グラフを返す設定、モデル検証、transform による索引の作成は対象外）、Cypher script、Neo4j の索引・制約のアクションは Cypher を持つ `sql` アクションになる。Neo4j へは Bolt ではなく接続設定の HTTP ポート（7474）に接続し、行ごとの文はそれぞれ確定する。Memgraph、FalkorDB、Apache AGE の接続も引き継ぐ（`bolt://`、`falkordb://`、`age://`）。Apache AGE はノードのラベルが 1 つで `FOREACH` がないため、それを必要とするマッピングは取り込みを止める。索引・制約のアクションは Neo4j、Memgraph、FalkorDB 向けに書く（FalkorDB は索引のみ）。Gremlin の接続は対象外である。LDAP Input と LDAP Output は `ldap-input` と `ldap-output` ステップになる（パイプラインに直接書いたパスワードは `${LDAP_PASSWORD}` に置き換える。フィールドで検索条件を変える設定、行番号、値の繰り返し、StartTLS は対象外。サーバー証明書は常に検証する）。MongoDB Input、Output、Delete は `mongodb-input`、`mongodb-output`、`mongodb-delete` ステップになる（接続先は接続設定のホスト名とポートから取り、接続文字列は使わない。フィールドから組み立てるクエリ、配列要素の変更、索引の作成は対象外。UUID は文字列として保存する）。Combination Lookup/Update は、履歴を持たない `dimension` ステップになる（ハッシュコードと最終更新日時の列は対象外）。XML Output は、ルート要素の中に 1 行につき 1 要素を書く（フィールドは要素か属性）。PostgreSQL、MySQL、MariaDB の JDBC URL を手入力した接続（「Generic database」を含む）は、接続先を URL から読む。Merge join は `join` ステップ、Stream lookup は `lookup` ステップになる（[結合とルックアップ](pipelines.ja.md#結合とルックアップ)）。join は入力を自分で並べ替えるので、その前の Sort rows は残しても除いてもよい。Stream lookup の値の型、「メモリを節約」「ソート済みリスト」の設定は要らない（追加する列はルックアップ表の型のまま）。Switch / case は `switch` ステップ（ケースの値は列の型に変換して比べる。1 つの値を複数の行き先に送る設定は取り込みを止める）、Append streams は `append` ステップになる。Database lookup は表を 1 回だけ読む `db-lookup` ステップになる（並び順の列はクエリの `ORDER BY` になり、キャッシュの設定は要らない）。「失敗時に行を渡さない」は後ろの `filter` になる。`=` 以外の条件は取り込みを止める。Kafka consumer は、サブパイプラインがレコードを渡すだけ（Get records from stream から Dummy を経由するだけ）なら `kafka-input` になる（Hop のフィールド名は `rename` になる。コンシューマーグループはなく、アイドル時間のあいだレコードが来なければ必ず終わる）。Kafka producer は `kafka-output` になる（トピックはフィールドからでもよい）。TLS / SASL の設定は取り込みを止める。サブパイプラインの Get records from stream（Injector）は `from-result` になる。サブパイプラインの Mapping input と Mapping output は、単独で取り込むと `from-result` と `to-result` になる。Simple mapping はサブパイプラインの変換をそのまま埋め込み、対応付けたフィールド名は前後の `rename` ステップで変える（Mapping input から Mapping output まで一直線の場合のみ。分岐、複数のマッピング、サブパイプラインへのパラメーターの受け渡しは取り込みを止める）。Database join は `db-query` ステップになる（行ごとに 1 回問い合わせる。行数の上限とキャッシュの設定は引き継がず、ファイルから読む SQL は取り込みを止める）。ほかの変換から値を受け取る Table input は `params = ["*"]` と `keep-input = false` の `db-query`、Execute row SQL script は `query-column` の `db-query`（各行のフィールドが SQL。コミットサイズは使わない）、Execute SQL script は `execute = true` の `db-query` になる（追加・更新・削除・読み取りの件数フィールドは `inserted`、`updated`、`deleted`、`read` になる。入力のない 1 回だけの実行は、前に 1 行の `data-grid` を置き、件数の 1 行を出力する。ファイルから読む SQL は注記付きで `query` に写す）。Data validator は `validate` ステップになる（[検証](pipelines.ja.md#検証)）。NULL の許可、データ型の確認、最小・最大の値と長さ、正規表現、開始・終了の文字、許す値を引き継ぐ。理由の文は Hoppin のもので、Hop のエラーコードと説明は引き継がない。それ以外の確認（NULL のみ許可、別の Transform から読む値、許さない文字やパターン）は、その名前を示して取り込みを止める。Add sequence と Add value fields changing sequence は `sequence` ステップになる（データベースのシーケンスと、別の Transform から開始値・増分を読む設定は取り込みを止める）。Field splitter は `split` ステップになる（フィールドの型と囲み文字は引き継がず、部分は文字列のまま。必要なら後ろに `cast` ステップを置く。`b=` などの ID で探すフィールドは `calc` の `regex_extract` になる）。Split field to rows は `split-rows` ステップになる（「分割した列を除く」は `remove` ステップを加える。「行ごとにリセット」なしの行番号は取り込みを止める）。Row denormaliser は `pivot` ステップ、Row normaliser は `unpivot` ステップになる。pivot は隣り合う行だけでなく、グループの値が同じすべての行をまとめるので、その前の Sort rows は残しても除いてもよい。出力はグループのフィールドの順に並ぶ。新しい列は値の列の型のまま（変換先の型と書式は使わない）。なし・合計・平均・最小・最大・件数・カンマ区切りの連結以外の集計は取り込みを止める。Analytic query は `lag` と `lead` を使う `window` ステップになる。Hop と同じく同じグループの行は隣り合っている必要があるので、その前の Sort rows は残す。Merge rows (diff) は `diff` ステップになる（「入力のレイアウトを揃える」は `align = true`）。Data set input と Data set output（Hop の単体テスト）は、データセットの CSV ファイルを読み書きする `csv-input` と `csv-output` になる。両方の入力を自分で並べ替えるので、その前の Sort rows は残しても除いてもよい。Dimension lookup/update（更新あり）は `dimension` ステップになる。Insert のフィールドは `fields`、Update は `update`、Punch through は `update-all` になる。変更は最後に 1 つのトランザクションで書き込む（コミットサイズは使わない）。参照のみ、シーケンスや自動採番によるテクニカルキー、別の開始日、最終更新日などのフィールド種別は取り込みを止める。

ワークフロー（`.hwf`）は[ワークフロー](workflows.ja.md)になり、実行するパイプラインとワークフローもそれぞれの Hop ファイルの隣に取り込む（`load.hpl` → `load.hoppin.toml`。既にあるファイルは `--force` がなければ残し、取り込めないファイルがあっても他は続けて報告する）。開始アクションはなくなり、その次のアクションから始まる（繰り返し実行の設定は引き継がないので、cron やタスク スケジューラで `hoppin run` を実行する）。取り込むアクションは Pipeline、Workflow、SQL、File exists、Copy files、Move files、Delete file(s)、Create folder、Write to log、Wait for（delay）、Dummy、Success、Abort、Delete folders、Check files exist、File compare、Create file、Write to file、Set variables、Simple evaluation（変数の評価。「between」は 2 つのチェックになる）、Evaluate table content（行数）、Check DB connections、Shell（スクリプトを直接書いたものとスクリプトファイル）、HTTP（GET の応答をファイルに保存する `download`。変数で書いたプロキシのログイン情報はプロキシ URL に入れる。アップロードと REST 接続は取り込みを止める）、Repeat と End repeat（`repeat` / `end-repeat`）。ホップは成功・失敗・無条件の設定を保つ。次のアクションを並列に実行する指定は `parallel = true` になる。Copy / Move files は「サブフォルダーを含める」（`subfolders = true`）、「コピー先がファイル」（`to-file = true`）、コピー先に同名ファイルがあるときの動作（Copy: 上書きか残す、Move: 上書き・残す・別名。`if-exists`）を引き継ぐ。元フォルダーが複数あるアクションは元フォルダーごとのアクションに分けて順に実行し、失敗したときは Hop のアクションの失敗と同じ先へ進む。ワイルドカード（正規表現）は `*` と `?` に変換する（変換できないパターンは取り込みを止める）。Hop との違い: Move files でコピー先に同名ファイルがあるときの「削除」「別フォルダーへ移動」は、ファイルをそのまま残す（メモを示す）。子パイプラインには指定したパラメーターに加えて、子が宣言しているパラメーターも渡る。結果の行ごとの実行と結果のフィールドからのパラメーターは取り込みを止める。ファイルから読む SQL は `sql` アクションの `file` になる。

Hoppin が引き継がない設定（フィールドの書式、Excel のテンプレートや書式、オフにしたヘッダー行など）は画面とファイルの先頭に一覧で示す。まだ取り込めないパイプラインは、Transform ごとに必要なこと（例:「branches need the graph engine (roadmap Phase 2)」）を示して止まり、何も書き出さない。既存の出力ファイルは `--force` がなければ上書きしない。

データベース接続（`metadata/rdbms`）は `${名前_URL}` パラメーターになる（例: `DWH_URL = "postgres://etl@db.example.com:5432/dwh"`）。変数で書かれたパスワードは変数のまま（`${DWH_PASSWORD}`、実行時に環境変数から読む）。暗号化された、または平文のパスワードはファイルに書かないので、パスワード入りの `DWH_URL` を環境変数で設定する。名前に PASSWORD、SECRET、TOKEN、KEY を含むプロジェクト変数もコピーしない。対応するのは PostgreSQL（Redshift / Greenplum を含む）、MySQL、MariaDB、SQL Server、Oracle、SQLite の接続で（Oracle はサービス名で接続する。`/ORCLPDB1` と書かれたデータベース名は `oracle://…/ORCLPDB1` になり、SID の場合は確認するよう注記を出す）、それ以外は理由を示して止まる。「データベースフィールドを指定」した Table output は select と rename のステップになり、「テーブルを truncate」は取り込みと同じトランザクションの `truncate = true` になる。PostgreSQL Bulk Loader・MySQL Bulk Loader・SQL Server Bulk Loader はフィールドの対応付けを含めて `db-output` になる（ロードアクション TRUNCATE と SQL Server の truncate は `truncate = true`）。MySQL の REPLACE は `mode = "upsert"`、IGNORE は `mode = "insert-new"` になり、どちらもテーブルの主キーで照合する（ファイル内に同じキーが 2 回あるとロードを止める。MySQL はどちらか 1 行を残していた）。Insert / update・Update・Delete は、キーを含めて `mode = "upsert"`・`"update"`・`"delete"` の `db-output` になる（キー条件は `=` のみ）。「update = N」のフィールドは追加時だけ書き、上書きしない。Insert / update の「更新しない」設定（または更新するフィールドがない場合）は `mode = "insert-new"` になり、キーが既に表にある行はそのまま残す。Modified JavaScript value のスクリプトが代入だけでできている場合（`var c = a + " " + b;`、四則演算、比較、`? :`、`toUpperCase()` / `trim()` / `substring()`、`Math.round` など、`getVariable`）は、スクリプトの出力フィールドを列にした `calc` ステップ（型は `cast`）になる。演算は `hop_js` 関数で [JavaScript の規則](hop-project-compatibility.ja.md#javascriptの値の扱い)に従う。Java 式 (Janino) は、リテラル、項目名、四則演算、比較、`&&` / `||` / `!`、`? :`、主な文字列メソッド、`Math.round` / `Math.abs`、`stripAccents`、`capitalizeFully` の範囲なら `calc` ステップになる。型の扱いは Java と同じ (整数の割り算、`"a" + null`)。Java が例外を投げる値ではその行で止め、範囲外の式は取り込みを止める。`if`、ループ、関数、Java の呼び出し、`setVariable`、開始・終了スクリプトがあるときは、書き直す行を示して取り込みを止める。Hop 自身のサンプルでは JavaScript ステップの約半分が変換できる。Synchronize after merge は、操作フィールドとその値（`flag`、`insert-when`、`update-when`、`delete-when`）を持つ `db-sync` になる。フィールドからのテーブル名には対応していない。フィールドを読む JSON input（ファイル名や URL ではないもの）は、出力フィールドごとに `json_value(フィールド, パス)` を持つ `calc` ステップになる（型のあるフィールドには `cast`。Hop で元のフィールドを削除する設定なら削除する）。すべてのパスが 1 つの配列の要素を読む場合（`$.items[*].sku`）は、要素ごとに 1 行にする `json-explode` ステップになる（Hop で削除する設定でなければ元のフィールドは残す）。そのほかの複数の値を返すパス（`..`、関数、`[*]` と単一の値の混在）は取り込みを止める。Get data from XML（1 ファイル、またはフォルダーと `*`・`?` に変換できるマスク）は、ループのパスとフィールドのパス（要素名、`a/b`、属性は `@名前`。型のあるフィールドには `cast` ステップ）を持つ `xml-input` になる。フィールドや URL からの XML、パス中の `..` は取り込みを止める。Add a checksum はフィールドに対する `md5(...)`・`sha1`・`sha256`・`sha384`・`sha512`・`crc32`・`adler32` の `calc` になる（ダイジェストは 16 進の文字列。結果の型が binary・string のときは注記を出す）。UUID・Internet Address・JSON 型のフィールドは文字列になる。Pipeline executor と Workflow executor（1 行につき 1 回の実行）は `run-each` になる。フィールドからのパラメーターは `params`、固定値は `values` になり、ファイル名は取り込み後の子（`child.hoppin.toml`。子も取り込むこと）を指す。実行結果の出力先がある場合は、結果とエラー数のフィールドを入力行に追加する。時間、行数、ログは出力しない。フィールドからのファイル名は `file-column` になる。グループサイズとグループ項目は `group-size` / `group` になり（グループの行を結果行として子に渡す）、出力先へ送る結果行は、一覧にあるフィールドの `results` になる。グループ時間は取り込みを止める。パイプラインのユニットテスト（`metadata/unit-test/*.json`）と Run pipeline unit tests アクションは、`hoppin test` と `run-tests` アクション用に取り込む（[パイプラインのテスト](tests.ja.md#apache-hop-から)）。Parquet output は `parquet-output` になる（フィールドは select と rename のステップ。圧縮は Snappy・ZSTD・無圧縮。ファイル名の日付や分割、パーティション出力は変換を止める）。Hop の Parquet input はファイル名を入力行から読むため変換しない。`file` を指定した `parquet-input` ステップを使う。Amazon S3（`s3://bucket/...`）と SFTP サーバー（`sftp://user@host/...`）のファイル名はそのまま残り、そのまま動く。`sftp://` のファイル名にあるパスワードは削除する（`HOPPIN_SFTP_PASSWORD` を設定するか鍵を使う）。

### SFTP ワークフローアクション

Hop の SFTP 送信・受信アクションと `sftp-connection` メタデータを `sftp-put`・`sftp-get` に変換する。接続先のホスト鍵の確認が必要で、転送したファイル名はワークフロー結果に追加しない。アクション固有の鍵ファイル、プロキシ、転送後の削除・移動、前の結果からの入力は取り込みを停止する。パターンは Rust の正規表現として解釈するため、Java 固有の構文は書き換える。詳しくは [SFTP folders](workflows.md#sftp-folders) を参照。

### CSV 入力のフィールド

CSV 入力では、Hop と同様にまずヘッダー名が一致する列を割り当て、残りを順に対応させる。ヘッダーがない場合は位置で対応させる。形式指定のない整数・数値・真偽値は型変換する。形式付きフィールドや未対応の型は文字列のままにし、変換時の注記に列名を示す。NULL の表記、重複ヘッダー、不正な行、地域ごとの数値形式には Hop との差があり得るため、元データで結果を確認する。


Calculator の `BASE64_DECODE` は、指定された String・Boolean・Integer・Number の出力型を維持し、同じ変換内の後続計算にも反映する。それ以外の復号後の型は取り込みを停止する。文字列からの型変換には Hoppin の規則を使うため、ロケール別の書式や不正な値の扱いは Hop と照合する。

Hop の File exists は `file-exists` になる。ローカルの相対パスは Hoppin 定義ファイルのフォルダーから解決し、存在と任意の種類の列を引き継ぐ。リモート VFS URL、文字列以外のパス、未解決の変数は行をリジェクトする。Hop の結果ファイルにファイル名を追加する設定は取り込みを停止する。元の作業フォルダーとの差を確認する。

### Calculator の週番号

Hop Calculator の `WEEK_OF_YEAR` は、Hop ファイルに保存されない Java 実行環境のロケール設定に依存する。取り込み後は既定で日曜始まり・第 1 週の最少日数 1 日とする。元の環境に合わせて、`HOPPIN_HOP_WEEK_FIRST_DAY`（月曜 1〜日曜 7）と `HOPPIN_HOP_WEEK_MIN_DAYS`（1〜7）を `--param`、環境ファイルまたは環境変数で指定する。ISO の規則なら `1` と `4`。計算は Hoppin の日付・時刻と先発グレゴリオ暦を使うため、Java の歴史的な改暦やタイムゾーン変換とは異なる場合がある。`WEEK_OF_YEAR_ISO8601` はこの設定の影響を受けない。

### 実行中の Hop と比べていない変換

Hop 2.20 のクライアントには Avro、pgvector、CrateDB bulk loader の変換がないため、次の取り込みは Hop の統合テストのファイルと実際のサーバーだけで確認している。一度は手元の Hop の結果と比べること。

- **Avro File Input、Avro Decode、Avro の出力**は、型変換付きの `avro-input` と `avro-output` になる。スキーマファイルの名前類は書き出さず、レコード全体の列は残らない。
- **PgVector Upsert** は行ごとに実行する SQL になり、実行が成功したときに全行をまとめてコミットする。文書のチャンクを先に削除する設定、ID の列、追加の列には対応しない。
- **CrateDB bulk loader** は PostgreSQL プロトコルでの 1 行ずつの挿入になり、Hop の一括読み込みより遅い。CrateDB にはトランザクションがないため、途中の行で失敗するとそれまでの行は残り、再実行すると二重になることがある。`hoppin run --check` がこれを知らせる。

## Hoppin を更新した後

変換済みの定義は、更新しても書き換わらない。新しい版の取り込みは、同じ Hop ファイルを以前と違う形に変換することがある（不具合の修正後など）。次のコマンドは何も書き込まずに、取り込み直すと何が変わるかを一覧にする。

```bash
hoppin hop import --diff ./hop-project
hoppin hop import --diff --env ./environments/prod.json sales.hpl
```

最初の取り込みと同じオプションを付ける（`--env`、各ポリシー、別の場所に保存した定義なら `-o`）。比べるのはステップと設定で、コメント、画面上の位置、メモ、タグは比べない。手で直した箇所も差分に出るため、`--force` で置き換える前に差分を読む。横に Hop ファイルがない `.hoppin.toml` は、手で確認する対象として一覧に出す。終了ステータスは、同じなら 0、違いがあれば 2、エラーは 1。`--json` で同じ内容を JSON にできる。

0.8.16 以前は JavaScript の計算式の括弧が落ち、`(a + b) * 2` が `a + b * 2` として変換された。`--diff` はこの行を指摘する。`.hpl` が横にある定義を `hoppin run` で実行するときも（ワークフロー経由を含む）、警告を出す。`--strict` を付けると実行しない（終了コード 3）。`.hpl` がない場合や、`${...}` だけで指定されたファイルは判定できない。

### 旧版の変換を探して取り込み直す

```sh
hoppin hop audit ./pipelines              # 取り込み直すと内容が変わる定義と、その理由
hoppin hop reimport ./pipelines --dry-run --backup
hoppin hop reimport ./pipelines --backup  # 取り込み直し、元のファイルは *.bak に残す
```

`audit` は何も書かず、確認が必要なものがあれば終了コード 2 を返します。`hoppin hop import` は定義の先頭行に、変換したバージョンと書き出した内容の指紋を記録します。これで次のように区別します。

| 状態 | 意味 | `reimport` |
|---|---|---|
| `current` | 取り込み直しても同じ。 | 何もしない。 |
| `outdated` | 内容が変わる。手では編集されていない。 | 書き換える。 |
| `unverified` | 内容が変わり、指紋がない（以前の版、Web UI、Python で変換したか、Web エディタで保存し直した）。手編集の有無は分からない。 | `--backup` を付けたときだけ。 |
| `edited` | 取り込み後に手で編集されている。または `--guard-csv` で変換されたように見える。 | `--force` を付けたときだけ。元のファイルは残す。 |
| `needs_options` | ポリシーファイルを使って変換した。または `--env` で変換し、今回指定がない。 | 何もしない。 |
| `no_source`、`cannot_import` | Hop ファイルが横にない、または変換できない。 | 何もしない。 |

説明、タグ、`accept-findings`、ステップの配置は引き継ぎます。それ以外の編集は自動で統合しないので、`.bak` から写してください。Hop ファイルと別のフォルダに保存した定義は見つけられません。

## `hoppin hop compare`

```sh
hoppin hop compare --hop ~/tools/hop --param YM=202611 sales.hpl -- -j sales -e dev
hoppin hop compare --hop-output out/sales_202611.csv sales.hpl   # Hop は実行済み
```

パイプラインを Apache Hop（`--hop` のフォルダーまたは `HOP_HOME` の `hop-run` を、`--runconfig local`、`--param` の値、`--` 以降の引数で実行）と Hoppin の両方で実行し、2 つの出力を行ごとに比較する。Hoppin の出力は一時フォルダーに書くので、Hop のファイルはそのまま残る。値は文字列として比較するが、数値として等しいものは等しいとみなす（`12000`、`12,000`、`12000.00`）。Hop はフィールドの書式で数値を整形するため。最初のいくつかの違いを行・列・両方の値で示す。`--ignore-order` は両方を並べ替えてから比較する（Transform を複数コピーで動かすと Hop で行の順序が変わる場合）。終了コード: 0 一致、2 違いあり、1 エラー。比較できるのはテキストと Excel の出力で、テーブルの比較は今後対応する。

`SystemInfo` は可変のシステム時刻と、昨日・今日・明日・先月・今月・来月の開始・終了を取り込みます。値はローカル時刻でミリ秒精度です。Hop の JVM と Hoppin のタイムゾーン、および夏時間の境界を確認してください。固定のパイプライン開始時刻、実行期間、ホストや JVM の情報など、正確に表現できない種類は取り込みを拒否します。同名の入力列がある場合、Hoppin は値を置き換えますが、Hop は重複列を追加する場合があります。

Formula では、日付と分かる式に整数リテラルの日数を加減する計算と、日付同士の差を暦日として変換します。日付と分かる式を Hop の日付・タイムスタンプ列に出す場合は、午前 0 時のタイムスタンプにします。小数の日数、時刻同士の差、入力列からの日数指定はまだ取り込みません。
