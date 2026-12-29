# Snowflake への接続と実行

[English](snowflake.md) | 日本語

`hoppin replace … --execute` は、期間指定の洗い替え計画（[period-replace.ja.md](period-replace.ja.md)）を Snowflake で実行する。`--execute` を付けない場合は SQL を表示するだけ（ドライラン）。

欠落・重複の検証範囲は[データの欠落と重複を防ぐ仕組み](data-integrity.ja.md)を参照。

## Snowflake 内での列選択

Snowflake の１つのテーブルを読み、必要に応じて `select`・`rename` した後、別の
Snowflake テーブルに追記するパイプラインでは、列選択を Snowflake 内で実行できる。
この経路は明示的に有効化する。

```bash
export HOPPIN_SNOWFLAKE_PUSHDOWN=1
hoppin run projection.toml
```

マスキング、行アクセスなどのポリシーがセッションによって入力やステージングの結果を
変えないことを確認してから有効にする。通常のパイプラインは入力と出力に別の
Snowflake セッションを使うが、この経路は１セッションで実行するため、セッションに
依存するポリシーがあると結果が変わり得る。列情報の確認とロードは別の文のため、
実行中のスキーマ変更は他の処理と調整する。

単一直線の経路、通常のテーブル、対象列の型一致、出力先の全列を確認し、入力列は
NUMBER・VARCHAR・BOOLEAN に限定する。一時テーブルと最終トランザクションは維持する。
増分読み込み、洗い替え・MERGE、外部ステージ、分岐、他の変換、非対応型、結果の
キャプチャ、キャンセル、進捗表示がある場合や列情報を取得できない場合は通常経路を
使う。適用時は標準エラーに `Snowflake pushdown` を表示する。ステージング開始後の
失敗は自動で再実行せずエラーとして返す。フィルターと結合の Pushdown は未対応。

### 集計の Pushdown

対象のパイプラインで列選択の後に `group-by` を使う場合、
`HOPPIN_SNOWFLAKE_PUSHDOWN=1` と `HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN=1` の
両方を設定すると集計も Snowflake 内で実行できる。集計では追加の一時テーブルを
作成して読み取るため、入力・中間結果・ステージングにポリシーによる行の除外や
マスキングが適用されないことを確認してから有効にする。実行中のスキーマ変更も
上記と同様に調整する。

グループキーは NUMBER と BOOLEAN に限定する。集計は `count()`、`count(column)`、
NUMBER または BOOLEAN の `count_distinct(column)`、精度 18 以下で出力先のスケールが
一致する NUMBER の `sum(column)` に対応する。合計は入力が 10 億行以下の場合に
適用し、それを超える場合や対象外の構成は通常経路に戻る。入力件数とグループ件数は、
出力に使う中間結果と同じスナップショットから取得する。


## パイプラインとワークフローの SQL

ワークフローの `sql` アクションは `url = "snowflake://"` を受け付け、同じ環境変数の設定で SQL を実行する。パイプラインの `db-query` も、`execute = true` を付ければこの URL を使える。`params` の値は SQL の NULL を含め、文に埋め込まず `?` にバインドする。複数の文は順に実行し、それぞれが先頭からパラメーターを使う。ほかの `db-query` と同じく、文は後の出力の確定とは無関係に、パイプラインの実行中に反映される。

`execute` を付けない Snowflake の `db-query` は、他のデータベースと同じ参照（ルックアップ）になる。`params` の列の数だけ `?` を持つ 1 つの `SELECT` を入力の行ごとに実行し、結果の列を行に追加する。ほかの種類の文は使えず、参照では `query-column` も使えない。`execute = true` では、`inserted`・`updated`・`deleted`・`read` に指定した列へ、Snowflake が返す件数を入れる。

参照は入力の行ごとにクエリを送るため、行が多いと遅く、ウェアハウスの利用料もかかる。その場合はテーブルを 1 回だけ読む `db-lookup` を使う。

## パイプラインで Snowflake を読む

