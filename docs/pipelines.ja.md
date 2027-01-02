# パイプライン定義

[English](pipelines.md) | 日本語

パイプライン定義は、パイプラインのステップを並べた TOML ファイル。Apache Hop から取り込んだパイプライン（`hoppin hop import`）も、今後 Web UI や Python で作るパイプラインも、すべてこの形式を使い、同じエンジンで実行する。

```sh
hoppin run sales.toml
hoppin run --param YM=202612 sales.toml
hoppin run --check sales.toml      # 各ステップの列を確認するだけで、何も書き出さない
```

```toml
format = 1
name = "売上明細の取込"

[parameters]
YM = "202611"

[[steps]]
name = "売上明細"
type = "excel-input"
file = "data/売上明細表_${YM}.xlsx"
sheet = "明細"

[[steps]]
name = "対象行"
type = "filter"
condition = "金額 >= 0 and 区分 in ('通常', '返品')"

[[steps]]
name = "列名"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out/売上_${YM}.csv"
```

`[[hops]]` がなければ、ステップは書いた順に実行する（先頭が入力、間に変換、最後が出力）。`[[hops]]` を書くとパイプラインはグラフになる（[グラフ](#グラフ) 参照）。相対パスは定義ファイルのフォルダーからの相対パス。

エディターでステップを選び、**データの流れ → 列の来歴**から出力列名を指定すると、select、remove、rename、cast、constant、calc、filter、sort、pass を通じて値が依存する列の候補を追跡できる。定義だけを読むため、行の選択や実際の実行は確認しない。外部ファイルやデータベースの入力列は未確認で、列名の衝突時は複数の候補を表示する。結合は入力列を定義から確定できる場合に追跡し、Lookup は追加列の参照元、照合キー、未一致時の既定値または NULL を表示する。未対応ステップや特殊な経路では追跡を停止する。上限が表示された場合は結果が途中までである。

**定義の比較。** Web エディターの「定義の差分」で現在の定義を基準にし、編集または別の定義を開いた後に「現在と比較」を押すと、追加・削除された TOML の行を確認できます。実行設定だけでなく配置やメタデータの変更も含みます。比較後に編集した場合は警告が出るので、もう一度比較してください。基準はこの画面にのみ保持し、再読み込みすると失われます。比較できる定義はそれぞれ 2,000 行・50 万文字までです。出力データの比較ではありません。

列エディターでは入力列名を検索できます。大文字・小文字、全角・半角、ひらがな・カタカナの違いは区別しません。`select` と `remove` の一括操作は検索に一致した入力列だけに適用し、ほかの選択と未検出列の警告は保持します。新たに選んだ列は入力順に末尾へ追加し、既存の選択順は変えません。

エディターの `select` ステップでは、入力列を読み込んだ後、選択した列をドラッグするか矢印ボタンで移動して出力順を変更できます。順序はステップの定義に保存されます。

## ステップ

| 種類 | 設定 |
|---|---|
| `csv-input` | `file`。`encoding`（省略時は自動判定）、`delimiter`（自動判定。タブは `\t`）、`header`（`true` / `false`。自動判定） `skip-leading` はヘッダーまたはデータの前、`skip-trailing` はファイル末尾から除外するレコード数。既定値はどちらも 0。引用符内の改行はレコードの区切りに数えない。`min-file-rows` は一致した各ファイルの読取データ行数の下限（既定 0）。`missing-columns` は任意のローカルファイルやマスクに一致がない場合の出力列。ディレクトリのアクセス障害や壊れたリンクはエラー。下限は予定ファイルの不足、鮮度、加工後の行数を検査せず、即時更新を取り消さない。`structure`（`auto`、または `inspect --structure-out` の規則ファイル）は[帳票形式のファイル](csv-structure.ja.md)を読む。`header-join` は複数行ヘッダーの連結文字、`skip-total-rows` は合計行の除外。`file-name-column` は各行のファイルのフルパスを先頭の列に追加する。`refuse-text` はその文字列を含む値で実行を止める（Hop のエスケープ文字用）。Excel の 1 行目 `sep=;`（`,`、タブ、`|` も）は区切り文字の指定になる |
| `json-input` | `file`。`format`（`lines`: 1 行に 1 オブジェクト、`array`、`yaml`: リスト、1 つのマッピング、`---` で区切った複数の文書で、それぞれ 1 行。自動判定し、`.yaml` / `.yml` は YAML として読む）、`path`（行の配列の位置 `data.items`。`"$"` は 1 つのオブジェクトだけの文書を 1 行として読む）、`columns`（既定は先頭 1,000 行に出てくる全キー）。入れ子のオブジェクトはドット区切りの列（`customer.name`）、配列は JSON テキストのまま。数値は書かれた桁のまま（`0.10`、`12345678901234.567`）。`explode` で各レコード内の配列を行に展開する（[配列を行に展開](#配列を行に展開)） |
| `xml-input` | `file`、`loop`（1 行になる要素: `/orders/order`。先頭の `/` がなければ任意の深さ）、`fields`（列名 = その要素からのパス: `{ id = "@id", customer = "customer", city = "address/city" }`）。列はすべてテキスト（他の型は `cast` ステップで）。要素や属性がなければ NULL。パスは `/` 区切りの要素名、要素自身の `.`、末尾の `@属性` が使える。`ns:name` は `name` にも一致し、`*[name()='x']` は書いたとおりの名前だけに一致する。行より上の要素の属性は `../@id`、`../../@id`、`/root/@id`（ルート要素）で読む。行の外を指すその他の絶対パスの属性（`/order/header/@date` など）は、文書内の最初の値を全行に入れる。ファイルはストリームで読むので大きなファイルも扱える |
| `parquet-input` | `file`。`columns`（既定はすべて、ファイルの順）。Parquet の `DECIMAL(p,s)` は正確な小数、整数は整数、`DATE` は日付、タイムスタンプはタイムスタンプとして読む（タイムゾーン付きで保存された値は UTC として読む）。リスト・構造体・マップは JSON 文字列、バイナリは `0x...`、その他の型はテキストとして読む。同じ名前の 2 列目には `_1` が付く |
| `parquet-read` | `file-column`、`columns = { 列名 = "string" }`。行ごとに指定の Parquet ファイルを読み、列を追加する。ファイル名のない行は飛ばす |
| `fixed-width-input` | `file`。`fields`（順に `{ name, width, align = "right", pad = "0", trim }`。`width` はファイルの文字コードでのバイト数、`name` のない項目は読み飛ばす。読むとき埋め字は取り除くので、ゼロ埋めのコードの先頭ゼロを残すには `trim = false`）、`encoding`（省略時は UTF-8。`cp932` など。UTF-16 は不可）、`records`（既定 `lines`。改行なしで並ぶ場合は `fixed`）、`starts-with`（この文字で始まるレコードだけ読む。全銀ファイルのデータレコードなど）、`skip-header`、`skip-footer`、`allow-short`。項目の合計と長さが違うレコードはエラー。値はすべて文字列なので、型は `cast` ステップで指定する。ホスト(汎用機)のファイルは下を参照。`fields` の代わりに `copybook` で COBOL コピー句を指定できる(UTF-8 か Shift_JIS、パイプラインからの相対パス)。レコードが複数あるときは `record` で選ぶ。`PIC X` / `N` / `9` と編集項目、`COMP`、`COMP-3`、`SIGN ... SEPARATE`、`OCCURS n`(`NAME_1`、`NAME_2`)、`REDEFINES`(最初の定義を使う)、`FILLER` に対応。`V` のない符号なし整数は文字列のまま(先頭ゼロを残す)。`OCCURS DEPENDING ON`、`SYNC`、浮動小数点は拒否する。パック10進とバイナリがあるときは `records = "fixed"` が必要 |
| `spss-input` | `file`(`.sav`、`.zsav`)。`columns`、`encoding`(ファイルの指定を上書き)。値は保存されているコードのまま(値ラベルには置き換えない)。ユーザー定義の欠損値も保存された値のまま。SPSS の日付・時刻は日付・時刻になる。暗号化ファイルと `.por` は読めない |
| `stata-input` | `file`(`.dta`)。`columns`、`encoding`(Stata 14 より前のファイル用。省略時は Windows-1252)。値は保存されているコードのまま。`.`、`.a`〜`.z` は NULL。`%td`、`%tc` は日付・日時、`%tw`、`%tm`、`%tq`、`%th`、`%ty` は期間の初日になる |
| `shapefile-input` | `file`(`.shp`。同じ名前の `.dbf` を並べて置く。まとめた zip も可)。`columns`、`encoding`(属性の文字コード。`dbf-input` と同じ)。行は属性と、図形を WKT にした `geometry` 列(表に `geometry` 列があれば `geometry_wkt`)。座標は保存されたままで、`.prj` の投影は適用しない。マルチパッチは読めない |
| `dbf-input` | `file`（dBase III / IV、Visual FoxPro。メモファイルも読む）。`encoding`（省略時は `.cpg` ファイルかヘッダーの言語バイトから）、`columns`、`include-deleted`。数値は正確に読む。NULL 可の列を持つ VFP の表は非対応 |
| `geojson-input` | `file`(FeatureCollection または Feature)。`columns`。各行は properties(と `id`)の列と、図形を WKT で持つ `geometry` 列になる。整数だけの列は `integer`、`true` / `false` は `boolean`、ほかは文字列(入れ子は JSON) |
| `geopackage-input` | `file`(`.gpkg`)。`table`(表が複数あるときは必須)。`columns`。図形は `geometry` 列の WKT(座標は格納値のまま)。`INTEGER` は `integer`、`BOOLEAN` は `boolean`、ほかは文字列(バイナリは 16 進)。表の全行を読み、読んだ件数が表の件数と違えば実行は失敗する。曲線の図形は読めない |
| `ltsv-input` | `file`(1 行 1 レコード、タブ区切りの `ラベル:値`)。`encoding`(既定は `utf-8`)、`columns`。列はいずれかの行にあるラベルで、すべて文字列 |
| `avro-input` | `file`（Avro のオブジェクトコンテナー）。`columns`。小数は正確に読み、入れ子のレコード・配列・マップは JSON 文字列になる |
| `access-input` | `file`（`.mdb` / `.accdb`）。`table`。`columns`、`password`。読み込み専用 |
| `arrow-input` | `file`（Arrow IPC ファイル＝Feather バージョン 2、または Arrow ストリーム）、`columns`。型の扱いは Parquet と同じ |
| `regex-input` | `file`、`pattern`（列ごとに名前付きグループを 1 つ持つ正規表現。例 `'(?<ip>\S+) (?<status>\d+)'`。行全体に一致する必要があります）、`encoding`、`skip-header`、`unmatched`（`error` が既定。`reject` は却下行として残す。`skip` は読み飛ばす）。空行は飛ばします。列はすべて文字列です |
| `sas-input` | `file`（SAS データセット `.sas7bdat`）、`columns`、`encoding`（ファイルの指定を上書き）。読み込みのみ。フォーマットカタログの値ラベルは適用しません |
| `firebird-input` | `url`(`firebird://user:password@host:3050/path/to/data.fdb`。ホストの後はデータベースの別名でもよい。パスワードは `HOPPIN_FIREBIRD_PASSWORD` でも指定可)。`query`(`SELECT`)か `table`。Firebird 3 以降。`NUMERIC`・`DECIMAL` は全桁保つ |
| `cassandra-input` | `url`(`cassandra://user:password@host1,host2:9042/keyspace`。TLS は `cassandras://`、独自の認証局は `HOPPIN_CASSANDRA_CA`。パスワードは `HOPPIN_CASSANDRA_PASSWORD` でも指定可)。`query`(`SELECT ...`)か `table`。Cassandra と ScyllaDB。`decimal`・`varint` は全桁を文字列で読む(`cast` を足す)。コレクションとユーザー定義型は JSON |
| `dynamodb-input` | `url`(`dynamodb://ap-northeast-1`。別の接続先は `dynamodb+http://localhost:8000`)。`table`。鍵は S3 と同じく `AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、`AWS_SESSION_TOKEN` から取る。表全体をスキャンし(読み込みキャパシティを消費する)、すべての属性が列になる。整数は `integer`、真偽値は `boolean`、ほかの数値は全桁を文字列で読む(`cast` を足す)。リスト・マップ・セットは JSON |
| `clickhouse-input` | `url`（`clickhouse://user:password@host:8123/database`。TLS は `clickhouses://`）。`query`（`SELECT ...`。自分で `FORMAT` を書かない）か `table`。64 ビット整数と小数は全桁を保つ。途中で失敗したクエリは実行を止めます。`readonly = 1` のユーザーは使えません（`readonly = 2` にしてください） |
| `elasticsearch-input` | Elasticsearch / OpenSearch。`url`（`http://user:password@host:9200` または `https://`。`HOPPIN_ELASTICSEARCH_PASSWORD` か `HOPPIN_ELASTICSEARCH_API_KEY`）、`index`（名前・エイリアス・パターン）、`query`（検索 API の query を JSON で）、`columns`。列は `_id` とマッピングの最上位の項目で、オブジェクトは JSON 文字列になり、出力は object・nested・地理・ベクトルの項目へは JSON に戻して書きます。それ以外の型の項目のリストは JSON 文字列として読み、その文字列のまま書きます。検索がタイムアウトしたり一部のシャードで失敗したときは実行を止めます |
| `trino-input` | `url`（`trino://user@host:8080/catalog/schema`。TLS は `trinos://`。パスワードには TLS が必要。`HOPPIN_TRINO_PASSWORD`）、`query` か `table`。decimal は桁をそのまま保ちます。タイムゾーン付き timestamp は文字列です。秒の小数が 9 桁を超える timestamp はエラーです（クエリで cast してください）。Trino 経由で Hive・Iceberg・Delta Lake の表も読めます |
| `rest-input` | `url`。`headers`（`{ Authorization = "Bearer ${API_TOKEN}" }`）、`method`（既定 `GET`。`POST` は `body` と一緒に）、`path`・`columns`・`explode` は `json-input` と同じ。ページ送り: `next`（次ページの URL がある応答内の位置 `links.next`。`cursor-param = "cursor"` を付けるとその値をカーソルとしてクエリに付けて送る）、または `page-param = "page"`（`page-start`、既定 1 から、行のないページまで）、どちらもなければ `Link: rel="next"` ヘッダー。`max-pages`（既定 1000）で終わらない取得を止める。HTTP 429・5xx は 3 回まで再試行（`Retry-After` に従う）。メッセージの URL はクエリを除いて表示し、ヘッダーは表示しない |
| `excel-input` | `file`。`sheet`（省略時は先頭のシート）、`header-row`（1 始まり。`0` はヘッダーなし。省略時は自動判定）、`range`（読むセル範囲 `B3:F200`。`B3:F` は最終行まで）、`columns`（シートの列名の代わりに使う名前を位置の順に指定。指定した列だけ読む） |
| `db-input` | `url`。`query`（`SELECT ...`）または `table`（`schema.table`。全行を読む）。`incremental`（列名。前回以降の行だけを読む）、`incremental-key`、`lookback`、`incremental-nulls`（[増分ロード](#増分ロード)を参照） |
| `select` | `columns = ["a", "b"]`: この列だけをこの順で残す |
| `remove` | `columns = ["a"]`: この列を削除 |
| `rename` | `columns = { "旧" = "新" }` |
| `constant` | `columns = { "列名" = "値" }`: 固定の文字列の列を追加 |
| `cast` | `columns = { "金額" = "decimal(12,2)" }`: `string`、`integer`、`decimal(p,s)`、`float`、`boolean`、`date`、`timestamp`。変換できない値の行はリジェクト。`integer` と `decimal` は指数表記（`1.5E+05`）も正確に変換する |
| `filter` | `condition`: 条件に合う行を残す |
| `hop-row-status` | `cases` を順に評価し、一致がなければ `otherwise` を適用する。状態は `continue`、`skip`、`error`。`string-fields` は文字列比較に必要なString型の列。 |
| `hop-year-guard` | `field`、`year`、任意の `footer-values`。実在する `YYYY/MM/DD` または `YYYY-MM-DD` を検査し、指定年を通過、別年と指定フッターを除外、不正・欠落日付で停止する。 |
| `calc` | `columns = { "税込" = "round(金額 * 1.1)" }`: [計算式](#計算式)で列を設定。既存の列は置き換え、新しい列は末尾に追加。後の列は前の列を使える |
| `map` | `column`、`values = { "A" = "法人", "B" = "個人" }`。`to`（この列に書く）、`default`（表にない値の置き換え先。省略時は元の値のまま、`to` を指定したときは空）。キー `""` は空の値に一致 |
| `if-null` | `columns = { "備考" = "なし", "数量" = "0" }` または `all = "0"`（両方も可）: 空の値を埋める。値は列の型に変換する（合わない値なら実行前に停止） |
| `sort` | `columns = ["支店", "金額 desc"]`: 行を並べ替える（`desc` で降順、`ignore-case` で文字列を大文字・小文字の区別なしに比べる（例: `"名前 desc ignore-case"`）。空の値が先、数値は値の順、文字列は文字コード順。同じ値の行は元の順を保つ）。`memory`（[並べ替えと集計](#並べ替えと集計) を参照） |
| `group-by` | `group = ["支店", "月"]`, `aggregates = { "売上" = "sum(金額)", "件数" = "count()" }`: グループごとに 1 行。グループ列の順に並ぶ。`group` がなければ全行で 1 行。`memory` |
| `sql` | `sql`：前のステップの行に対する `SELECT`。`with`（もう 1 つの表にするステップ）、`memory`。[SQL](#sql) を参照 |
| `unique` | `columns = ["伝票番号"]`（省略時は全列）: 値ごとに最初の行を残し、残りを除く。値の種類はすべてメモリに持つ（短いキー 1 億件で約 6 GB）。それより多いときは、同じ列で `sort` してから `unique-consecutive` を使う |
| `unique-consecutive` | `columns = ["伝票番号"]`（省略時は全列）: 連続する同じ値の行から最初の 1 行を残す。`count = "件数"` で連続する行数を追加できる。Hop の Unique Rows の取り込みに使う。 |
| `join` | `left`・`right`（ステップ名）、`keys = ["商品コード"]`。`right-keys`（右側の列名が違うとき）、`how`（既定は `inner`。`left`・`right`・`full`。`cross` は `keys` なし）、`memory`。[結合とルックアップ](#結合とルックアップ) を参照 |
| `lookup` | `from`（ルックアップ表のステップ）、`keys = { "商品コード" = "コード" }`（メインの列 = ルックアップ表の列。同じ名前なら `["コード"]`）、`values = ["商品名"]` または `{ "名前" = "商品名" }`（ルックアップ表の列 = 追加する列）、`defaults = { "商品名" = "不明" }`、`keep = "first"`（同じキーが複数あるとき最初の行を使う。既定は `"last"`）、`memory`。一致の扱い、期間、似た文字の照合は[汎用ETLの信頼性](generic-reliability.ja.md)を参照 |
| `fuzzy-cluster` | `columns`、`block-by`、`threshold`、`normalize`、`nulls-equal`、出力列名、`memory`。元の行を保持して連結した重複候補のID・件数を付ける（[詳細](generic-reliability.ja.md#重複候補のクラスタリング)） |
| `fuzzy-lookup` | `from`（参照テーブルのステップ）、`column`、`lookup-column`、`algorithm`（`levenshtein`: 編集距離が `min`〜`max`（既定 0〜5）、`soundex`: US Soundex の符号が同じ）、`mode`（`closest` は既定、`all` は一致ごとに 1 行、`concat` は `separator` で連結）、`max-matches`（10、最大 100）、`case-sensitive`、`match-column`（`match`）、`score-column`、`values = [{ column = "name", name = "新しい名前" }]`（`concat` では使わない）。一致がない行は空の列になる。Hop の Fuzzy match と同じ |
| `json-block` | `fields`（`[{ element = "id", column = "id" }]`）、`key`（既定 `data`）、`size`（0 は全行）、`column`（既定 `json`）。`size` 行ごとに、その最後の行へ JSON `{"data":[{…}]}` を足した 1 行を出す（Hop の JSON Output と同じ形）。日付は先に文字列にする |
| `text-chunk` | `column` のテキストを最大 `size` 文字（1000）に分け、1 個を 1 行にする。`strategy` は `character`（空白で切る、`overlap` 200）、`paragraph`（空行か `separator` で切る）、`markdown`（見出しの並びを付けた節ごと）。`chunk-column`（`chunk_text`）のほか、必要なら `index-column`、`position-column`、`id-column`（`source-id-column` の値、なければ連番）、`count-column`。空のテキストは空の 1 行になる。Hop の Text Chunker と同じ |
| `db-lookup` | `url` と `table`（または `query`）、ほかは `from` を除いて `lookup` と同じ。表は実行の最初に 1 回だけ読む。[結合とルックアップ](#結合とルックアップ) を参照 |
| `db-query` | `url`、値の位置に `?` を書いた `query`、`params`（`?` に入れる列を順に。`["*"]` はすべての列）。行ごとにクエリを実行して（`first-row = true` は最初の 1 行だけ使う）結果の列を加える。結果が複数行なら複数行になり、0 行ならその行は捨てる（`outer = true` なら空の列で残す）。`keep-input = false` ではクエリの列だけを出力する。`execute = true` では SQL（`;` で区切った複数の文。どの文も最初の値から順に入れる）を実行するだけで、行はそのまま次へ渡す。`query-column`（`execute` のとき `query` の代わりに）は各行のその列を SQL として実行する。`inserted`、`updated`、`deleted`、`read` に列名を書くと、文が変更した（MERGE は更新として数える）または読んだ行数がその列に入る。`execute` のときはブランチの最後に置ける。値はクォートしたリテラルとして SQL に書き込む。表全体を 1 回読めば済む場合は `db-lookup` のほうが速い。`transaction = true`（`execute` と併用。PostgreSQL、SQLite、MySQL、MariaDB）は全行を 1 つのトランザクションにし、実行が成功したときにコミットする。MySQL と MariaDB では、他の文は単独でコミットすることがあるため、`SELECT`、`INSERT`、`UPDATE`、`DELETE`、`REPLACE`、`WITH`、`VALUES`、`SET @name` だけが使える。表は InnoDB などトランザクション対応のエンジンが必要（それ以外の表に書く文と、そうした表を読むビュー経由の書き込みは実行前に拒否する。ビューの確認には `SHOW VIEW` 権限が必要。トリガーが書く先は確認しない）。併せて `batch-size = 500`（PostgreSQL のみ。行数の列は指定不可）を書くと、最大その行数分の文を 1 回の往復で送る。エラーは失敗した行を示すが、報告の時点で後ろのステップにはその行数分まで先の行が渡っていることがある |
| `ldap-input` | `url`（`ldap://host:389` か `ldaps://host:636`）、`user`、`password`（匿名検索では `user` を省く）、`base`、`filter`、`scope`（`subtree`、`one`、`object`）、`attributes`（`{ 列 = "属性" }`。`dn` はエントリー名）。1 エントリーを文字列の 1 行にする。複数の値は `separator`（`;`）でつなぐ。`hex` は 16 進の文字列にする列。`page-size`、`limit`、`time-limit`。`--features ldap` を付けたビルドが必要である。サーバーが 60 秒応答しなければ実行を終える |
| `ldap-output` | `url`、`user`、`password` は同じ。`operation`（`insert`、`upsert`、`update`、`add`、`delete`、`remove-attribute`、`rename`）、`dn`（列）、`attributes`（`{ 列 = "属性" }`。値は `separator` で複数に分ける）、`update`（`upsert` が既存のエントリーに書く列）、名前の変更では `new-dn` と `delete-old-rdn`、`fail-if-missing`。行は 1 件ずつ書き込み、トランザクションはない |
| `mongodb-input` | `url`（`mongodb://host:27017` か `mongodb+srv://…`）、`user`、`password`、`auth-database`、`database`、`collection`、`query`（絞り込み条件。`pipeline = true` なら集計ステージの並び）、`projection`、`columns`（`{ 列 = "items[0].name" }`）、`document`（ドキュメント全体を JSON で入れる列）。`--features mongodb` を付けたビルドが必要である |
| `mongodb-output` | 接続のキーは同じ。`fields`（`{ column, path, match, operator, when, json, null }`）、`truncate`、`update`、`upsert`、`multi`、`batch-size`（100）。`update` がなければ行ごとに挿入する。あれば `match` のフィールドで探して置き換えるか、各フィールドの `operator`（`$set`、`$inc`、`$push` など）で変更する。`when` は挿入時か更新時にだけ適用する指定である |
| `mongodb-delete` | 接続のキーは同じ。`conditions`（`{ path, operator, column, column2, json }`。`=`、`<>`、`<`、`<=`、`>`、`>=`、`between`、`is null`、`is not null`）か 1 つの `query`。条件の値が空の行は何も削除しない |
| `neo4j-csv` | `folder`、`source`（ファイル名の中ほどに入る名前）、`prefix`、`header`（`neo4j-admin`（既定）か、列名だけの `plain`）、ノードの `from` と `to`（`{ labels = [{ value = "Person" }], properties = [{ name = "id", column = "person_id", type = "string", primary = true }] }`。`type` は `string`、`integer`、`float`、`boolean`）、`relationship`（`{ value = "KNOWS" }` か `{ column = "type" }`、必要なら `properties`）、`only-relationships`、`unique`（`none`、`first`、`last`。2 回現れるノードやリレーションを 1 回だけ書く）、`filename-column`、`file-type-column`。入力が終わると、Hop の Neo4j Generate CSV と同じ CSV を `<folder>/import/` に書き（同じ名前のファイルは置き換える）、ファイルごとに 1 行を出力する |
| `neo4j-cypher` | `url`（Neo4j は `neo4j+http://user:password@host:7474/database` か `neo4j+https://`、Memgraph は `bolt://` か `bolt+s://`、FalkorDB は `falkordb://host:6379/graph` か `falkordbs://`、Apache AGE は `age://user:password@host:5432/database/graph`（`?create=true` でグラフを作る）。FalkorDB は文ごとに確定し、リストは `[a, b]` のような文字列で返す）、`query`（Cypher）か `query-column`、`params`（`{ name = "column" }`。`$name` として送る）、`param-types` と `returns`（`{ name = "string" }`。`string`、`integer`、`number`、`boolean`。`param-types` には `list`（カンマで区切った文字列）、`list:;`、`vector` も書ける）、`name-columns`（`{ n0 = "column" }`。文中の `` `{{n0}}` `` を、その列の値を引用符で囲んだラベルやリレーション型に置き換える）。行ごとに HTTP で文を実行する（Neo4j 5.19 以降は Query API、それより前は旧 HTTP API）。`returns` があると返ったレコードごとに列を足した行になり、なければ行はそのまま次へ渡る。`unwind = "events"` は `batch-size`（既定 1000）行を 1 つのリスト `$events` として送り、文が返した値だけを出力する（`keep-input = true` では行をそのまま次へ渡す）。`returns` があり `unwind` がないとき、`keep-unmatched = true` は文が何も返さない行を、足す列を空にして残す。このとき `vector` のパラメータが空の行は送らない。この形の `url` を持つワークフローの `sql` と `check-db` は Cypher を実行する（行頭の `;` で区切った文を 1 つのトランザクションで実行） |
| `switch` | `column`、`cases = { "通常" = "売上処理", "返品" = "返品処理" }`（値 = 次のステップ。`""` は空の値に一致）。`default`（それ以外の値の行き先。なければその行は除く）、`contains = true`（値がケースの文字を含めば一致。最初に一致したケースを使う）。名前を挙げたステップには switch からのホップが要る |
| `append` | `head`・`tail`（ステップ名）: `head` の全行、続けて `tail` の全行（列は同じ）。`memory`（tail の行はその範囲で、超えた分は一時ファイルで待つ） |
| `validate` | `rules = [{ column = "金額", required = true, min = "0" }, ...]`。`all = true`（1 行の違反を最初の 1 つだけでなくすべて報告）。[検証](#検証) を参照 |
| `sequence` | `column`（追加する整数の列）。`start`（1）、`increment`（1）、`max`（これを超えたら最初の値に戻る）、`reset = ["顧客"]`（この列の値が前の行から変わったら最初の値に戻る） |
| `mask` | `columns = [{ column = "name", prefix = "fn", start = 1000, remember = true }]`: 各値を接頭辞・連番・`suffix` に置き換える（テストや分析用のコピーから個人情報を除く）。`remember = true`: 同じ値は 1 回の実行の中で必ず同じ置換値になる（同じ `pattern` を指定した列の間でも共有）。`trim`・`ignore-case` で値の比べ方を指定。`token = "uuid"` で連番の代わりにランダムな UUID（文字列の列）。`value = "null"` / `"empty"` で列を空にする。NULL と空の値はそのまま。数値の列には接頭辞なしの数値が入る（Hop の Mask fields） |
| `split` | `column`、`separator = ","` または `pattern`（正規表現）、`into = ["都道府県", "市区町村"]`：分けた部分をこの文字列の列に入れ、元の列は除く（`keep = true` で残す）。部分が足りなければ空、余った部分は捨てる |
| `split-rows` | `column`、`separator` または `pattern`：部分ごとに 1 行にする。`to`（元の列を置き換えず、この新しい列に部分を入れる）、`number`（部分の位置 1, 2, ... を入れる新しい列）、`enclosure`（`separator` と一緒に使う。部分を囲み文字で囲める: `enclosure = '"'` なら `a,"b, c"` は `a` と `b, c`。中の二重の囲み文字は 1 文字） |
| `file-exists` | `column` にローカルパスの列、`result` に存在を示す真偽値列を指定する。`file-type` を指定すると `file`・`folder` または NULL の列を追加する。相対パスは定義ファイルのフォルダーから解決する。リモート URL、文字列以外のパス、未解決の変数、アクセスできないパス、判別できない種類はリジェクトする。 |
| `clone-rows` | `count` または `count-column`：元の行に続けて指定数のコピーを出力する。`flag` はコピーを示す真偽値、`number` はコピーの番号（元の行は 0、コピーは 1 から）を追加する。件数列が NULL または無効な場合は行をリジェクトする。 |
| `detect-last-row` | `column` に、最後の入力行だけ true になる真偽値列を追加する。列名を指定しない場合は行をそのまま渡す。 |
| `xml-explode` | XML テキストの列 `column`（`from-file = true` では XML ファイル名）を読み、`loop` が見つけた要素ごとに 1 行にする。入力の列はそのまま残し、`fields`（`{ id = "@id", name = "name" }`。パスは `xml-input` と同じ）を追加する。該当する要素が無い行は出力しない。空の値は Hop と同じく実行を止める |
| `json-explode` | JSON テキストの列 `column` の配列を、要素ごとに 1 行にする。`path`（JSON 内の配列の位置。`items` や `$.data.items`。既定は JSON そのもの）、`fields`（各要素から取り出す新しい文字列の列。`{ sku = "sku", "品名" = "product.name" }`。JSON の列の位置に入る。`fields` がなければ要素そのものが列を置き換える）、`number`（要素の位置を入れる新しい列）、`keep-empty`（既定 `true`: 配列が空・ない行は値が空の 1 行として残す。`false` で除く）、`keep = true`（`fields` と一緒に、JSON の列も残す）。[配列を行に展開](#配列を行に展開)を参照 |
| `pivot` | `key`（値で新しい列を決める列）、`columns = ["4月", "5月"]`（キーの値。それぞれが列になる）と `value = "金額"`、または `{ key = "4月", name = "4月売上", value = "金額", aggregate = "sum" }` の形の項目。`aggregate`（同じグループの値のまとめ方：既定の `last`、`sum`、`count`、`avg`、`min`、`max`、`first`、`concat`）、`group`（グループの列。省くとキーと値以外のすべての列）、`memory`。グループごとに 1 行で、グループの列の順に並ぶ。キーと値の列は除き、ほかの列はグループの最後の値になる |
| `unpivot` | `key`（ラベルを入れる新しい列）、`columns = ["4月", "5月"]` と `value = "金額"`（列ごとに 1 行にし、列名を `key` に、値を `value` に入れる）、または `{ column = "4月売上", key = "4月", value = "売上" }` の形の項目（値の列が複数のとき。同じ `key` の列は同じ行になる）。挙げた列は除く。元の列の型が混ざる値の列は文字列になる |
| `window` | `columns = { "前回" = "lag(金額)", "次回" = "lead(金額)", "2つ前" = "lag(金額, 2)" }`：前の行（`lag`）または後の行（`lead`）の列の値。その行がなければ空。`group = ["顧客"]`（この列の値が変わると最初から数え直す）。同じグループの行は隣り合っている必要があるので、前に `sort` ステップを置く。保持するのは最大のオフセット分の行だけ |
| `repeat` | `columns = [{ to = "店舗", from = "店舗" }]`（それぞれに `when`）、`group`（値が変わると最初からやり直す列）。値を後続の行へ引き継ぐ（帳票のように最初の行にだけ値がある場合の「下へコピー」）。`when` の条件のとき `to` に `from` の値を入れ、それ以外は直前の値を保つ。`when = "not-null"`（既定。空でなければ取る）、`"first"`（グループの最初の行だけ）、または条件式（`"区分 = 'A'"`）。同じグループの行は隣り合っている必要がある |
| `diff` | `reference`（古い行のステップ）、`compare`（新しい行のステップ）、`keys = ["コード"]`。`values`（比べる列。省くとキー以外のすべて）、`flag`（追加する列。既定は `flag`）、`changes`（変わった値を JSON で入れる新しい列: `{"changes":[{"name":{"from":"a","to":"b"}}]}`。変化がなければ空のリスト）、`keep`（どちらかの版の列をフラグの後ろにコピーする: `keep = { old_name = "reference.name", new_name = "compare.name" }`。その版に行がなければ NULL）、`align = true`（入力の列が違ってもよい。出力は古い行の列のあとに新しい行だけの列が続き、その版にない列は NULL）、`memory`。各行に `identical`（同じ）、`changed`（変更）、`new`（追加）、`deleted`（削除）を付ける。削除の行は古い行、ほかは新しい行で、列は古い行に合わせ、キーの順に並ぶ。両方の入力はステップ自身が並べ替える（`memory` の範囲、超えたら一時ファイル） |
| `dimension` | `url`、`table`、`keys = { "顧客コード" = "code" }`（ナチュラルキー：行の列 = テーブルの列）、`key = "customer_tk"`（テクニカルキーの列）。新しいキーはテーブルの最大値 + 1。`technical-key = "uuid"` で UUID、`key-from = "列名"` で行の列の値にする。`fields`（変わると新しい版を追加）、`update`（変わると現在の版を上書き）、`update-all`（変わるとすべての版を上書き）、`output`（テクニカルキーを入れる行の列。既定は `key`）、`version`、`valid-from` / `valid-to`（`date_from` / `date_to`）、`date`（変更日の列。既定は実行開始時刻）、`start` / `end`（`1900-01-01 00:00:00` / `2199-12-31 23:59:59`）、`trim`（既定は `true`）。[ディメンション](#ディメンション) を参照。`valid-from = ""` と `valid-to = ""`（`fields`、`version`、`date` はなし）にすると履歴を持たず、既知のキーには技術キーを返し、新しいキーは追加する |
| `sftp-upload` | `host`、`port`（22）、`user`、`password`（または `HOPPIN_SFTP_PASSWORD` か鍵）、`source`（ローカルファイルの列）、`folder`（サーバー上のフォルダーの列。なければ作る）、`name-column`（サーバー上の名前の列。既定はローカルの名前）、`delete-source = true` または `move-to`（送信後にファイルを移すローカルフォルダーの列）。行ごとに 1 ファイルを送り、行はそのまま通す。サーバーのホスト鍵は `known_hosts` に必要 |
| `pass` | 何もしない（Hop の Dummy の位置を保つ）。分岐の終わりに置ける（行は捨てる） |
| `data-grid` | `columns = ["店舗", "金額"]`、`rows = [["東京", "1200"], ["大阪", ""]]`: 定義に書いた行（入力。すべて文字列で、空の値は NULL。数値や日付は `cast` で変換）。`repeat`（行を送る回数。既定 1） |
| `abort` | `threshold`（通してよい行数。既定 0）、`message`: それより多くの行が届くと、エラーで実行を止め、何も書き込まない（チェック用。フィルターの `false` 側を `abort` へ）。分岐の終わりに置ける |
| `log` | `columns`（既定はすべて）、`limit`（表示する行数）、`message`: 通る行を標準エラーに表示し、そのまま次へ送る。分岐の終わりに置ける |
| `http` | 行ごとに 1 回リクエストを送り、応答を列として追加する。`url`（全行で同じ。`${...}` を使える）か `url-column`。`method`（既定 `GET`。`POST`、`PUT`、`PATCH`、`DELETE`、`HEAD`、`OPTIONS`、または `LIST` などサーバー独自のメソッド）か `method-column`。`headers`（固定。`{ Authorization = "Bearer ${API_TOKEN}" }`）、`header-columns`（`{ X-Request-Id = "id" }`: ヘッダー = 列）、`params`（`{ q = "商品名" }`: クエリパラメーター = 列。NULL なら付けない）、`body-column`（本文として送る列。`content-type` の既定は `application/json`）、`form-columns`（`{ id = "id" }`: 項目 = 列。フォーム形式の本文として送る。NULL の項目は省く）。追加する列は `result`（応答本文。`result = "..."` で名前を変えられる）と、名前を指定したときの `status`（HTTP コード）、`time`（ミリ秒）、`response-headers`（JSON オブジェクト）。HTTP ステータスはそのまま残す（429・5xx は先に 3 回まで再試行）。送れなかったリクエスト（ホストが見つからない、接続拒否、タイムアウト）の行は不正行になる（`when = "error"` のホップで残せる）。リクエストは実行の途中で送るため、失敗した実行でも一部は送信済みのことがある。分岐の終わりに置ける |
| `run-each` | 別のパイプラインまたはワークフロー（`file`、`.hoppin.toml`）を行ごとに 1 回、次の行の前に実行する。`file-column` を使うと、行ごとに列からファイルを取る（`.hpl` / `.hwf` の名前なら、隣に取り込んだ `.hoppin.toml` を実行する）。`params` は列から子のパラメーターを渡す（`{ YM = "month" }`: パラメーター = 列）、`values` は固定のテキストを渡す（`{ MODE = "daily" }`。`${NAME}` は置き換える）。子が使う名前には、このパイプラインの値も渡る。行はそのまま次へ流れる。子が失敗すると実行を止める。ただし `result`（true / false）、`errors`（0 / 1）、`message`（エラー内容。成功時は NULL）で追加する列を指定すると、すべての行が結果付きで流れる。子は終わった時点で出力を書き込む（このあと親の実行が失敗しても残る）。`group = ["key"]`（同じグループの行は隣り合っていること）または `group-size = 100` を使うと、グループごとに 1 回実行し、グループの行を結果行として渡す（子は `from-result` で読む。パラメーターはグループの最初の行から取る。`file-column` の値が変わるところでもグループを区切る）。さらに `results = { total = "integer" }` を指定すると、入力行の代わりに、子が `to-result` で返した行（指定した列と型）を出力する。ブランチの終点にできる |
| `set-variables` | `columns = { "合計" = "TOTAL" }`（列 = 変数）、`defaults = { TOTAL = "0" }`: 行をそのまま次へ送り、1 行の値を変数として残す。[ワークフロー](workflows.ja.md)ではパイプラインの後のアクションが `${TOTAL}` として使える。行がない（または値が空の）ときは既定値か空。2 行以上なら実行を止める。分岐の終わりに置ける |
| `to-result` | （設定なし）行をそのまま次へ送り、[ワークフロー](workflows.ja.md)に渡す。次のパイプラインアクションが `from-result` で読む（Hop の Copy rows to result）。値はテキストとして渡す。分岐の終わりに置ける |
| `from-result` | `columns = ["code", "qty"]`（省略すると渡された列）: 前のパイプラインが `to-result` で渡した行を読む入力（Hop の Get rows from result）。その行にない列は NULL。値はテキスト（必要なら `cast` を追加）。単独で実行すると行は 0 件 |
| `detect-empty` | なし: 入力に行がなければ NULL の行を 1 行送り、あれば何も送らない |
| `file-list` | `folder`。`pattern`（`*` と `?`。既定 `*`）、`subfolders`（false）、`types`（`files`、`folders`、`all`。既定 `files`）、`fail-if-none`（false）、`content`（false）、`exclude-regex`（名前全体が正規表現に一致する項目を除外。一致したフォルダー内も探索）、`regex`（`pattern` の代わりに、ファイル名全体に一致させる正規表現。例: `"main-[0-9]+-.*\\.hwf"`）: 一致したものを 1 件 1 行で、並べ替えて送る。列は `filename`（フルパス）、`short_filename`、`path`、`type`（`file` か `folder`）、`size`、`lastmodifiedtime`（UTC）、`extension`。`content = true` で各ファイルの文字列（UTF-8。1 ファイルずつ読む）を `content` 列に加える。`hop-columns = true` で Apache Hop の Get File Names の全列を同じ順にし、`exists`、`ishidden`（名前がドットで始まる）、`isreadable`、`iswriteable`、`uri`、`rooturi` を加える（入力） |
| `properties-input` | `file`。`required`（true。`false` ならファイルがないとき行なし）: Java の `.properties` ファイルの 1 項目を 1 行とし、`key` と `value` を送る（コメント、`=`・`:`・空白の区切り、継続行、`\uXXXX` は Java と同じに読む。同じキーが 2 回あれば後の値）（入力） |
| `kafka-input` | `servers`（`"host:9092"`。カンマ区切り）、`topic`。`from`（`"earliest"`（既定）または `"latest"`）、`idle-ms`（新しいレコードが来ないままこの時間が過ぎたら終わる。既定 5000）、`max-ms`、`max-rows`。トピックの全パーティションのレコードを読む。列は `key`、`message`（テキスト）、`topic`、`partition`、`offset`、`timestamp`（ミリ秒）。コンシューマーグループはなく、毎回最初（または最新）のレコードから読み、何もコミットしない。平文の接続のみ（TLS / SASL は未対応） |
| `kafka-output` | `servers`、`topic`（または行ごとのトピックを表す列 `topic-column`）、`message`（レコードの値として送る列）、`key`（任意。同じキーのレコードは同じパーティションへ）。行ごとにレコードを送り（1,000 件ずつまとめて）、行はそのまま次へ渡す。レコードは実行の最後ではなく、行が流れるたびに送られる。ブランチの終点にできる |
| `csv-output` | `file`。`encoding`（UTF-8）、`delimiter`（`,`）。`header-when-empty = true`（`hop-compat` と併用）は行がなくても見出しを書く。`file-column = "列名"` はその列の値ごとに 1 ファイルを書く（`file` に `{value}` を含める。その列は出力しない。実行が成功したときに全ファイルがそろう。最大 500） |
| `excel-output` | `file`（`.xlsx`） |
| `json-block-output` | `file`、`fields` と `key`（`json-block` と同じ）、`size`、`create-empty`（行がないときに空のファイルを作る）。Hop の JSON Output と同じようにブロックをファイルに書く。`size` があると `name_0.json`、`name_1.json` のように番号を付け、なければ `file` に書く |
| `json-output` | `file`。`format`（既定 `lines`、または `array`）。数値は正確な桁で、日付は ISO 形式の文字列で書く |
| `xml-output` | `file`、`template`: 書き出す XML 文書。値の入る所（テキストや属性）に `{列名}` を書き、繰り返す要素に `hoppin:each` を付ける。`"row"` は 1 行ごとに 1 要素、列名（`"customer"` や `"region, customer"`）は値が同じ行の並びごとに 1 要素（先にその列で並べ替えておく）。繰り返す要素は最上位要素からの 1 本の経路上に置く。それ以外の要素は親の中に 1 回、最初の行の値で書く。`<hoppin:xml column="extra"/>` は列に入った XML をそのまま書く（`strip="true"` で外側の要素を外す）。`{{`・`}}` は波かっこそのもの。NULL の `{列名}` は属性を省き、要素は空（`<qty/>`）で書く。`empty-elements = false` なら要素も省く。`compact = true` で改行なし。行は届いた順に書く。下の例を参照 |
| `parquet-output` | `file`。`compression`（既定 `snappy`、`zstd`、`none`）。`rows-per-file` はその行数ごとに新しいファイルにする（`file` の `{split}` が `0001`、`0002`… になる。最大 500 ファイル）。列の型は行の型から決まる: `decimal(p,s)` → `DECIMAL(p,s)`、整数 → `INT64`、日付 → `DATE`、タイムスタンプ → タイムゾーンなしのマイクロ秒、テキスト → UTF-8 文字列。型は `cast` ステップで指定する。列の小数桁を超える値はエラーにし、丸めない。100 万行で約 1.2 秒（37 MB の CSV が 7 MB） |
| `fixed-width-output` | `file`。`fields` は入力と同じ、`encoding`、`line-ending`（既定 `crlf`、`lf`、`none`）。項目より長い値や、その文字コードで書けない文字はエラーで、切り捨てない |
| `ltsv-output` | `file`。`encoding`。ラベルに `:` は使えず、ラベルと値にタブ・改行は入れられない |
| `dbf-output` | `file`(dBASE III)。`encoding` を省くと ASCII 以外は書けない。`shift_jis` はファイルに記録されるが、`utf-8` は読む側で指定が必要。列名は 10 バイト、文字列は 254 バイト、数値は 20 文字まで。切り捨てはせず、入らない値があれば実行を止める |
| `ods-output` | `file`(`.ods`。LibreOffice などの表計算ソフト)。`sheet`(既定は `Sheet1`)。1 行目は列名。数値・日付・真偽値は型を保ち、15 桁を超える数値は文字列で書く |
| `avro-output` | `file`。`compression`（既定 `null`、`deflate`、`snappy`、`zstd`）。列名は英数字と `_` のみ（日本語名などは `rename` ステップで変える） |
| `arrow-output` | `file`、`compression`（`none` が既定、`lz4`、`zstd`）。`parquet-output` と同じ型の Arrow IPC ファイル（Feather バージョン 2） |
| `firebird-output` | `url`。`table`(既存の表。列は名前で対応させる)。追加のみ。実行が成功してから 1 トランザクションで書くので、全行が入るか 1 行も入らないかのどちらか。列より多い小数桁や、秒の下 4 桁より細かい時刻は丸めずにエラー |
| `cassandra-output` | `url`。`table`(既存の表。列は名前で対応させる)。実行が成功してから `INSERT` で書く。同じ主キーの行は置き換わり、空の値は null になる。トランザクションはないので、途中で失敗したら書けた行数を表示する(再実行すれば同じ行を書き直す)。counter と tuple は書けない |
| `dynamodb-output` | `url`。`table`(既存の表。行にはキーの列が必要)。実行が成功してから書く。同じキーの項目は丸ごと置き換わる。数値の列は数値(38 桁まで)、`boolean` は BOOL、ほかは文字列(JSON の文字列も文字列のまま)で書き、空の値は省く。トランザクションはないので、途中で失敗したら書けた行数を表示する(再実行すれば書き直す) |
| `clickhouse-output` | `url`。`table`（既存の表。列は名前で対応させる）。追加のみ。行は一時ファイルにためて、実行が成功してから 1 回のリクエストで送るので、失敗した実行は何も送らない。ClickHouse にはトランザクションがないため、そのリクエスト自体が途中で失敗した場合は表を確認する。値は列の型に合わせて先に変換し、ClickHouse が切り捨てや変更をする値（小数桁の超過、範囲外の日付、`Nullable` でない列の欠損）はエラーにする |
| `elasticsearch-output` | `url` は入力と同じ。`index`（存在している必要があります）、`id-column`（既定は、行に `_id` があればそれ）。ID があれば文書を置き換えるので、再実行しても重複しません。行は一時ファイルに保持し、実行の成功後に送ります。トランザクションはないため、拒否された文書があれば、登録済みの件数を示して止まります |
| `db-output` | `url`、`table`。`truncate`（`true`: 先にテーブルの行を削除）。`mode`（既定 `insert`、`insert-new`、`upsert`、`update`、`delete`）と `keys`（省略時はテーブルの主キー）、任意で `update`。`replace-by`（[Snowflake のみ](snowflake.ja.md#届いた値の行を置き換えるreplace-by)）。`sum-columns`（[ステージング合計の検証](generic-reliability.ja.md#db出力のステージング検証)） |
| `db-sync` | `url`、`table`。`keys`（既定はテーブルの主キー）、`update`（更新で上書きする列。既定はキー以外すべて）、`flag`（既定 `flag`）、`insert-when`（`new`）、`update-when`（`changed`）、`delete-when`（`deleted`）: `diff` の結果をテーブルに反映する。new の行は追加（既にあるキーはそのまま）、changed の行は更新、deleted の行は削除し、それ以外の行は書かない。フラグの列は書き込まない。操作ごとに別のトランザクションで、すべて準備してからコミットする。同じ入力でもう一度実行しても何も変わらない |

**LDAP、MongoDB、JavaScript。** 配布バイナリ、Docker イメージ、Python の wheel にはこれらのステップが入っている。`cargo install` では `--features ldap,mongodb,javascript` を付けないと入らない。

**`javascript`。** スクリプトは `calc` より遅い。100 万行で 2 列を計算すると、CSV の読み書きを含めてスクリプトは約 1.2 秒、`calc` の式は約 0.4 秒だった（1 台での測定、2027-01）。`script` は行ごとに、`start` は最初の行の前に一度だけ実行する。スクリプトに現れる列は変数になる。`outputs` は変数から取り出す列を並べる: `{ variable = "r", column = "name", type = "string", replace = false }`（`string`、`integer`、`number`、`boolean`、`date`、`timestamp`。`column` を省くと変数名になる）。`replace(テキスト, 正規表現, 置換, …)` と `truncDate(日付, レベル)` は Hop と同じように使える。スクリプトはファイルの読み書きもネットワークも使えない。メモリは 256 MB まで、1 行あたり 10 秒までである。上限はスクリプトの処理の合間に確認するため、数十億要素の `join` のような巨大な 1 回の呼び出しでは、止まる前に超えることがある。`time-limit`（秒、指定しなければ無効）を付けると、全行あわせてその時間を超えたときも実行を止める。`hop-columns = true`（`hop import` が付ける）では、列を Hop と同じくオブジェクトとしてスクリプトに渡す。`0` や空文字でも真になり、`typeof` は `object` になり、素の値とは `===` にならず、日付の列は他の日付より前とも後とも判定されない。エンジンは Hop の Rhino ではなく、QuickJS の動作に合わせた quickjs-oxide で、`with` 文があると実行が止まる。`**` の結果は、最後の 1 桁が `Math.pow` や Hop と違うことがある。Java のクラスと Hop 独自の関数は使えない。

すべてのステップに `name`（重複不可）があり、`note` も書ける。入力の列は `cast` で変換するまで文字列。

**XML 出力。** 注文を顧客ごとにまとめ、1 行ごとに `<order>` を書く例:

```toml
[[steps]]
name = "orders xml"
type = "xml-output"
file = "orders.xml"
template = '''
<orders>
  <customer hoppin:each="customer" name="{customer}">
    <order hoppin:each="row" id="{id}">
      <total>{total}</total>
    </order>
  </customer>
</orders>
'''
```

**複数ファイルを 1 つの入力に。** `csv-input`・`excel-input`・`json-input`・`parquet-input`・`xml-input` はファイル名に `*` と `?` を書ける。`file = "data/売上_*.csv"` は、フォルダー内の一致するファイルをすべて名前順に続けて読む。ファイルの列は同じ名前・同じ順序である必要がある。あるファイルでは整数、別のファイルでは小数として読んだ列は小数に、ほかの違いは文字列にそろえる。空のファイル（0 バイトで列がないもの）は行がないものとして読み飛ばす。一致するファイルがなければ実行を止める（ローカルのファイルのみ。フォルダー部分はそのまま使う）。

**ホスト(汎用機)のファイル。** `encoding` に IBM の EBCDIC コードページを指定します。`ibm037`、`ibm1047`、日本語は `ibm930`(カナ)と `ibm939`(英小文字)で、シフトコードの間は 2 バイト文字になります。EBCDIC のファイルは `records = "fixed"` で読みます(EBCDIC では指定がなくてもこれになります)。変換せずにバイナリで転送してください。項目には `type` も指定できます。`packed`(パック 10 進、`COMP-3`)、`zoned`(ゾーン 10 進、最後のバイトに符号)、`binary`(`COMP`、ビッグエンディアン、1〜16 バイト。符号なしは `signed = false`)、`dbcs`(シフトコードのない 2 バイト文字、`PIC G` / `N`)です。`scale = 2` で小数点以下 2 桁(PICTURE の `V`)になります。桁はすべて保たれ、数値や文字として読めないバイトがあれば実行は止まります。ほかの文字コードでも `packed` と `binary` の項目には `records = "fixed"` が必要です。

```toml
encoding = "ibm939"
fields = [
  { name = "名前", width = 20 },
  { name = "金額", width = 6, type = "packed", scale = 2 },
]
```

未対応: EBCDIC の書き出し、可変長レコード(RDW)、他社の漢字コード(JEF、KEIS、JIPS)。

**Amazon S3 のファイル。** ファイルを扱うステップ（`csv-*`、`excel-*`、`json-*`、`parquet-*`、`fixed-width-*`、`dbf-input`、`avro-*`、`access-input`、`arrow-*`、`regex-input`、`sas-input`、`spss-input`、`stata-input`、`geojson-input`、`geopackage-input`、`ltsv-*`、`dbf-output`、`ods-output`、zip にまとめた `shapefile-input`）はすべて `file = "s3://bucket/folder/file.csv"` を受け付ける。入力は実行前に一時フォルダーへダウンロードする。出力はそこに書き、実行のすべての出力がコミットされてからアップロードするので、失敗した実行は既存のオブジェクトを変えない。認証情報は AWS CLI と同じ環境変数から読む: `AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、`AWS_SESSION_TOKEN`、`AWS_REGION`（または `AWS_DEFAULT_REGION`）。MinIO など S3 互換のストレージは `AWS_ENDPOINT_URL` も設定する（パス形式。`http://` も可）。16 MB を超えるファイルは分割してアップロードする。一時コピーは実行後に削除する。

**Azure Blob Storage と Google Cloud Storage。** 同じステップで `file = "az://container/folder/file.csv"`、`file = "gs://bucket/folder/file.csv"` と書け、S3 と同じように動く。Azure は `AZURE_STORAGE_ACCOUNT` と `AZURE_STORAGE_KEY`（または `AZURE_STORAGE_SAS_TOKEN`、サービスプリンシパルの `AZURE_STORAGE_CLIENT_ID`・`AZURE_STORAGE_CLIENT_SECRET`・`AZURE_STORAGE_TENANT_ID`）を読み、`AZURE_STORAGE_ENDPOINT` で Azurite を指せる。Google Cloud は `GOOGLE_APPLICATION_CREDENTIALS`（サービスアカウントのキーファイル）を読む。

**SFTP サーバーのファイル。** 同じステップで `file = "sftp://user@host/data/売上.csv"` と書ける（ポートはホストの後に `:2222`。`sftp://user@host/~/in/売上.csv` はホームフォルダーからの相対パス）。ダウンロードとアップロードは S3 と同じ流れで、アップロードは同じフォルダーの一時ファイル名に書いてから名前を変えて置き換え、ないフォルダーは作る。サーバーのホスト鍵は `~/.ssh/known_hosts`（または `HOPPIN_SFTP_KNOWN_HOSTS` のファイル）に登録されている必要がある。未登録の鍵は実行を止め、フィンガープリントと登録用の `ssh-keyscan` の行を表示する（確認してから登録する）。鍵が変わっていれば必ず止める。サインイン: URL のパスワード（`sftp://user:pass@host/...`。`@` は `%40`）か `HOPPIN_SFTP_PASSWORD`、なければ `HOPPIN_SFTP_KEY` の秘密鍵（パスフレーズは `HOPPIN_SFTP_KEY_PASSPHRASE`）、なければ `~/.ssh/id_ed25519`・`id_ecdsa`・`id_rsa`。メッセージにパスワードは表示しない。

**Parquet の一部だけを読む。** `parquet-input` は `range = { column = "sales_date", from = "2026-12-01", to = "2027-01-01" }` を指定できる。`from` <= 値 < `to` の行だけを読み、統計情報から該当がないと分かる Row Group はデコードせずに飛ばす。`from`・`to` は片方だけでもよい。列は整数か日付の型で、`columns` を指定する場合はその中に含める。NULL は範囲に入らない。行番号はファイル内の番号のまま。パラメーターも使える（`from = "${FROM}"`）。ファイルがその列で並んでいるほど効果がある。

**Web 上のファイル。** `csv-input`・`excel-input`・`json-input`・`parquet-input`・`xml-input` は `file = "https://example.com/export/sales.csv"`（または `http://`）も読める。ファイルを丸ごと返す API やサイト向け。実行前に一時フォルダーへダウンロードする（S3 と同じ）。`headers` でリクエストヘッダーを付けられる。トークンはパラメーターか環境変数から渡すのが普通: `headers = { Authorization = "Bearer ${API_TOKEN}" }`。HTTP 429・5xx とタイムアウトは 3 回まで再試行する（`Retry-After` に従う）。メッセージの URL はクエリを省く（キーが入っていることが多いため）。ヘッダーは表示しない。Web アドレスは読み込み専用で、出力に `https://` を指定すると実行前に止まる（API へ行を送るには `http` ステップを使う）。ページ単位で行を返す JSON API には `rest-input` を使う。

**FTP サーバー上のファイル。** 同じステップで `file = "ftps://user@host/data/sales.csv"` や `ftp://` が使えます（`/~/` はホームフォルダーからのパス。ユーザー名がなければ匿名でログイン）。パスワードは `HOPPIN_FTP_PASSWORD` に入れます。`ftps://` はポート 21 で TLS を開始し（990 は最初から TLS）、証明書を検証します。社内認証局は `HOPPIN_FTP_CA`（PEM ファイル）で指定します。`ftp://` はパスワードもデータも暗号化されないため、警告を表示します。書き込みは一時ファイル名で送ってから名前を変えます。

**圧縮された入力ファイル。** 入力ステップは `.zip`、`.7z`、`.lzh`(`.lha`)、`.tar`(`.tar.gz` / `.tgz`、`.tar.bz2`、`.tar.xz`、`.tar.zst` も)、`.gz`、`.bz2`、`.xz`、`.zst` をそのまま読めます。複数のファイルが入ったアーカイブは読むファイルを指定します(`file = "data.zip!2026/sales.csv"`)。日本語・中国語のファイル名にも対応します。zip と 7z のパスワードは環境変数 `HOPPIN_ARCHIVE_PASSWORD` から取り、定義には書きません。リモートのアーカイブは中身が 1 ファイルである必要があり、圧縮ファイルに `expected-sha256` は使えません。


Hop の Field Splitter を `keep_split_field` 有効で取り込むと、`split` の `append = true` を使い、分割後の列を末尾に追加します。`append = true` には `keep = true` が必要です。

`http` に `require-body = true` を指定すると `body-column` が必須になり、実行時の値がNULLまたは空文字なら送信前に停止します。`fail-on-error = true` は通信エラーと非2xx応答をパイプラインの失敗にします。どちらも明示的に指定した場合に有効です。

## グラフ

```toml
[[hops]]
from = "東京"
to = "金額チェック"

[[hops]]
from = "大阪"            # 合流: 2 つの入力がフィルターに入る
to = "金額チェック"

[[hops]]
from = "金額チェック"
to = "通常"

[[hops]]
from = "金額チェック"
to = "マイナス"
when = "false"          # 条件に合わなかった行

[[hops]]
from = "金額チェック"
to = "エラー"
when = "error"          # ステップがリジェクトした行
```

- **複数の入力・出力。** 入ってくるホップのないステップは入力でなければならない。出力が流れの終点になる。行の行き先がないステップや、ループになるホップは、読み込みを始める前に報告する。
- **分岐。** 次のステップが複数あると、すべての行をそれぞれに送る（`send = "copy"`、既定）。ステップに `send = "distribute"` と書くと、行を順番に振り分ける。
- **合流。** 前のステップが複数あると、届いた順に行を受け取る。列は同じ名前・同じ順序でなければならない（違う場合は `select` / `rename` を追加する。エラーには両方の列一覧が出る）。
- **フィルターの経路。** `when = "false"` は条件に合わなかった行を受け取る（`when = "true"` は `when` なしと同じ）。
- **Switch。** `switch` ステップは各行を、その値について `cases` が示す 1 つの次のステップに送る（[ステップ](#ステップ) を参照）。合流は届いた順に行を受け取る。片方の入力を先にするには `append` ステップを使う。
- **エラー経路。** `when = "error"` はステップがリジェクトした行（数値でない値など）を、報告する代わりに受け取る。`error_step`、`error_column`、`error_reason` の 3 列が付く。ファイルやテーブルに書き出して後で確認できる。
- **スレッド。** ステップは並列に動き、上限付きのキューで行をまとめて渡すので、メモリは一定で、遅い出力はその前のステップを待たせる。分岐のない一続きのステップは 1 つのスレッドで動く。
- **出力の確定。** ファイルとデータベースの出力は確定前に準備し、その後順に確定する。確定の途中で失敗した場合は先の出力が残ることがあり、確定済みと分かる出力を結果に示す。ワークフローのアクションや外部リクエストも後続の失敗前に反映されることがある。再実行前に実行結果と出力先を確認する。

パイプラインが 1 本の流れでないとき、`hoppin run` はステップごとの入出力行数、false・エラー経路へ送った行数、リジェクト数を表示する。

## データベース

`db-input` と `db-output` は PostgreSQL（`postgres://user:password@host:5432/db`）、MySQL（`mysql://...`）、MariaDB（`mariadb://...`）、SQLite（`sqlite://path/to/file.db`）に対応する。パスワードはファイルに書かず、環境変数から値を取るパラメーターにする。

```toml
[parameters]
DWH_URL = "postgres://etl:${DWH_PASSWORD}@db.example.com:5432/dwh"

[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "public.sales"
truncate = true
```

`db-output` は既存のテーブルに 1 つのトランザクションで行を追加する（全行入るか、何も入らないか）。`truncate = true` では同じトランザクションで古い行を削除するので、失敗してもテーブルは元のまま。文字列の値は列の型に変換する（`12,000`、`▲300`、`令和8年11月4日`）。型に合わない値があれば、行と列を示して止まり、ロールバックする。行はトランザクション内でテーブルへ直接ロードする（PostgreSQL は `COPY`）。`truncate = true` のときは先にステージテーブルへ入れ、古い行の削除と新しい行のコピーを短時間で行う。取り込みは `hoppin_load_history` に記録する。列は名前で対応付け、大文字小文字だけが違う場合はヒントを出す。

#### 同時に実行する取り込み

同じテーブルの行を入れ替える取り込み（`truncate`、`mode`、`hoppin replace` や `db load` の期間指定の入れ替え）は順番に実行する。同時に 2 つ始めても、残るのはどちらか一方の結果で、両方が重なることはない。追加だけの取り込みは互いを待たない。PostgreSQL、MySQL / MariaDB、SQL Server では Hoppin だけが使うロックを取るので、読み取りや他のプログラムは待たされない。Oracle はコミットまでテーブルへの書き込みをロックする（読み取りはできる）。SQLite はもともと書き込みが順番になる。1 つのテーブルに `db-output` を 2 つ持つパイプラインや `run-each` を持つパイプラインは、自分自身を待たないようにロックを取らない。

実行が強制終了されても（マシンが止まっても）、出力ファイルとテーブルは元のままか、書き終わった状態のどちらかになる。もう一度実行すればよい。書きかけのファイルが出力先の隣に `.NAME.hoppin-….tmp` という名前で残ることがある。実行中でなければ削除してよい。

テーブルに既にあるかもしれない行は、キー列で対応付ける。

```toml
[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "sales"
mode = "upsert"          # キーがある行は更新、ない行は追加
keys = ["伝票番号"]
update = ["金額"]        # 任意: 上書きする列（既定はキー以外の全列）
```

`mode = "update"` は更新だけを行い、テーブルにないキーの行があれば何も変更せずに止まる。`mode = "delete"` は入力にあるキーの行を削除する。行はいったんステージテーブルに入れ、1 つのトランザクションでテーブルを変更する。入力に同じキーが 2 回以上あれば止まる（先に `unique` などで重複を除く）。キーは `=` で比較するので、キーが空の行はどの行にも一致しない（Apache Hop と同じ）。ユニークインデックスは不要。`keys` を省略するとテーブルの主キーを使う（主キーのないテーブルでは直し方を示して止まる）。`mode = "insert-new"` はテーブルにまだないキーの行だけを追加し、既存の行はそのまま残す（MySQL の `INSERT IGNORE` と同じ）。

### 増分ロード

```toml
[[steps]]
name = "注文"
type = "db-input"
url = "${SHOP_URL}"
table = "orders"
incremental = "更新日時"   # 前回より後の値の行だけを読む

[[steps]]
name = "注文コピー"
type = "db-output"
url = "${DWH_URL}"
table = "orders"
mode = "upsert"
keys = ["注文番号"]
```

初回は全行を読む。実行が成功するたびに、最後に読んだ行（その列の値と主キー）を定義ファイルの隣の状態ファイル（`注文同期.hoppin.toml` → `注文同期.hoppin.state.json`）に保存する。次回はその行より後の行だけを読む:

```sql
WHERE 更新日時 > '2026-12-02 09:30:00'
   OR (更新日時 = '2026-12-02 09:30:00' AND 注文番号 > 1042)
```

このため、実行の後に最後の行と同じ時刻で書かれた行も読まれる。チェックポイントはすべての出力がコミットされてから保存するので、失敗した実行の後は同じ行をもう一度読む。`hoppin run --full` は全行を読み、新しいチェックポイントを保存する。`mode = "upsert"` と組み合わせると、変更された行は古い行を置き換え、再実行しても問題が起きない。

| キー | 意味 |
| --- | --- |
| `incremental-key` | 同じ値の行を区別する列（`"id"` や `["店舗", "伝票番号"]`）。省略時は `table` の主キー。`query` には主キーがないので指定する。キーがないと、より後の値の行だけを読むため、最後の行と同じ値で後から追加された行は読まれない（そのときは毎回警告を表示する）。キーは一意にする。最後に読んだ行と値もキーも同じ行が複数あると警告する。 |
| `lookback` | 毎回、最後の値よりこの分だけ前からの行を読み直す。日時・日付の列は `"30m"`、`"2h"`、`"3d"`（s、m、h、d）、数値の列は数値。古い時刻で遅れて書かれる行（長いトランザクションや遅れた時計）のため。同じ行を 2 回読むので、`db-output` は `mode = "upsert"` か `"insert-new"` にする（そうでなければ止まる）。 |
| `incremental-nulls` | 列が空（NULL）の行は初回だけ読む（`"first-run"`、既定）。`"every-run"` は毎回読む（`lookback` と同じく upsert の出力が必要）。 |

`lookback` がないと、前回の実行より前の時刻を持つ行（先に始まり後でコミットされたトランザクションなど）は読まれない。コミット時にデータベースが設定する更新日時を使うか、最も長いトランザクションより少し長い `lookback` を指定する。

`real`（PostgreSQL）や `float`（MySQL、MariaDB）の列は、読んだときの文字列と同じ形で比較するので、最後の行を読み直さない。この比較ではインデックスを使えない。

文字列の値（文字列の `incremental` 列や文字列のキー）は両側ともバイナリ順で比べる。Hoppin は最後の行をコードポイント順で選び、条件では列の照合順序に関係なくデータベースにも同じ順で比べさせる（大文字小文字・アクセント・全角半角・かなを区別しない照合順序のままだと、行を二重に読んだり取りこぼしたりする）。SQL Server は UTF-16 のコード単位の順で比べるので、Hoppin もそれに合わせる。バイナリ比較では列のインデックスを使えないが、増分の列が日時や数値なら、最後の行と同じ値の行にだけ使われる。キーが分からず `lookback` もないときは、直し方を示す警告を表示する。状態ファイルが壊れていれば、実行はそう伝えて止まる。`hoppin run --full` は全行を読み、壊れたファイルを `.json.broken` として残す。

### 複数の出力

出力は実行の最後に順にコミットする。最初の出力がコミットする前に、すべてのデータベース出力が行のロードとチェック（テーブルがない、キーの重複、型に合わない値）を終えるので、これらの失敗では何も書かれずに止まる。順次確定の途中で失敗すると、先の出力が書かれ、後の出力が書かれない場合がある。エラーには書かれた出力が表示され、チェックポイントは保存されないので、次の実行で同じ行をもう一度読む。upsert の出力なら、これで元どおりになる（同じ SQLite ファイルへの出力は順に待つ。SQLite は同時に 1 つしか書き込めないため）。

## 条件式

```text
金額 >= 0
区分 in ('通常', '返品') and 備考 is null
not (`売上 日` < '2026-11-01') or 区分 starts with '返'
```

`=`、`!=`（`<>`）、`<`、`<=`、`>`、`>=`、`is null`、`is not null`、`in (...)`、`contains`、`starts with`、`ends with`、`and`、`or`、`not`、かっこ。空白を含む列名はバッククォートで囲む。数値は正確な小数として比較し、データ中の業務表記（`12,000`、`▲300`、`(500)`）も数値として扱う。それ以外は文字列として比較する。片方が日付・日時・真偽値のときは、もう片方もその型として読む（`2026/1/5` などの文字列、`true`/`false`・`Y`/`N`・`yes`/`no`・`1`/`0`）。日付は書き方ではなく時刻の前後で比較され、そう読めない値の行はリジェクトする。空の値（NULL）との比較は偽。数値が必要な比較で値が数値でない行は、黙って除外せずリジェクトして報告する。

## 計算式

`calc` の列と `filter` の条件は同じ書き方を使う。

```text
数量 * 単価
round(金額 * 1.1)                          -- 四捨五入
trim(姓) || ' ' || trim(名)
case when 金額 < 0 then '返品' when 金額 = 0 then '無償' else '売上' end
coalesce(備考, 'なし')
format_date(売上日, 'yyyyMM')
add_months(first_day(売上日), 1)
regex_replace(電話, '[^0-9]', '')
```

Hop の取り込みでは、下の関数と動きが違う箇所に Hop に合わせた関数を使う: `hop_divide(a, b)`（整数どうしは小数を切り捨てる）、`hop_round(x[, 桁])`（Calculator の ROUND。.5 は正の側へ。`-2.5` は `-2`）、`hop_to_integer(x)`（浮動小数点は四捨五入、小数は切り捨て）、`hop_to_string(x, 書式)`（日付は Java 風の書式、数値は `#,##0.00` のような書式で）、`hop_to_date(s, 書式)` と `hop_to_datetime(s, 書式)`（Java と同じく `2026/1/5` を `yyyy/MM/dd` で読める）、`hop_init_cap(s)`（空白・`,`・`-`・`:`・`;`・`_` の後だけ大文字にする）、`hop_working_diff(a, b)`（Calculator の営業日数）。

Hop の String Operations を取り込むと、XML 1.0 のエスケープに `hop_escape_xml10(s)`、CDATA の囲みには `hop_xml_cdata(s)` を使う。Hop と同じく、CDATA 内の `]]>` はそのまま残り、空の値は空のままになる。それ以外のエスケープ方式はまだ取り込めない。

演算子: `+`、`-`、`*`、`/`、`%`、`||`（文字列の連結。空の値は何もないものとして連結）、比較と `and` / `or` / `not`（[条件式](#条件式)と同じ）、`case when ... then ... else ... end`。名前の間の演算子は前後に空白を入れる（`数量/箱` は 1 つの列名、`数量 / 箱` は割り算）。計算は浮動小数点ではなく正確な小数で行う（Snowflake の `NUMBER` と同じく最大 38 桁）。それを超える結果は黙って丸めず、行をリジェクトする。丸めの関数、`floor`、`ceil`、`abs`、`to_number`、`to_text`、指数を式に整数で書いた `power` も 38 桁を扱う。その他の関数が読めるのは 28 桁まで。`/` は小数点以下 10 桁まで残し、0.1 未満の結果は桁が失われないようにさらに増やす（`1 / 3000000` も途中で切れない）。28 桁でも表せないほど小さい商や平均は、0 にせずエラーにする。業務表記（`1,234`、`▲500`）の文字列の列も数値として扱う。空の値を含む計算の結果は空。値が使えない行（数値や日付が必要な所に文字列、ゼロ除算）は黙って変えず、列名つきでリジェクトして報告する。

| 種類 | 関数 |
|---|---|
| 空の値 | `coalesce(a, b, ...)`（`nvl`、`if_null` も可）、`null_if(a, b)`、`if(条件, a, b)`、`if_error(a, b)`（`a` がその行で失敗したら `b`） |
| 文字列 | `trim`、`ltrim`、`rtrim`（全角空白も除く）、`upper`、`lower`、`initcap`、`length`、`left(s, n)`、`right(s, n)`、`substr(s, 開始[, 長さ])`（1 始まり、文字単位）、`replace(s, 検索, 置換)`、`regex_replace(s, パターン, 置換[, そのまま])`（グループは `$1`。4 番目に `true` を渡すと置換文字列をそのまま使う）、`regex_match(s, パターン)`、`regex_extract(s, パターン[, グループ])`、`pad_left(s, n[, 文字])`、`pad_right`、`concat(...)`、`csv_line(区切り, 囲み文字, 値...)`（区切り・囲み文字・改行を含む値だけ囲み、囲み文字は二重にする。CSV の 1 行）、`only_digits`、`remove_digits`、`split_part(s, 区切り, n)`、`json_value(json, パス)`（JSON の文字列から値を 1 つ取り出す: `$.data.items[0].name`。オブジェクトと配列は JSON の文字列、ないパスは空）、`normalize_width`（全角英数を半角、半角カナを全角に）、`md5(...)`・`sha1`・`sha256`・`sha384`・`sha512`（値を順につないだものの 16 進ダイジェスト。NULL は空として扱い、すべて NULL なら NULL）、`crc32(...)`・`adler32(...)`（数値）、`uuid()`（ランダムな UUID、バージョン 4）、`fake(種類)`（作り物の値: `first_name`、`last_name`、`full_name`、`username`、`author`、`title`、`genre`、`publisher`、`company`、`industry`、`phone_number`、`digit`、`number`、`number:下限:上限`、`md5`）、`random_text()`（0-9 と a-v のランダムな 26 文字）、`vector_text(s)`（`[1, 2.5]` のようなベクトルを `[1.0,2.5]` と書く）、`hex_bytes(s)`（16 進の文字列をバイトごとの 10 進数にして `-` でつなぐ: `e3b0` → `227-176`）、`base64_encode(s)`（UTF-8 のバイト列、`=` で埋める）、`base64_decode(s)`（標準形・URL 用、`=` の有無を問わない。結果は UTF-8 の文字列であること） |
| 数値 | `round(x[, 桁])`（四捨五入。負の桁で十の位・百の位…に丸める）、`round_half_even(x[, 桁])`（銀行丸め）、`round_up(x[, 桁])`（切り上げ。0 から遠ざける）、`round_down(x[, 桁])`（切り捨て。0 に近づける）、`floor`、`ceil`、`abs`、`mod(a, b)`、`power(a, b)`（べき乗。`b` が式に書いた 0〜64 の整数なら正確: `power(1.1, 2)` は `1.21`。それ以外は浮動小数点）、`random()`（0 以上 1 未満の乱数。行ごとに変わる）、`random_int()`（ランダムな整数） |
| 日付 | `today()`、`now()`（式を評価した時点、ローカル時刻）、`run_started()`（実行開始時にステップを準備した時点。全行で同じ）、`make_date(年, 月, 日)`、`year`、`month`、`day`、`quarter`、`day_of_week`（月曜 = 1 … 日曜 = 7）、`day_of_year`、`week_of_year`（ISO 週番号）、`hour`、`minute`、`second`、`add_days(d, n)`、`add_months(d, n)`（31 日は月末日に合わせる）、`add_hours`、`add_minutes`、`add_seconds`、`days_between(開始, 終了)`、`workdays_between(開始, 終了)`（月〜金の日数。両端を含み、終了が前なら負）、`first_day`、`last_day` |
| 変換 | `to_date(s[, パターン])`、`to_timestamp(s[, パターン])`（パターン省略時は入力ファイルと同じ日付表記を読む: `2026/11/4`、`20261104`、`令和8年11月4日` など）、`format_date(d, パターン)`、`to_text(x[, 小数桁数])`（桁数を指定すると数値をちょうどその桁数で書く: `to_text(60, 1)` は `60.0`）、`to_number`（業務表記と、`1.5E+05` のような指数表記を読む）、`to_integer`（小数はリジェクト）、`to_boolean`（true/false、Y/N、1/0）、`to_float`（浮動小数点数） |

Hop から取り込んだ String Cut は `hop_string_cut(s, 開始, 終了)` を使う。位置は Hop と同じく 0 始まりの UTF-16 単位で、負の位置も扱う。サロゲートペアの途中で切る場合は、片方だけのサロゲートを Hoppin の文字列で表せないため、その行をリジェクトする。

`iso_week_year(日付)` は ISO 週の年を返す。`date_to_jde_julian(日付)` は 1900 年以降の日付を JD Edwards の CYYDDD に変換し、`jde_julian_to_date(整数)` は日付に戻す。年内の日数が不正な値はリジェクトする。Hoppin の日付は 65535 年までで、Hop はより広い範囲を扱う場合がある。ISO 週年は先発グレゴリオ暦で計算し、Hop の歴史的な暦やタイムゾーンとの差がありうる。Hop の Calculator では、ISO 週年と日付から JDE への変換は出力型 Integer、JDE から日付への変換は Date の場合に取り込み、それ以外の出力型は取り込みを止める。

日付パターン: `yyyy`、`yy`、`MM`、`M`、`dd`、`d`、`HH`、`mm`、`ss`、`SSS`。それ以外の文字（`/`、`-`、`年`）はそのまま。英字はシングルクォートで囲む（`'T'`）。正規表現と日付パターンは引用符で囲んだ文字列で書き、実行前に検査する。

`calc` の列の型は式から決まる。整数の列で `数量 * 2` なら整数、`数量 * 単価` は小数、`format_date(...)` は文字列、`coalesce(数量, '0')` は整数（`'0'` を数値として読む）。

## SQL

`sql` ステップは、行を `SELECT` で変換します。

```toml
[[steps]]
name = "支店別"
type = "sql"
sql = """
SELECT m.地域, SUM(s.金額) AS 合計, COUNT(*) AS 件数
FROM 売上 AS s
JOIN 店舗 AS m ON m.支店 = s.支店
GROUP BY m.地域
ORDER BY 合計 DESC"""
with = "店舗"
```

前のステップの行は、そのステップ名の表になります。`input` という名前でも参照できます。`with` には 2 つ目のステップを指定します。その行も、ステップ名の表になります。このステップから `sql` ステップへの hop も必要です。3 つ以上の表を使うときは、`sql` ステップを複数つなぐか、`join` を使います。空白や記号を含む名前は二重引用符（`"売上 2026"`）、文字列は一重引用符（`'東京'`）で囲みます。

使えるもの：`WHERE`、`GROUP BY`、`HAVING`、`ORDER BY`、`LIMIT`、`DISTINCT`、結合、副問い合わせ、`WITH`、`UNION`、`INTERSECT`、`EXCEPT`、`CASE`、`CAST`、`TRY_CAST`（変換できない値は NULL）、`LIKE`（大文字と小文字を区別）、`ILIKE`。集計は `count`、`sum`、`avg`、`min`、`max`、`group_concat`（`string_agg`、`listagg` も可）で、`DISTINCT` と `FILTER (WHERE ...)` を付けられます。`OVER (...)` を付けるウィンドウ関数は `row_number`、`rank`、`dense_rank`、`ntile`、`lag`、`lead`、`first_value`、`last_value`、`nth_value` と上記の集計です。[計算式](#計算式)の関数と、パイプラインの[関数](#関数)も呼び出せます。書けるのは `SELECT` 1 つだけです。このステップからデータベースを変更したり、ファイルを読んだりはできません。

多くのデータベースと違う点：

- 小数は誤差なく扱い、計算は `calc` と同じです。`0.1 + 0.2` は `0.3`、`7 / 2` は `3` ではなく `3.5` です。小数は 38 桁まで、読み込み、比較、並べ替え、グループ化、結合を誤差なく行います。計算、`sum`、`avg` は `calc` と同じ 38 桁までで、超える場合は丸めずにエラーにします。整数は 64 ビットです。小数の並びに対する、距離を指定した `RANGE` のウィンドウ枠は使えません。`ROWS` を使ってください。
- `||` で NULL をつなぐと、結果は NULL です（`calc` とは異なります）。`coalesce()` を使ってください。
- 数値と比較・計算する文字列は、`calc` と同じく数値として読みます。数値でなければ実行を止めます。`001` はコードとみなし、数値の 1 にはしません。
- `GROUP BY` にも集計にも入っていない列は、エラーです。値として使う副問い合わせが複数行を返したときも、エラーです。
- 変換や計算ができない値があると、実行を止めます。`error` の hop には流れません。
- `ORDER BY` がないとき、行の順序は決まっていません。
- 副問い合わせや `WITH` で作った `random()`、`uuid()` の値は、どこで読んでも同じです。その名前を 1 つの `SELECT` で 2 回使うことはできません。先に、かっこの中の問い合わせで計算してください。

クエリは、最後の行が届いてから実行します。1 つの表に対する単純なクエリ（列と計算、`CASE`、`LIKE`、`CAST`、`WHERE`、`GROUP BY`、`HAVING`、`ORDER BY`、`DISTINCT`、`LIMIT`。または 1 種類のウィンドウに対する `row_number`、`rank`、`dense_rank`、`lag`、`lead`、`sum`、`count`、`avg`、`min`、`max`。外側の `WHERE` での絞り込みも可）と、同じ値の列で 2 つの表を `JOIN` または `LEFT JOIN` するクエリ（`WHERE` に計算がないもの）は、Hoppin が直接実行します。結果は同じで、速くなります。このような結合で `ORDER BY` がない場合、行は 1 つ目の表の順に並び、同じ行への一致は 2 つ目の表の順に並びます。読む行は `memory`（既定 256 MB）まではメモリーに、超えた分は一時ファイルに置きます。列名や関数名の間違いは、`hoppin run --check` でクエリを実行せずに見つかります。クエリを Hoppin と SQLite のどちらが実行するか、SQLite の場合はその理由も表示します。グループごとの単純な合計だけなら、`group-by` のほうが速く処理できます。

## 関数

何度も使う計算は、1 か所に書けます。

```toml
[functions]
"税込(金額)" = "round(金額 * 1.1)"
"粗利率(売上, 原価)" = "if(売上 = 0, 0, round((売上 - 原価) / 売上, 3))"

[[steps]]
name = "計算"
type = "calc"
columns = { "税込額" = "税込(単価 * 数量)" }
```

パイプラインのすべての `calc`、`filter`、`repeat`（`when`）、`sql` ステップから呼び出せます。中身は[計算式](#計算式)です。使えるのは引数だけで、行の他の列は見えません。パイプラインの他の関数は、書いた順に関係なく呼び出せますが、自分自身は呼び出せません。`${NAME}` のパラメーターも使えます。組み込みの関数と同じ名前は付けられません。呼ぶたびに変わる値（`random()`、`uuid()`、`now()` など）を関数に渡した場合は、関数の中で何回使っても計算は 1 回です。`"diff(x)" = "x - x"` に `random()` を渡すと 0 になります。

関数を複数のパイプラインで共有するには、`[functions]` セクションだけを別のファイルに書き、そのファイルをどのセクションよりも前で指定します。パスは、パイプラインのフォルダーからの相対パスです。

```toml
function-files = ["../common/functions.toml"]
```

パイプラインとファイルの間で同じ関数を 2 回定義すると、エラーです。ファイルは実行のたびに読むので、変更すると、そのファイルを指定しているすべてのパイプラインに次の実行から反映されます。Web UI では、ステップを選んでいないときのパネルで、関数と関数ファイルを設定します。別のサーバーへ渡すバンドルに関数ファイルは入りません。コピーが必要なファイルは、バンドルを作るときに表示されます。

## 並べ替えと集計

```toml
[[steps]]
name = "支店別"
type = "group-by"
group = ["支店", "年月"]
aggregates = { "売上" = "sum(金額)", "件数" = "count()", "顧客数" = "count_distinct(顧客)", "品目" = "concat(品名, '、')" }
memory = "512MB"
```

集計関数: `sum(列)`、`avg(列)`、`min`、`max`、`count(列)`（列が空でない行数）、`count()`（全行数）、`count_distinct(列)`、`first(列)`、`last(列)`（最初・最後の空でない値）、`first_value(列)`、`last_value(列)`（空の値も含む）、`concat_distinct(列[, 区切り])`（重複を除き昇順）、`concat(列[, 区切り])`（省略時は `, `）、`median(列)`、`percentile(列, 90)`（Apache Hop と同じく隣り合う値の間を補間）、`percentile_nearest(列, 90)`（最近接順位法。グループ内の値のどれか）、`stddev(列)`（母標準偏差）、`stddev_sample(列)`（標本標準偏差。1 行だけのグループは空）。`sum` と `avg` は正確な 10 進数で計算し（`avg` は `/` と同じ丸め方。38 桁を超える合計はエラー）、数値でない値（`1,234` などの業務表記は数値扱い）がある行はリジェクトする。`min` と `max` は数値は値の順、日付は日付順、文字列は文字コード順で比べる。

Hop の `BigNumber` の平均は `avg_hop(列)` として取り込む。Hop と同じく、合計の有効桁数に丸める（偶数丸め）。Hop の `STD_DEV_SAMPLE` は `stddev_sample_hop(列)` として取り込む。値が1つの場合は浮動小数点の `NaN`、値がない場合は NULL を返す。通常の `stddev_sample` は値が1つの場合に NULL を返す。`round` は NaN を保持し、`to_text(value, places)` は `NaN` と書く。JSON 出力では非有限数を引き続き `null` として書く。

`sort` と `group-by` は `memory`（既定 `256MB`。`KB`・`MB`・`GB`）まで行をメモリに置く。超えた分は並べ替えた塊を一時ファイルに書いてから併合するので、メモリより大きい入力も扱える（その分ディスク I/O が増える）。一時ファイルはシステムの一時フォルダー（`TMPDIR` / `TEMP`）に作り、実行の終わりに（失敗したときも）削除する。

## 結合とルックアップ

```toml
[[steps]]
name = "商品照合"
type = "join"
left = "明細"
right = "商品マスター"
keys = ["商品コード"]
how = "left"

[[steps]]
name = "担当者名"
type = "lookup"
from = "担当者マスター"
keys = { "担当" = "社員番号" }
values = { "氏名" = "担当者名" }
defaults = { "担当者名" = "不明" }

[[hops]]
from = "明細"
to = "商品照合"

[[hops]]
from = "商品マスター"
to = "商品照合"
```

どちらのステップも、2 つの入力それぞれからのホップが要る（join は `left` と `right` から、lookup は `from` とメインのステップから）。

- **`join`** は左の各行を、キーが等しい右の全行と組にする。`inner` は組になった行だけ、`left` は相手のない左の行も、`right` は右の行も、`full` は両方を残す（ない側は空）。出力は左の列、続けて右の列。既にある名前の右の列には Apache Hop と同じく `_1` を付ける（`商品コード_1`）。行はキーの順に並べて出すので、入力に並べ替えステップは要らない。空のキー同士は Hop の Merge Join と同じく一致する。両入力は `memory`（既定 `256MB`、片側に半分ずつ）までメモリに置き、超えた分は一時ファイルに退避する。`how = "cross"` は `keys` を取らず、左の全行と右の全行をすべて組にする（直積。Hop の Join rows と同じ）。範囲などの結合条件は後ろに `filter` を置く。組は送り出すときに少しずつ作るので、出力全体をメモリに持つことはない。使うメモリは 1 つのキーの右の行（`memory` の半分まで。超えた分は一時ファイル）と 1 回分の出力だけで、出力行数には比例しない。10,000 行と 10,000 行のクロス結合は 1 億行を出すので、実行前に行数を確かめること。
- **`lookup`** は、キーが等しいルックアップ表の行から `values` の列をメインの各行に追加する。メインの行の順は保ち、一致しない行には `defaults`（なければ空）を入れる。同じキーが表に複数あるときは、Hop の Stream Lookup と同じく最後の行を使う（`keep = "first"` なら最初の行）。ルックアップ表はメモリに置く。表がそろう前に届いたメインの行は `memory` まではメモリで、超えた分は一時ファイルで待つ。
- **`db-lookup`** は、ルックアップ表がデータベースのテーブルまたはクエリ（`db-input` と同じ `url`・`table`・`query`）の `lookup`。行ごとに問い合わせず、実行の最初に 1 回だけ読む。同じキーが複数あるときは Hop の Database Lookup と同じく最初の行を使う（どれを使うかは `query` の `ORDER BY` で決める）。ステップ一覧では読み込みを `<ステップ名> (lookup table)` と表示する。
- キー列の型は両側で同じにする（違うときは `cast` ステップを追加。エラーでどの列か示す）。
- **デッドロックしない。** join と lookup は 2 つの入力を、片方ずつではなく届いた順に読む。そのため、同じステップ同士（またはそこから group-by などで作ったもの）を結合しても実行は止まらない。これは Apache Hop でよく知られた落とし穴。

## スレッドとメモリ

`hoppin run` は、効果がある処理を複数のスレッドで行う。スレッド数を変えても出力は同じ。

| 設定 | 意味 |
|---|---|
| `--threads N`、`HOPPIN_THREADS` | 1〜64。`1` は処理を分割せず、使うメモリが最も少ない。指定しなければ CPU の数（処理の種類ごとに上限がある）。CPU より多くしても速くなることはまれで、メモリは増える。 |
| `--memory SIZE`、`HOPPIN_MEMORY` | パイプラインの並べ替え・結合・集計（group by）・ルックアップ・追加・差分のステップが等分して使うメモリ（`memory` を指定したステップは除く）。ためる行の量の上限で、プログラム全体の上限ではない。`--step-memory` も指定すると小さいほうになる。 |
| `--step-memory SIZE`、`HOPPIN_STEP_MEMORY` | 並べ替え・結合・集計など行をためるステップが、一時ファイルを書き出すまでにメモリに持つ量。指定しなければ `256m`。ステップの `memory` が優先する。結合は左右に半分ずつ使う。`sql` ステップには効かない。 |

これとは別に、専用のスレッドを持つステップや読み込みもある。4 CPU・100 万行の実測では、文字 3 列の並べ替えは `--threads 1` で 1.5 秒・約 215 MB、4 で 0.8 秒・245 MB。結合は 1 スレッドで 2.8 秒、4 で 1.5 秒（約 210 MB）、`--step-memory 1g` で 1.1 秒（430 MB）。

## 配列を行に展開

JSON では、レコードの中にリストを持つことがよくある（注文の明細行、請求書の品目など）。Hoppin は各要素を 1 行にし、レコードのほかの列を繰り返す。

**JSON ファイルや API の応答**（`json-input`、`rest-input`）では、`explode` に配列の名前を書く:

```toml
[[steps]]
name = "注文"
type = "json-input"
file = "orders.json"
path = "data.orders"         # レコードの配列
explode = "lines"            # 各レコード内の配列
explode-index = "line_no"    # 任意: レコード内の位置 1, 2, ...
```

`{"id": 1, "customer": {"name": "山田"}, "lines": [{"sku": "A", "qty": 2}, {"sku": "B", "qty": 1}]}` は、列 `id`、`customer.name`、`line_no`、`lines.sku`、`lines.qty` を持つ 2 行になる。要素のキーは配列名の付いた列になり（入れ子のオブジェクトはさらにドットでつなぐ）、オブジェクトでない要素は配列と同じ名前の列に入る。配列が空・ないレコードは、要素の列が空の 1 行として残す（`explode-empty = "drop"` で除く）。ほかのレコードがリストなのに 1 つのオブジェクトだけのときは、1 要素として扱う。配列の中の配列は両方を書く: `explode = ["lines", "lines.serials"]`（`explode-index = ["line_no", "serial_no"]`）。どのレコードにもない配列名は、近いキーを示して実行を止める（`did you mean lines?`）。

**列の中の JSON**（CSV ファイル、データベース、API から読んだ JSON テキスト）には、`json-explode` ステップを使う:

```toml
[[steps]]
name = "明細"
type = "json-explode"
column = "明細JSON"
path = "items"                                   # 任意: JSON 内の配列の位置
fields = { sku = "sku", "品名" = "product.name" }  # 各要素から取り出す列
number = "行番号"
```

新しい列は文字列。型が必要なら `cast` ステップを加える。読めない JSON の行は理由付きで除外（reject）する。

## 検証

```toml
[[steps]]
name = "入力チェック"
type = "validate"
rules = [
  { column = "伝票番号", required = true, pattern = "S-\\d{4}" },
  { column = "金額", type = "decimal", min = "0", max = "10,000,000" },
  { column = "区分", allowed = ["通常", "返品"] },
  { column = "売上日", type = "date", min = "2026-01-01" },
  { column = "備考", max-length = 100 },
]
```

ルール: `required`（空でない）、`only-null`（NULL または空文字のみ許す。空白文字は値として扱う）、`type`（`cast` と同じくその型に変換できる）、`min` / `max`（数値は値で比べ、`1,234` などの業務表記も数値扱い。`type` を付ければ日付や文字列もその順で比べる）、`min-length` / `max-length`（文字数）、`pattern`（値全体が一致する正規表現）、`not-pattern`（値全体が一致してはならない正規表現）、`allowed`（許す値の一覧）。`message` を付けると、どのルールに反したときもその文を理由にする（`message = "金額は 0 以上"`）。空の値に関係するのは `required` だけ。`only-null` は Hop の既定設定と同様に空文字を許すが、Hop 側で空文字と NULL を区別する設定にしている場合は動作が異なる。ルールに反する行は列と理由（`` 金額: `▲300` is less than 0 ``）を付けてリジェクトする。`when = "error"` のホップがあれば `error_column`・`error_reason` 付きでそこに送り、なければ報告する。ルールは実行前に確認する（存在しない列、正しくない正規表現、型に合わない範囲）。

## ディメンション

`dimension` ステップは、Apache Hop の Dimension lookup/update と同じく、データベースのテーブルに緩やかに変化するディメンション（タイプ 2）を保つ。テーブルは、テクニカルキー・版・有効期間・指定した列を持つ形で先に作っておく。

- 最初の行が来たときに、テーブルのすべての版を 1 回だけ読む。
- テーブルにないナチュラルキーは、次のテクニカルキー（テーブルの最大値 + 1）、版 1、有効期間 `start`〜`end` で追加する。
- `fields` の列が現在の版と違うと、現在の版を変更日で終わらせ、そこから新しい版を始める。`update` の列は現在の版を、`update-all` の列はそのキーのすべての版を上書きする。
- 文字列の列では `001` と `1` は別の値で、NULL と空文字も別の値（空文字を NULL として保存する Oracle は除く）。それ以外の列の数値は値で比べる（`1.50` と `1.5` は同じ）。前後の空白は無視する。`trim = false` にすると、文字列の列では空白の違いも別の値にする（`CHAR(n)` 列が末尾に詰める空白は除く）。
- `date` が古い版の期間に入り、値も同じ行は何も変えない。同じファイルをもう一度読み込んでも版は増えない。
- 各行には、その版のテクニカルキーを `output` に入れる。
- 変更は実行が成功したときに出力と一緒に 1 つのトランザクションで書き込む。失敗した実行は何も書き込まない。

## レイアウト

Web UI のパイプラインエディターは、各ステップを描く位置を `[layout]`（`ステップ名 = [x, y]`）に保存する。`hoppin hop import` は Hop のキャンバス上の位置をここに入れる。実行時には使わないので、省略しても消してもよい。

```toml
[layout]
"売上明細" = [80, 120]
"出力" = [320, 120]
```

## パラメーター

Web エディターの「環境」では、定義済みのパラメーターに対し、開発・検証・本番ごとの実行時上書き値をこの画面内で設定できます。環境を選んで値を入力し、空欄は通常の解決順序に従います。同じ定義済みの名前に接続パスワードと環境の値がある場合は、環境の値を優先します。現在のパイプライン・ワークフローの実行、プレビュー、デバッグ・キャッシュには適用しますが、スケジュール、テスト、接続テスト、過去の実行の再試行には適用しません。値は定義やブラウザストレージに保存せず、別の定義を開くか画面を再読み込みすると消えます。値が出力先・データ・エラーに使われると、実行結果や履歴に現れることがあります。環境設定を永続的に管理する機能ではありません。

`${NAME}` はすべての文字列の設定で使える。`${1}` のように数字だけのものは正規表現のグループで、置き換えない。値は次の順に探す。

1. `--param NAME=VALUE`
2. 環境変数 `NAME`
3. `--env-file FILE` で指定した環境ファイル（`NAME=VALUE` の行。`#` のコメント行、`export `、引用符を使える）
4. `[parameters]` の既定値

`[parameters]` の既定値の中でも `${OTHER}` を使える。`${NAME:-文字列}` は、`NAME` に値がないか空のときに `文字列` を使う。`${HOPPIN_DIR}` は実行中の定義ファイルのフォルダー（`/` 区切りの絶対パス）で、`${HOPPIN_DIR}/../data` のように書けばファイルをまとめて移動しても動く。`hoppin hop import` は Hop の `PROJECT_HOME` をこの形で書く。`${HOPPIN_TEMP}` はシステムの一時ファイル用フォルダー（Hop の `${java.io.tmpdir}` はこれに変換する）。それ以外で値のない名前があれば、読み込みを始める前に止まる。`--param` は `[parameters]` にある名前だけを受け付けるので、打ち間違いに気づける。

`hoppin vars sales.toml`（`--param` と `--env-file` は `hoppin run` と同じ）は、実行に使う値とその出どころ、値のない名前を一覧で示す。名前に PASSWORD、PWD、SECRET、TOKEN、KEY、CREDENTIAL を含む値と、URL の中のパスワードは伏せ字にする。

```
$ hoppin vars --env-file prod.env sales.toml
YM      202612  (environment file)
DWH_URL postgres://etl:********@db/dwh  (default)
```

## 結果

`hoppin run` は読み込み・書き出し・フィルターで除外・リジェクトの行数と、最初のリジェクト行（ファイル・行・理由）を表示する。各ステップはリジェクトした行を列と問題の種類ごとにも数える（メッセージから値は省く）。終了コード: 0、行のリジェクトがあれば 2、エラーは 1。`--json` を付けると結果を JSON で出力する（ステップごとの行数、リジェクト行、入力と出力。エラーのときは `{"ok": false, "error": ...}`）。CSV の出力は一時ファイルに書き、最後に置き換える。

Hop から取り込んだキャンバスの注釈は `[[canvas_notes]]` に保存する。本文は `text`、位置と大きさは任意の `x`、`y`、`width`、`height` で表し、実行には影響しない。Hop から取り込むときは、エディター内のステップと位置関係が保たれるよう座標と大きさを拡大する。元の Hop の値は `hop_source` に残る。`hop_source` は、Hop の注釈要素を JSON で保存する。エディターはフォントや文字・背景・枠の色を近い形で表示するが、フォントやその他の設定は Hop と異なる場合がある。編集後は明示された本文と位置・大きさを優先する。取り込み時には表示上の制約を警告する。手書きの XML コメントは後述の別メタデータに保存する。

ステップの任意の `note` は説明文です。エディターの「説明」で複数行の文章を編集できます。Hop の変換の説明は対応するステップに取り込みます。ファイル一覧の変換を入力ステップに統合した場合、その変換の説明も入力の説明に追加します。

ステップの個々の設定への説明は、設定値とは別に保存します。

```toml
[[setting_notes]]
step = "入力"
key = "file"
text = "月次の売上ファイル"
```

エディターで編集でき、キャンバスやステップの説明と一緒に検索できます。実行には影響しません。ステップ名を変更すると説明も追従し、ステップを削除するとその説明も削除します。

### 元の XML コメント

Hop や Pentaho の XML コメントは、出現順に `[[source_comments]]` として保存します。各項目には本文、親要素のパス（要素番号は全子要素の中で 1 から数えます）、先行する子要素の数、親要素のデコード・改行正規化後の本文における UTF-8 バイト位置を記録します。文書そのものの親パスは `/` で、`before_child` はルート要素の前なら 0、後なら 1 です。コメント本文自体の改行は元のまま保持します。

このメタデータは実行に影響せず、エディターで TOML を保存しても残ります。ただし XML 全体を再現する情報ではなく、Hop XML の書き出しにも対応していません。エディターはダウンロード前に警告します。元の形式が必要な場合は元の XML ファイルを保管してください。

## 出力の比較

Web UI では [2 つの UTF-8 テキスト出力を比較](output-comparison.ja.md) できます。


`csv-output` には `header = false`、`footer = true`、`line-ending = "lf" | "crlf" | "cr" | "none"`、`enclosure`、`ending-line`、`trim-columns = { 列名 = "left" | "right" | "both" }` を指定できる。フッターはデータが1行以上ある場合に見出しを再出力し、末尾行はその後に文字列をそのまま追加する。区切りなしの場合、空またはNULを含むフィールドは不良行とする。トリムはファイル出力時だけ適用する。通常のCSVモードでは、トリムによって空になる値をHopとの引用方法の差を避けるため不良行とする。`hop-compat = true` ではHopの空欄の書き方を使用する。`min-rows` に数えるのはデータ行だけ。

`hop-compat = true` では列の型を考慮したHopの引用方法を使用し、ヘッダーは最初のデータ行で書く。`hop-enclosure-fix-disabled` はHopの囲み修正の有無、`null-tokens = { 列名 = "TOKEN" }` は列別のNULL文字列を指定する。`validate-csv = true` はCSVとして安全に読めないHop形式の行を不良行とし、`hop-compat` と併用する。

保護するローカルCSV入力では `expected-files` にファイル名と正の予定読取行数を指定できる。不足・余分・同名ファイルや件数不一致は失敗する。`min-modified-unix` にはUnix秒の文字列または実行時変数を指定できる。ファイルのロックや出力・COPY件数の照合は行わない。

非圧縮のローカルCSVでは `expected-sha256` に全対象ファイルの生データに対する64桁の16進値を指定でき、`expected-bytes` に一部または全件のバイト数を指定できる。読取中に検査し、EOFで完了するため、出力の確定保留と不良行の保護を併用する。`run --check` は全内容を照合しない。

## 版を固定する参照スナップショット

`reference-input`はローカルの型付きファイルを`reference`・`version`・必須の`sha256`で固定して読みます。任意の`columns`で列の型も照合できます。`reference-output`は任意の型付きストリームを`file`・`reference`・`version`で原子的に保存します。「参照データ」画面では版を変更不可の台帳で管理し、固定した定義を作れます。[形式・検証・実行時の来歴](generic-reliability.ja.md)を参照してください。
