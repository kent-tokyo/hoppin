# Apache Hop 2.17.0 から Snowflake 更新を移行する

[English](hop-snowflake-migration-safety.md) | 日本語

## 全件置換と不良行

Snowflake の既存表を全件置換する場合は、出力ステップで必要な最低行数を指定する。ヘッダーを除き、その出力に到達して受理された行を数える。パイプラインはこの条件を満たせない出力があれば、保留中の出力を確定しない。Snowflake の置換では、作業表へのロード件数も本表の削除前に検査する。

```toml
[[steps]]
name = "既存表を置換"
type = "db-output"
url = "snowflake://"
table = "FIN.REPORT.SALES"
truncate = true
min-rows = 1
```

ワークフローの子パイプラインに `fail-on-rejected = true` を指定すると、報告された不良行とエラー分岐に送られた行の両方を検査し、1件でもあれば子の出力を確定せず失敗にする。業務フィルターによる除外は `excluded` に数える。更新SQLは成功ホップから呼び出す。

```toml
keep-failures = true

[[actions]]
name = "変換して確認"
type = "pipeline"
file = "prepare.toml"
fail-on-rejected = true

[[actions]]
name = "反映"
type = "sql"
url = "snowflake://"
file = "apply.sql"

[[hops]]
from = "変換して確認"
to = "反映"
when = "success"
```

`detect-empty → abort` は入力が空のときにパイプラインを止める。置換の入力が複数ある場合は、最終出力に `min-rows` を設定すると各出力の条件を直接指定できる。厳格な子パイプライン内では、即時更新するSQLや外部の子処理を後続アクションに移す。複数の出力先は順に確定されるため、同じSnowflake表に対する一括更新は一つのアクションにまとめる。

## 当日分の複数CSVを一括反映する

`snowflake-replace-staged` は、今回の実行IDを末尾に持つステージのディレクトリと、ファイルごとの予定行数を使う。発行済みの実行IDを再利用しない。S3では実行IDごとに分け、公開後のキーを上書きしない。

```toml
[parameters]
RUN_ID = '${HOPPIN_WORKFLOW_RUN_ID}'

[[actions]]
name = "月次売上を反映"
type = "snowflake-replace-staged"
file = "sales-manifest.toml"
```

マニフェストの例。

```toml
target = "FIN.REPORT.SALES"
stage = '@FIN.REPORT.INCOMING/monthly/${RUN_ID}'
run-id = '${RUN_ID}'
header-format = "FIN.REPORT.HEADER_CSV"
columns = ["FY", "PERIOD", "SCENARIO", "CODE", "AMOUNT"]
scope-columns = ["FY", "PERIOD", "SCENARIO"]
scopes = [["FY2025", "M12", "実績"], ["FY2026", "M1", "予算"]]
normalize-set = '"CODE" = TRIM("CODE")'

[[files]]
name = "actual.csv"
rows = 150

[[files]]
name = "budget.csv"
rows = 98
```

対象列とCSVヘッダーの集合を、大文字小文字を区別せずにファイルごとに照合する。続いて一つのセッションでトランザクションを開始し、作業表へ各CSVを別々にCOPYする。COPY応答の行数・エラー数を照合し、必要に応じて作業表で正規化を行う。対象外の組と空の組がないことを確認してから本表を削除・挿入し、組ごとの件数が一致したら確定する。2本目の失敗や正規化・照合の失敗では、同じトランザクション内の取込を取り消す。COPYのクエリIDはアクションの結果に表示される。COMMITの応答を受け取れなかった場合は、Snowflakeで実際の確定状態を確認してから再実行する。

各COPYでは、クエリID、対象ファイル、予定行数、読取・取込行数、エラーの有無をファイルごとに確認する。COPY結果が0行、別のファイル、複数ファイル、部分成功、IDなしの場合は停止する。マニフェストの `target`、`stage`、`run-id`、`header-format`、`work-table`、各ファイル名、各組の値には実行時変数を使える。展開後に値を検査し、組の値はSQL文字列として引用する。列名と `normalize-set` は固定の設定とする。

各ファイルの `rows` には正の整数のほか、`rows = "${ACTUAL_ROWS}"` のような単一の変数参照を指定できる。実行時に正の整数へ解決できなければ、Snowflakeへの接続前に停止する。ワークフローアクションに `manifest-sha256` を指定すると、読取ったマニフェストの内容が確認済みの指紋と一致しなければ停止する。`retain-failure = true` を併せると、そのアクションの失敗後に他の分岐が成功しても親ワークフローを失敗にする。