`db-input` に `url = "snowflake://"` と、`query` か `table` を指定する。接続設定は `HOPPIN_SNOWFLAKE_*` 環境変数を使う。結果の区画はパイプラインが消費するのに合わせて取得する。厳密な数値は 10 進数のまま、SQL の NULL は空文字と区別する。日付・時刻・タイムスタンプ、バイナリ、JSON は文字列で返し、バイナリは大文字の 16 進、タイムゾーン付きのタイムスタンプはオフセットを含む。VECTOR 型は未対応。

```toml
[[steps]]
name = "sales"
type = "db-input"
url = "snowflake://"
query = "SELECT MONTH, AMOUNT FROM SALES.PUBLIC.MONTHLY_SALES"

[[steps]]
name = "export"
type = "csv-output"
file = "sales.csv"
```

## Snowflake の増分読み込み

`db-input` に `incremental = "UPDATED_AT"` を加えると、出力の確定後に読み取り位置を保存する。`incremental-key = ["ID"]` は、同じ値を持つ行を区別する。テーブル入力では宣言された主キーを既定で使う。キーがないと、同じ位置の値で後から届いた行を取りこぼすことがある。位置とキーは Snowflake の NUMBER、VARCHAR、DATE、TIMESTAMP_NTZ に対応する。位置の値が非 NULL でキーが NULL だと実行を止める。タイムゾーン付きタイムスタンプ、FLOAT などの位置は未対応。列名は Snowflake の結果の大文字小文字と一致させる。

位置とキーの列では、DATE と TIMESTAMP_NTZ は型付きの日付・日時になる。文字列の比較は、列に別の照合順序があっても UTF-8 順。`lookback = "10m"` は一定の時間幅を読み直す。データベースに読み直し分を書くときは upsert 出力にする。数値の lookback は、今のところ Rust の `Decimal` の範囲内の値が必要。

## 接続設定（環境変数）

認証情報はジョブ定義やリポジトリに書かず、環境変数で渡す。

| 変数 | 内容 |
|---|---|
| `HOPPIN_SNOWFLAKE_ACCOUNT` | アカウント識別子（例: `myorg-myaccount`） |
| `HOPPIN_SNOWFLAKE_USER` | ユーザー名 |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH` | キーペア認証の秘密鍵（PKCS#8 PEM）。**定期実行にはこれを推奨** |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PASSPHRASE` | 暗号化した秘密鍵のパスフレーズ |
| `HOPPIN_SNOWFLAKE_OAUTH_TOKEN` | OAuth アクセストークン |
| `HOPPIN_SNOWFLAKE_PASSWORD` | パスワード認証（MFA が求められるため対話利用向け） |
| `HOPPIN_SNOWFLAKE_ROLE` / `_WAREHOUSE` / `_DATABASE` / `_SCHEMA` | セッションの既定値 |
| `HOPPIN_SNOWFLAKE_QUERY_TIMEOUT_SECS` | 1 文あたりの待ち時間（既定 600 秒） |

| `HOPPIN_SNOWFLAKE_PRIVATE_KEY` | ファイルの代わりに秘密鍵の PEM 本文を渡す（改行は `\n` と書いてもよい） |
| `HOPPIN_SNOWFLAKE_TOKEN` | プログラマティックアクセストークン |
| `HOPPIN_SNOWFLAKE_MFA_PASSCODE` | パスワードと一緒に送る MFA コード（短時間で 1 回だけ有効なため、手動実行向け） |
| `HOPPIN_SNOWFLAKE_HOST` | 接続先のホスト名（PrivateLink など） |
| `HOPPIN_SNOWFLAKE_QUERY_TAG` | セッションの `QUERY_TAG`（既定 `hoppin`）。クエリ履歴で Hoppin の文を探すのに使う |

認証は 鍵ファイル → 鍵の本文 → アクセストークン → OAuth → パスワード の順に、設定されているものを使う。Snowflake に到達できない場合の接続は 2 回まで再試行する。認証の拒否は再試行しない。

### 複数の接続先

パイプラインやワークフローで `url = "snowflake://PROD"` とすると、`HOPPIN_SNOWFLAKE_PROD_ACCOUNT`、`HOPPIN_SNOWFLAKE_PROD_USER` などを読む。名前付きの接続は、名前なしの設定を一切引き継がない。名前に使えるのは英数字と `_`。`hoppin replace`・`hoppin snowflake-schema`・`hoppin snowflake-copy`・`hoppin snowflake-check` は `--connection PROD`、ワークフローの `snowflake-warehouse` と `snowflake-replace-staged` アクションは `connection = "PROD"` を指定できる。そのほかの場所では `HOPPIN_SNOWFLAKE_CONNECTION=PROD` を使う。

`hoppin db export --url snowflake://PROD --table SALES.PUBLIC.ORDERS` は表やクエリを CSV に書き出し、ワークフローの `row-count` アクションは `snowflake://` の行数を数えられる。

### 接続の確認

```sh
hoppin snowflake-check --table SALES.PUBLIC.ORDERS \
  --stage @SALES.PUBLIC.HOPPIN_STAGE --stage-url s3://my-bucket/hoppin
```

セッションのアカウント、ユーザー、ロール、ウェアハウス、データベース、スキーマを表示し、テーブルとステージが参照できること、ステージの参照先が `--stage-url` と一致することを確かめる。何も変更しない。ウェアハウスがないか確認に失敗すると終了コードは 1。`--connection NAME` で接続先を選ぶ。ワークフローの `check-db` アクションも `snowflake://` を受け付ける。

## 必要な権限

ロールに次の権限が必要:

- ウェアハウスの `USAGE`
- データベース・スキーマの `USAGE`、スキーマでの `CREATE TABLE`（一時テーブル・取込履歴テーブル用）
- 対象テーブルの `SELECT`・`INSERT`・`DELETE`
- `--stage` を使う場合: 外部ステージの `USAGE`

## 実行の流れ

1. 取込履歴テーブルが無ければ作成
2. 一時テーブル（対象テーブルと同じ形）を作成し、ファイルの行を投入する。通常はバッチ `INSERT`、`--stage` を指定すると外部ステージのファイルから `COPY INTO`（[外部ステージ経由の一括ロード](#外部ステージ経由の一括ロード--stage) を参照）
3. 検査（期間外の行・行の無い月、`--sum-columns` の合計がファイルから正確に計算した合計と一致するか）。問題があれば中止（対象テーブルは変更しない）
4. トランザクション: 指定月を `DELETE` → 一時テーブルから `INSERT` → **件数と `--sum-columns` の合計を突合**（ファイル = 一時テーブル = 対象テーブル）→ 取込履歴に記録 → `COMMIT`
5. 途中で失敗したら `ROLLBACK` し、取込履歴に `status = 'failed'` とエラー内容を記録
6. `--notify` などを指定していれば、結果を Webhook で通知

### 値と列の型

Snowflake は一部の値をエラーなしで丸めたり切り捨てたりするため、Hoppin は対象テーブルの列の型を読み、CSV の文字列を変換してから送る。`NUMBER(p,s)` の列に収まらない小数桁・桁数や、`DATE` の列に 0 時以外の時刻がある場合は、ファイル・行・列を示して中止する。`1,234.50`、`▲234`、`1.5E+3` は数値として登録する。Hoppin が読めない日付は Snowflake の解釈に任せる。

ほかの数値・日付の形式には `--decimal`、`--date-order`、`--locale` を指定する（`hoppin db load` と同じ。詳しくは `hoppin inspect --help`）。指定した場合は CSV に厳密に適用する。Excel のセルはそのまま読む。

`VARIANT`・`OBJECT`・`ARRAY` の列には JSON の文字列を、`BINARY` の列には 16 進の文字列を入れる。JSON が不正な場合や、オブジェクトの列に配列がある場合は、対象テーブルを変更する前に中止する。

CSV はヘッダー行の列名で `--columns` と対応づける（列の順序は問わない）。読めない行が 1 行でもあれば中止する。`--sum-columns` の列では `1,234`・`▲234`・`(234)`・`¥1,234` のような金額表記を数値として登録し（Snowflake はそのままでは受け付けない）、それ以外の文字列があれば中止する。合計は浮動小数点を使わず 128 ビットの 10 進数で計算する。

Excel ファイルも同じく列名で対応づける。読み方は `hoppin inspect` と同じオプションで指定する: `--sheet`（シート名か番号、既定は先頭）、`--header-row`（既定 `auto` はタイトル行を飛ばして見出し行を探す）、`--header-rows`、`--data-start`、`--merged fill`、`--skip-hidden`、`--password-env` など。日付セルは `YYYY-MM-DD`（時刻があれば `YYYY-MM-DD HH:MM:SS`）、`#N/A` などのエラーセルがあれば中止する。表示形式がゼロだけの整数（`000000` で `001234` と表示するコードなど）は、Excel の表示どおりゼロを付けて取り込む（`.xlsx`・`.xlsm`）。数値の列では同じ数値として読む。CSV と Excel を混ぜて指定してもよい。これらの設定は取込のフィンガープリントに含まれるので、シートや見出し行を変えると `--skip-unchanged` でも取り込み直す。

## 失敗後の再実行

失敗した実行は、そのままもう一度実行できる。

- `replace` と `db-output` は一時テーブルに読み込み、対象テーブルは 1 つのトランザクションでだけ変更する。失敗しても対象テーブルは変わらない。
- `--stage` では、実行ごとに新しいフォルダーに書く。一時的な理由（サーバーエラーや切断）で失敗した S3 へのリクエストは、S3 クライアントが 3 分以内に最大 10 回まで再試行し、それでも失敗したら中止する。
- `COPY INTO` が失敗すると、調査用にファイルがその実行のフォルダーに残る。以後の実行は読まないので、確認後に削除する。
- `snowflake-copy` は既定で `FORCE = FALSE` なので、そのテーブルに読み込み済みのファイルは Snowflake が飛ばす（記録は 64 日間残る）。

## 外部ステージ経由の一括ロード（`--stage`）

大きなファイルでは、外部ステージと、その URL が指すフォルダーを指定する。

```sh
hoppin replace --execute … --stage @SALES.PUBLIC.HOPPIN_STAGE --stage-url s3://my-bucket/hoppin
```

Hoppin は行を（上と同じく金額を変換・集計したうえで）50 万行ずつの gzip CSV ファイルにし、`--stage-url` の下に実行ごとの新しいフォルダーを作って置く。それを `COPY INTO … ON_ERROR = ABORT_STATEMENT` で一時テーブルに読み込み、書いた行数と一時テーブルの行数が一致することを確かめてから、ファイルを削除する。読み込みに失敗した場合は、Snowflake に渡した内容を確認できるようファイルを残す（場所はメッセージに出る）。確認後に削除する。ファイルの値はすべて引用符で囲むので、空文字は空文字、NULL は NULL のまま、改行・引用符・日中韓の文字もそのまま届く。その後の流れ（チェック、トランザクション、取込履歴）は `--stage` なしと同じ。

何かを書き込む前に、`--stage-url` とステージの参照先を照合し、違っていれば中止する。

Snowflake 側で一度だけ準備する（バケットへのアクセスにはストレージ統合を使うのが一般的）。

```sql
CREATE STAGE SALES.PUBLIC.HOPPIN_STAGE
  URL = 's3://my-bucket/hoppin/'
  STORAGE_INTEGRATION = my_s3_integration;
GRANT USAGE ON STAGE SALES.PUBLIC.HOPPIN_STAGE TO ROLE HOPPIN_LOADER;
```

フォルダーは Azure Blob Storage や Google Cloud Storage にも置ける。ステージの URL が `azure://アカウント.blob.core.windows.net/コンテナー/フォルダー` なら `--stage-url az://コンテナー/フォルダー`、`gcs://バケット/フォルダー` なら `gs://バケット/フォルダー` と書く。Azure へのアップロードには `AZURE_STORAGE_ACCOUNT`（ステージの URL にあるアカウント）と `AZURE_STORAGE_KEY`、SAS トークン、またはサービスプリンシパルを、Google Cloud には `GOOGLE_APPLICATION_CREDENTIALS` を使う。Azure と Google Cloud の経路はモックで確認しており、実アカウントでは試していない。

S3 へのアップロードには通常の `AWS_ACCESS_KEY_ID`・`AWS_SECRET_ACCESS_KEY`・`AWS_REGION`（S3 互換ストレージは `AWS_ENDPOINT_URL`）を使う。このキーにはフォルダーへの `s3:PutObject` と `s3:DeleteObject` が必要。Hoppin が使う Snowflake ドライバーはファイルをアップロードできないため、Snowflake の内部ステージ（`PUT`）には対応していない。

## 再実行の管理（`--skip-unchanged`）

取込履歴には、読み込んだ各ファイルの SHA-256（`source_hashes`）と、取込内容全体のフィンガープリント（`fingerprint`）を記録する。フィンガープリントは次のすべてから作る:

- 対象テーブル、期間列（種類と名前）、取り込む列、合計を照合する列
- 取り込む月と、削除する月（`--on-missing delete` でデータなしに削除する月を含む）
- 各ファイルのパスと SHA-256、ファイルの読み込み設定

`--skip-unchanged` を付けると、実行前に取込履歴を見て、対象テーブルへの**直近の成功した取込**のフィンガープリントがこれから行う取込と同じ場合だけ、何もせずに終了する（成功として通知され、`unchanged: true` が付く）。

- ファイルの中身が 1 バイトでも変われば通常どおり洗い替えする
- 直近の成功取込が別の月の組み合わせ（例: 年指定の取込）だった場合も洗い替えする
- 失敗した取込は比較対象にならない（失敗の後は必ず再実行される）
- 同じファイルでも、削除する月が違えば（例: 前回は `--on-missing skip`、今回は `delete`）実行する

ファイルのハッシュは、`--skip-unchanged` のときだけ実行前に計算する。それ以外は取り込みのためにファイルを読みながら計算するので、ファイルを 2 回読むことはない。Hoppin 0.1.0 が作った取込履歴テーブルには、実行時に `fingerprint` 列を追加する。

毎日の `this-month,last-month` 実行で、ファイルが更新されていない日の無駄な洗い替えを避けられる。

## 例

```sh
export HOPPIN_SNOWFLAKE_ACCOUNT=myorg-myaccount
export HOPPIN_SNOWFLAKE_USER=HOPPIN_LOADER
export HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH=~/.ssh/hoppin_rsa_key.p8
export HOPPIN_SNOWFLAKE_WAREHOUSE=LOAD_WH

hoppin replace --execute --table SALES.PUBLIC.売上明細 --month-column 対象月 \
  --columns 対象月,売上日,得意先名,金額 --sum-columns 金額 \
  --period this-month,last-month --notify-failure https://hooks.slack.com/services/… \
  data/売上明細表_*.csv
```

日本語・中国語・韓国語のテーブル名・列名はそのまま使える。識別子は常に引用符で囲む。

## Web 画面からの実行

`hoppin serve` の「期間置換」ページは計画を表示したあと、**取り込みを実行**でサーバー上で実行する。接続にはサーバーの `HOPPIN_SNOWFLAKE_*` を使う（接続名を指定すれば別の設定）。読み込む前にファイルと計画を確認時の内容と照合し、違っていれば中止するので、もう一度確認する。同時に実行できる読み込みは 1 つで、ページを閉じても最後まで実行する。ユーザーとパスワードを使う場合、実行できるのは管理者だけで、監査ログに表の名前とともに記録される。このページでは `--stage` を指定できないので、大きなファイルは表示されたコマンドで実行する。

パイプラインエディターでは、Snowflake の接続は `snowflake://` か `snowflake://NAME` で、**接続テスト**はそのデータベースの表を一覧表示する。

## 実際のアカウントでのテスト

Hoppin 自身のテストはモックを使い、CI から Snowflake に接続することはありません。リリースを自分のアカウントで確かめるときは、明示的に有効にするテストを実行します。

```sh
export HOPPIN_TEST_SNOWFLAKE=1
export HOPPIN_SNOWFLAKE_ACCOUNT=… HOPPIN_SNOWFLAKE_USER=… HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH=…
export HOPPIN_SNOWFLAKE_WAREHOUSE=… HOPPIN_SNOWFLAKE_DATABASE=… HOPPIN_SNOWFLAKE_SCHEMA=…
cargo test -p hoppin --test snowflake_live -- --test-threads=1
```

このテストは、そのスキーマにテーブル `HOPPIN_TEST_<pid>_<時刻>` を作り、CSV ファイルから 2 か月分を洗い替えます（別の月はそのまま残り、日本語と U+FFFF を超える文字も正しく入る）。同じファイルでもう一度実行して結果が変わらないこと、チェックで止まるファイルでは何も変わらないことを確かめ、最後にテーブルとロード履歴の行を削除します。`HOPPIN_TEST_SNOWFLAKE_STAGE`（`@DB.SCHEMA.STAGE`）、`HOPPIN_TEST_SNOWFLAKE_STAGE_URL`（`s3://…`）と AWS の認証情報があれば、同じロードを `--stage` 経由でも実行します。ユーザーには上の権限に加えて、スキーマでの `CREATE TABLE` と `DROP` が必要です。

GitHub Actions のワークフロー「Snowflake (real account)」は、手動で開始したときだけ、リポジトリのシークレットにあるアカウントでこのテストを実行します（必要なシークレットはワークフローファイルに記載）。シークレットがなければ何もしません。

## 現時点の制限

- 入力は CSV / TSV / TXT（gzip 圧縮の `.csv.gz` なども可）と Excel（`.xlsx` / `.xlsm` / `.xlsb` / `.xls` / `.ods`）
- ステージは一時テーブルへのバッチ `INSERT`。1 回の `INSERT` はバインド値 16,000 個まで（8 列なら 2,000 行、50 列なら 320 行）、行数は Snowflake の上限 16,384 行まで。大きなファイルには `--stage` を使う（Amazon S3・Azure Blob Storage・Google Cloud Storage の外部ステージ。`PUT` を使う内部ステージには対応していない）

## テーブル定義の確認と列追加

`snowflake-schema` は指定した列と Snowflake の既存テーブルを照合する。
テーブルがなければ `CREATE TABLE`、列が足りなければ `ALTER TABLE ... ADD COLUMN`
を表示する。既定は確認のみで、`--execute` を付けると表示した変更を実行する。

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS \
  --column 'ID=NUMBER(38,0)' --column '商品名=VARCHAR(200)' \
  --column 'ORDERED_AT=TIMESTAMP_TZ(9)'
```

列を 1 つずつ指定する代わりに、`--from FILE` で CSV や Excel から列名と型を読み取れる（全行を調べる）。`--column` はそのうちの列の型を差し替える。

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS --from orders.xlsx \
  --column 'ID=NUMBER(20,0)'
```

`--offline` は Snowflake に接続せずに `CREATE TABLE` を表示するので、アカウントの準備前にテーブルを設計できる。`--check` は `--from` の全部の値を読み、列の型（テーブルがあればその型）に入らない値を列と行番号付きで一覧にする。桁数や小数桁が足りない `NUMBER(p,s)`、短すぎる `VARCHAR(n)`、読めない日付などである。入らない値があれば何も作らず、終了コードは 1。ファイルの数値と日付の書き方は `--decimal`・`--date-order`・`--locale` で指定する。

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS --from orders.xlsx \
  --column '金額=NUMBER(12,2)' --offline --check
```

列名はファイルのまま使うので、取り込み時に一致する。大文字の英数字以外の名前（日本語、小文字、`ORDER` などの予約語）は、手書きの SQL では二重引用符が必要で、コマンドがその名前を一覧にする。

整数は `NUMBER(38,0)`、小数は `NUMBER(38,桁数)`、日付・日時・真偽値はそれぞれの Snowflake の型になり、それ以外は文字列になる。テーブルの新規作成向けで、型の違う既存テーブルに対しては差分を報告するだけで何も変更しない。

名前は引用符付きで扱うため、大文字と小文字を区別する。Snowflake の接続設定と、
データベース・スキーマを参照できるロールが必要。実行時は CREATE TABLE または
ALTER TABLE の権限も必要になる。NUMBER、VARCHAR、BINARY、FLOAT、BOOLEAN、DATE、
TIME、３種類の TIMESTAMP、VARIANT、OBJECT、ARRAY に対応する。型・桁数・長さは
厳密に比較し、不一致があればすべての変更を止めて手動確認を促す。指定しなかった
既存列は残る。追加列は NULL を許可し、制約・デフォルト値、型変更、列削除、ビュー、
一時テーブルは対象外。

Snowflake の DDL は文ごとに確定するため、複数列の追加中に失敗した場合、先に成功
した列は残る。エラーには成功済みの件数を表示する。他の処理とスキーマ変更を調整し、
実行前にプレビューを再確認する。


## パイプラインからの一括ロード

`db-output` は通常、一時テーブルに行をまとめて INSERT する。大量データでは、
S3 外部ステージを指定すると、圧縮ファイルをアップロードして COPY で取り込む。

```toml
[[steps]]
name = "Load Snowflake"
type = "db-output"
url = "snowflake://"
table = "SALES.PUBLIC.ORDERS"
stage = "@SALES.PUBLIC.HOPPIN_STAGE/pipeline"
stage-url = "s3://my-bucket/hoppin/pipeline"
```

`stage-url` には外部ステージの URL とステージ内のフォルダーを合わせた S3 の
保存先を指定する。Snowflake ロールにはステージの参照・利用権限、AWS 認証情報には
そのフォルダーへのアップロード・削除権限が必要。Hoppin はアップロード前に両者の
参照先を照合し、実行ごとに専用フォルダーを作って COPY 成功後にファイルを削除する。
COPY が失敗した場合は調査用にファイルを残し、場所を表示する。一時テーブルへの
ロードが終わるまで更新先は変更しない。`stage` と `stage-url` は一緒に指定し、
変数も使用できる。現在は引用符なしのステージ名と S3 に対応し、フォルダー名には
英数字、`_`、`-`、`.` を使用できる。

### 届いた値の行を置き換える（`replace-by`）

```toml
[[steps]]
name = "Load Snowflake"
type = "db-output"
url = "snowflake://"
table = "SALES.PUBLIC.ORDERS"
replace-by = ["ORDER_DATE"]
```

1 つのトランザクションで、届いた行と同じ値をこれらの列に持つ更新先の行を削除してから、届いた行を追加する。届かなかった日の行は変わらない。`replace-by` の列に空（NULL）の値があると、何も変更せずに中止する。`mode`・`truncate` とは併用できない。

文字列の値は、[値と列の型](#値と列の型)のとおり列の型に変換する。

パイプライン出力は、更新先の列情報に従って JSON テキストを VARIANT・OBJECT・
ARRAY に、16 進テキストを BINARY に変換する。JSON の構文や配列・オブジェクトの
型が不正なら更新先を変更せずに中止するため、Snowflake ロールから更新先の列情報を
参照できる必要がある。現在のドライバーは配列の `undefined` を JSON の `null` に
変換し、JSON 内の無限大・NaN は拒否するため、これらは元のまま往復できない。

複数ファイルを指定件数で一括反映する手順は、[Snowflake 更新の移行ガイド](hop-snowflake-migration-safety.ja.md)を参照してください。

## 既存ステージからのCOPY

`snowflake-copy --min-rows N --json --file ファイル名 ... --execute` は、COPY結果を検査してからコミットする。指定ファイルの重複は接続前に拒否する。クエリID、各ファイルの一意な結果、正常な状態、読取行数と取込行数の一致、エラーなし、ファイルごとにN行以上を確認する。Snowflakeが返す保存先はステージのパスとファイル名の末尾で照合し、複数候補に一致する場合は停止する。ファイルの鮮度や予定行数との完全一致は確認しない。`--file` を省略した場合、予定していたファイルの欠落は検出できない。

JSONの `begin_failed`、`rollback_failed`、`commit_unknown` はそれぞれトランザクション開始、取消、確定の失敗を示す。`commit_unknown` は確定済みの可能性があるため、再実行前に更新先とクエリ履歴を確認する。COPYと取消の両方が失敗した場合は、両方のエラーと取得できたクエリIDを返す。

ファイルごとの予定件数を厳密に確認するには、すべての `--file` に対応する `--expected-rows ファイル名=件数` を指定する。例えば `--file a.csv --file b.csv --expected-rows a.csv=120 --expected-rows b.csv=80` とする。件数は1以上の整数とし、欠落・重複・対象外の指定は接続前に拒否する。一つでも件数が異なれば、合計が一致していてもCOPY全体をロールバックする。JSONには照合できたファイルごとの `expected_rows` と、件数不一致時の `unexpected_row_count` が入る。`--min-rows` も併用できる。ファイルの鮮度は確認せず、別のCOPY文やDELETE・UPDATEを同じトランザクションにまとめる機能ではない。