開始前のヘッダー検査で未着・空ファイル・不一致を確認する。ただし実行IDを含むパスや更新時刻だけではファイルが今回分だと証明できない。書込み側で実行IDを一意に発行し、公開完了後はキーを上書きしない運用が必要である。作業表を含むトランザクションの取消が失敗した場合やCOMMITの応答が不明な場合は、結果を確認してから再実行する。ここでの保証はこのアクションが行う更新単位に限り、別のSQLアクションや外部処理を含まない。

このアクションのCOPYは作業表への取込で `FORCE = TRUE` と `PURGE = FALSE` を指定する。Snowflakeの取込履歴は今回分の確認に使わない。テンポラリ作業表を作る場合、そのDDLはトランザクション開始前に実行する。SnowflakeではDDLが開いているトランザクションを暗黙に確定するため、更新単位の途中へDDLを追加しない（[Snowflake Transactions](https://docs.snowflake.com/en/sql-reference/transactions)）。開始直後にトランザクションIDを取得し、本表の削除前とCOMMIT前に同じIDが有効か確認する。途中でIDが変わるなど結果が不明な場合は、Snowflake側を確認する。現在の接続ライブラリはセッション期限切れ応答時に同じリクエストIDで再送することがあり、そのサーバー側の重複防止動作はこの構成では実機検証していない。

`hoppin replace` の `--month-column` / `--date-column` は日・月単位の置換に使える。年度・月・シナリオなどの正確な組を置換する場合は上記のマニフェストを使う。表の更新順・照合条件・処理対象がファイルごとに違う場合は、次節のSQLアクションに記述する。

### 実行時のDDLを省く

マニフェストに `work-table = "FIN.REPORT.SALES_WORK"` を追加する。Snowflake の `db-output` にも同じ `work-table` を設定できる。期間置換CLIでは `--existing-work-table FIN.REPORT.SALES_WORK --history-table FIN.REPORT.HOPPIN_LOAD_HISTORY` を渡す。管理者が下記の作成を先に行い、作業表は空で、対象と同じ列定義にする。同じ作業表を複数の実行で共有する場合は呼び出し側で直列化する。

```sql
CREATE TABLE FIN.REPORT.SALES_WORK LIKE FIN.REPORT.SALES;

CREATE FILE FORMAT FIN.REPORT.HEADER_CSV TYPE = CSV
  PARSE_HEADER = FALSE SKIP_HEADER = 0
  FIELD_OPTIONALLY_ENCLOSED_BY = '"'
  ESCAPE_UNENCLOSED_FIELD = NONE
  EMPTY_FIELD_AS_NULL = FALSE NULL_IF = ()
  ERROR_ON_COLUMN_COUNT_MISMATCH = TRUE;
```

履歴表のDDLは、既存表を指定する前に `hoppin replace-plan` が表示する `CREATE TABLE` / `ALTER TABLE` を管理者が確認する。実行ロールにはデータベース・スキーマ・ウェアハウスの `USAGE`、S3外部ステージとファイル形式の `USAGE`、利用する表への `SELECT` および必要な `INSERT`・`DELETE`・`UPDATE` を付与する。

## Snowflake Scripting

ワークフローの `type = "sql"` と `url = "snowflake://"` は、SQLファイル全体をSnowflakeに一文として渡す。内部のセミコロン・`$$`・`$1`・引用符はそのまま渡す。 `variables = ["YYYYMM"]` なら、Hoppinが展開するのは `${YYYYMM}` だけになる。 `variables = []` でSQL中の展開を止められる。展開はSQL文字列への置換なので、この例の `YYYYMM` には事前に検査した6桁の値を渡す。

```toml
[parameters]
YYYYMM = "202612"

[[actions]]
name = "スクリプトを検査"
type = "sql"
url = "snowflake://"
variables = ["YYYYMM"]
sql = """
EXECUTE IMMEDIATE $$
BEGIN
  RETURN '${YYYYMM}';
END;
$$
"""
```

COPY応答を後から検査する場合は、各COPY直後に `SQLID` を別の変数へ保存する。次は作業表へのCOPY後にUPDATEを行い、最初のCOPY結果を参照する形。失敗時はロールバックして例外を親へ返す。2本目以降も同じ形でIDと期待件数を個別に照合する。

```sql
EXECUTE IMMEDIATE $$
DECLARE
  copy_actual_id VARCHAR;
  good_files INTEGER;
  copy_mismatch EXCEPTION (-20001, 'unexpected COPY result for actual.csv');
BEGIN
  BEGIN TRANSACTION;
  COPY INTO FIN.REPORT.SALES_WORK
    FROM @FIN.REPORT.INCOMING/monthly/run-20261221/
    FILES = ('actual.csv')
    FILE_FORMAT = (TYPE = CSV PARSE_HEADER = TRUE FIELD_OPTIONALLY_ENCLOSED_BY = '"')
    MATCH_BY_COLUMN_NAME = CASE_INSENSITIVE ON_ERROR = ABORT_STATEMENT;
  copy_actual_id := SQLID;

  UPDATE FIN.REPORT.SALES_WORK SET CODE = TRIM(CODE);

  SELECT COUNT(*) INTO :good_files
    FROM TABLE(RESULT_SCAN(:copy_actual_id))
    WHERE "status" = 'LOADED' AND "rows_loaded" = 150 AND "errors_seen" = 0;
  IF (good_files <> 1) THEN
    RAISE copy_mismatch;
  END IF;
  ROLLBACK;
  RETURN copy_actual_id;
EXCEPTION
  WHEN OTHER THEN
    ROLLBACK;
    RAISE;
END;
$$
```

上記のSQL例は成功時もロールバックする動作確認用。運用コードでは開始から確定までを同じブロックに置く。 `CREATE` / `ALTER` / `DROP` はトランザクションの外で管理者が行う。COPYがファイルを処理しなかった場合、行数列を持つ通常の結果と異なる形式になることがある。このSQL例では照会エラーも例外としてロールバックされる。

- [Snowflake Scripting のクエリID](https://docs.snowflake.com/en/developer-guide/snowflake-scripting/query-id)
- [Snowflake Scripting の例外](https://docs.snowflake.com/en/developer-guide/snowflake-scripting/exceptions)
- [Snowflake のトランザクション](https://docs.snowflake.com/en/sql-reference/transactions)
- [Snowflake COPY の結果列](https://docs.snowflake.com/en/sql-reference/sql/copy-into-table#output)

## COPY、Hop 変換、日時と文字列

- `snowflake-copy --match-by-name` はCSVに `PARSE_HEADER = TRUE` と `MATCH_BY_COLUMN_NAME = CASE_INSENSITIVE` を指定する。 `--header-format FIN.REPORT.HEADER_CSV --required-column CODE --required-column AMOUNT` と全ファイルの `--file` を併用すると、ヘッダーが指定列に完全一致することをCOPY前に確認する。 `--min-rows 1` はファイルごとの取込行数を確認し、不足・部分失敗時はCOPYを取り消す。訂正版の再取込を指示する場合だけ `--force` を付ける。 `--json` が返す `no_files_processed` はSnowflakeのスキップを含む。ファイルの到着有無は実行ID付きパスとヘッダー検査で確認する。
- Hopの `ExecSQL` / `ExecSql` は、フィールドなしで `limit=1` の起点 `RowGenerator` が1個つながる一回実行を変換する。認識したSnowflake接続は `snowflake://` になる。接続名の変数は、インポート時に渡す環境ファイルまたはプロジェクトの変数で解決する。認証は `HOPPIN_SNOWFLAKE_*` で与える。Snowflakeのバインド付き単一スクリプトや件数出力列など、変換できない設定は対象ステップと理由を確認する。
- 行ごとの時刻は `format_date(zoned_time('Asia/Tokyo'), 'yyyy/MM/dd HH:mm:ss.SSS')`。パイプライン開始時の固定値は `format_date(zoned_time('Asia/Shanghai', '${HOPPIN_RUN_STARTED_UTC}'), 'yyyy/MM/dd HH:mm:ss.SSS')`。 `YYYY/MM` の月初は `to_date(concat(対象月, '/01'), 'yyyy/MM/dd')` で得られる。フッターとして識別できる行を先に除き、明細に `validate` の `required = true` を掛けてから日付を変換し、日付変換後に対象年を業務フィルターで選ぶ。 `fail-on-rejected = true` があれば、存在しない日付や明細の必須日付の欠落で子が失敗する。
- CSV入力で `encoding = "Windows-31J"` と `null-values = ['\N']` を指定すると、空文字・`NULL` という文字列・`\N` で表したNULLを読み分ける。CSV出力は `quote-all = true`、 `null-token = '\N'` を指定できる。同じNULLトークンをSnowflakeのファイル形式にも設定する。長い番号と先頭ゼロを保持するには、Excelのセルを入力時点から文字列で保存する。Excelが既に丸めた数字は復元できない。
- `select` の `keep-unspecified = true` は指定列を指定順で並べ、その後ろに残りの列を元の順で付ける。Hopの `select_unspecified` を反映するので、19列のうち18列を指定したとき、 `N` は18列、 `Y` は19列になる。

## 未着、予備処理、ワークフロー集計

共有フォルダーは `file-exists` で確認する。末尾のファイル名に `*` と `?` を使える。 `allow-missing = true` は、読み取れたフォルダーで一致がないときだけ `when = "missing"` のホップに進む。 `nonempty = true` では一致した空ファイルを失敗にする。

```toml
[parameters]
RUN_ID = '${HOPPIN_WORKFLOW_RUN_ID}'

[[actions]]
name = "着信"
type = "file-exists"
file = '\\server\経理\売上_*.csv'
allow-missing = true
nonempty = true

[[actions]]
name = "主変換"
type = "pipeline"
file = "main.toml"
fail-on-rejected = true

[[actions]]
name = "予備変換"
type = "pipeline"
file = "fallback.toml"
fail-on-rejected = true

[[actions]]
name = "主を公開"
type = "publish-s3"
file = 'work/${RUN_ID}/main.csv'
to = 's3://finance-intake/monthly/${RUN_ID}/actual.csv'

[[actions]]
name = "予備を公開"
type = "publish-s3"
file = 'work/${RUN_ID}/fallback.csv'
to = 's3://finance-intake/monthly/${RUN_ID}/actual.csv'

[[hops]]
from = "着信"
to = "主変換"
when = "success"

[[hops]]
from = "主変換"
to = "主を公開"
when = "success"

[[hops]]
from = "主変換"
to = "予備変換"
when = "data-failure"

[[hops]]
from = "予備変換"
to = "予備を公開"
when = "success"
```

各候補はローカルの別ファイルに `csv-output` で出力し、 `min-rows = 1` にする。候補の全出力先は `RUN_ID` を含める。`data-failure` は不良行による停止か最低行数の未達でだけ成立する。接続障害、権限不足、定義エラー、S3公開失敗では予備へ進まない。 `publish-s3` は対象キーを作成する条件付き書き込みを使う。大きなファイルは同じバケットの `__hoppin_publish/` で一時アップロードし、S3の条件付きコピーで公開する。Snowflakeの実取込は公開成功後にだけつなぎ、同じ実行IDとファイル名をマニフェストに渡す。

通知後も元の失敗を最終結果に残すワークフローでは `keep-failures = true` にする。依存処理は成功ホップに、独立処理は独立した起点に置く。 `hoppin run workflow.toml --json` には実行ID、アクションの結果、子パイプラインの読込・出力・除外・不良件数、失敗アクションとトップレベルの再実行候補が入る。再実行先を確定したら `hoppin run workflow.toml --resume-from アクション名` から後続ホップをたどれる。出力件数は確定したものを数え、途中で失敗した場合の読み込み件数はその時点までの数になる。正常に予備へ切り替えたときに全体を成功としたいワークフローでは、 `keep-failures` の既定値を使う。

## 比較と受け入れ試験

```text
hoppin compare-csv --key 伝票番号 --key 明細番号 --numeric 金額 --null-token '\N' --json hop.csv hoppin.csv
```

比較対象のヘッダーは同じ列名・列順にする。数値列として指定した金額だけ桁区切り・小数末尾ゼロを正規化し、コード列は文字列のまま比較する。複合キーで両方向の欠落を数える。JSONでは重複した追加行、列別のNULL数、差分明細を出す。重複したキーの値の比較は行わない。

試験用の本表に固定の2行を置き、ロールバック後に別セッションから全列の値を照合する。

| 試験 | 合格条件 |
|---|---|
| ヘッダーのみ、全行を業務除外、全行不良 | 異常終了。本表の2行を保持 |
| 正常99行と不良1行 | 子が失敗。成功ホップのSQLが起動せず本表を保持 |
| 2本目が未着、空、前回分だけが存在 | 削除を開始せず異常終了 |
| 2本目の型エラー、件数不足、作業表のUPDATE失敗 | 本表を保持。永続作業表を使う場合は作業表も更新前の状態 |
| 指定外の年度・月・シナリオ、指定した組の0件 | 本表を保持 |
| 両ファイル正常 | ファイル別のCOPY件数と本表の値を照合。対象外の組を保持 |
| `EXECUTE IMMEDIATE $$ BEGIN RETURN 1; END; $$` と例外再送出 | 前者は成功、後者は親が失敗 |
| 共有フォルダーで未着、空、アクセス不可 | 未着だけが `missing` へ進む |
| 先頭ゼロ、17桁の番号、日本語、引用符・改行、NULLトークン | CSV再読み込みとSnowflake COPY後に全列一致 |
