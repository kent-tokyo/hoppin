# データベース: PostgreSQL・MySQL・MariaDB・SQL Server・Oracle・SQLite

[English](databases.md) | 日本語

Hoppin は PostgreSQL・MySQL・MariaDB・SQL Server・Oracle・SQLite からの読み込みと、これらへの取り込みに対応する。実行計画と安全ルールは Snowflake と共通（`hoppin_core::sql`）。

| | PostgreSQL | MySQL | MariaDB | SQL Server | Oracle |
|---|---|---|---|---|---|
| URL | `postgres://user:pass@host:5432/db` | `mysql://user:pass@host:3306/db` | `mariadb://...` または `mysql://...` | `sqlserver://user:pass@host:1433/db` | `oracle://user:pass@host:1521/SERVICE` |
| CI でテストする版 | 17 | 8.4 | 11 | 2022 | 23ai Free |
| 識別子 | `"売上明細"` | `` `売上明細` `` | `` `売上明細` `` | `[売上明細]` | `"売上明細"`。`sales` → `"SALES"` |
| ステージ表 | `TEMPORARY`（スキーマ修飾なし） | `TEMPORARY`（同じデータベース） | MySQL と同じ | `#` 一時テーブル | グローバル一時表（取り込み後に削除） |

SQL Server（2016 以降、Azure SQL）: `mssql://` でもよい。URL のオプション: `trust_server_certificate=true`（自己署名証明書のサーバー。新規インストールや Docker イメージなど）、`encrypt=true|false|off`、`instance=NAME`。認証は SQL Server 認証（ユーザーとパスワード）のみ。テキストは常に Unicode で送る（`N'...'` リテラル、`nvarchar` パラメーター）ので、`nvarchar` 列にはそのまま入る。`varchar` 列は照合順序のコードページにある文字しか保持できず（ほかは `?` になる）、`hoppin db check --table` が報告する。`--create` はテキスト列を `nvarchar` で作る。トランザクションは `XACT_ABORT ON` で実行する。行は 2 万行ずつ 1 つの JSON パラメーターにまとめ、`OPENJSON` で読ませる（ローカルのサーバーで 100 万行約 8 秒）。

Oracle（19c 以降。CI は 23ai Free）: URL の最後はサービス名（`FREEPDB1`、`ORCLPDB1`）で、SID ではない。サーバーと直接通信する（Oracle Client のインストール不要）。`sales` や `sales_注文` のように引用符なしの小文字の名前は、Oracle が引用符なしの名前から作った表（`SALES`、`SALES_注文`）を指す。大文字小文字が混ざった名前（`Sales`）はそのまま使う。`--create` はテキスト列を `VARCHAR2(n CHAR)`（文字数単位なので日本語 20 文字が `VARCHAR2(20 CHAR)` に入る）、長いテキストを `CLOB`、数値を `NUMBER(p,s)` で作る。`hoppin db check` は `AL32UTF8` 以外のデータベース文字セットと、バイト単位の `VARCHAR2` 列を報告する。Oracle は空文字列を `NULL` として保存する。読み込んだ数値は宣言された小数桁を保つ（`NUMBER(14,2)` は `1234.50`）。行は 1 万行ずつ 1 回の配列 `INSERT` で送る（ローカルのサーバーで 100 万行約 21 秒）。

Oracle のタイムゾーン付き日時は、時差を付けた文字列として読む。`TIMESTAMP WITH TIME ZONE` は値ごとに保存された時差を保ち（`2026-12-26 17:00:00+09:00`。`Asia/Tokyo` などの地域名は時差になる）、`TIMESTAMP WITH LOCAL TIME ZONE` は UTC で読む（`2026-12-26 08:00:00+00:00`）。差分取り込みは、これらの値を指している時刻で比べる。取り込めるのはタイムゾーンを持つ列か文字列の列。タイムゾーンのない `TIMESTAMP` や `DATETIME` の列では取り込みが止まる（SQL Server の `datetime2` は時計の時刻を残して時差を捨てる）ので、クエリで変換する。例: `CAST(updated_at AT TIME ZONE 'Asia/Tokyo' AS TIMESTAMP) AS updated_at`。

SQLite: `sqlite://売上.db`（新規作成は `sqlite://売上.db?mode=rwc`）。毎 PR でテストする。`DECIMAL` を浮動小数点で保持するため、合計は小数 6 桁で照合し、倍精度浮動小数点で値が変わる金額（`99999999999999.99` は `…98` になる）はエラーにする。`VARCHAR` の長さは強制しない。

## 互換データベース

PostgreSQL か MySQL のプロトコルで接続するので、同じステップとコマンドが使える。CI ではテストしていない。

| データベース | URL | 制限 |
|---|---|---|
| CockroachDB | `cockroachdb://user:pass@host:26257/db` | 複数行の `INSERT` で取り込む（`COPY` は長い文字列や余分な小数桁をエラーなく切り捨てるため）。`lookback` 付きの差分取り込みと復旧は未確認 |
| YugabyteDB | `yugabytedb://user:pass@host:5433/db` | 基本の取り込みと差分取り込みで問題は見つかっていない |
| TiDB | `tidb://user:pass@host:4000/db` | 一度だけ適用する必要がある差分取り込み（`lookback`、照合）は非対応 |

パスワードをシェル履歴に残さないよう、URL は `HOPPIN_DB_URL` に入れられる。

## コマンド

```sh
export HOPPIN_DB_URL='mysql://loader:secret@db.example:3306/sales'
hoppin db check --table 売上明細          # CJK とトランザクションの確認。問題があれば終了コード 1
hoppin db export --table 売上明細 -o 売上明細.csv --bom   # Excel で文字化けしない UTF-8 CSV
hoppin db export --query 'SELECT * FROM 売上明細 WHERE 対象月 = 202611'
```

CSV ファイルの取り込みは `hoppin db load`。期間指定の洗い替えは `hoppin replace` と同じオプション（`--period`、`--on-missing`、`--sum-columns`、`--skip-unchanged`、`--notify` など）を使い、`--mode append` はすべての行を追記する。`--execute` なしでは、その DB の SQL で実行計画を表示するだけ:

```sh
hoppin db load --table 売上明細 --month-column 対象月 --columns 対象月,売上日,店舗,金額 \
  --sum-columns 金額 --period this-month,last-month --execute 売上明細表_*.csv
hoppin db load --mode append --table 売上明細 --columns 対象月,売上日,店舗,金額 --execute 追加分.csv
```

取込履歴テーブルは既定で対象と同じ場所の `hoppin_load_history`。ファイル名、SHA-256、対象月、件数、結果を記録する。

値は登録先の列の型に合わせて変換してから登録する（型は `information_schema`、SQLite は `pragma_table_info` から取得）:

| 列の型 | 受け付ける値 | 取り込みを中止する値 |
|---|---|---|
| `DECIMAL(p,s)` / `NUMERIC` | `1,234.00`、`▲234`、`△5`、`(234)`、`¥1,234`、`1234-` | 数値でない文字列、小数桁が `s` を超える（`1.005` を `DECIMAL(16,2)` へ。PostgreSQL と MySQL は丸めてしまう）、整数部が `p - s` 桁を超える |
| 整数型 | 同上（小数部なし） | `1.5` |
| `DATE` / `DATETIME` / `TIMESTAMP` | `2026-11-04`、`2026/11/04`、`20261104`、`2026年11月4日`、`令和8年11月4日`、`R8.11.4` | それ以外、秒の小数桁が列の精度を超える（MySQL の `DATETIME` へ `23:59:59.7` を入れると丸められて翌日になる。SQL Server の `datetime2` は検査せず丸められる） |
| 文字列などその他 | そのまま（`0001` の先頭ゼロも保持） | — |

エラーにはファイル・行・列が表示され、この時点ではまだ何も変更されていない。CSV の値は全桁を有効とし、スケールを超える末尾のゼロだけを除く（`12345678901234.560` → `12345678901234.56`）。それ以外に丸めが必要な値（`12345678901234.567`、`0.30000000000000004`）はエラーにする。Excel の数値セルは Excel の表示どおり（有効数字 15 桁）に読む。CSV の読み方は `--encoding ENC` と `--null VALUE`（複数指定可）で指定できる。

## データベース間のコピー

`hoppin db copy` は、あるデータベースのテーブルまたはクエリ結果を、別のデータベースへ 1 つのトランザクションでコピーする（PostgreSQL には `COPY` を使う）。`--create` を付けると、コピー先にテーブルがない場合は、コピー先に合わせた型で作成する。`NUMERIC(14,2)` は正確なまま、`VARCHAR(20)` は長さを保ち、MySQL のテーブルは `utf8mb4` とバイナリ照合順序（ハとパを区別する）にし、`--keys` を主キーにする。`--query` の場合は結果の型しか分からないため、小数は精度なし（`NUMERIC`、MySQL では `DECIMAL(65,30)`）で作成する。型を保つには `--table` でコピーする。

```sh
export HOPPIN_DB_FROM_URL='mysql://etl:secret@shop:3306/shop'
export HOPPIN_DB_TO_URL='postgres://etl:secret@dwh:5432/dwh'
hoppin db copy --table 注文 --to-table raw.注文 --create --keys 注文番号
# 以後は毎時: 前回以降に変わった行だけをキーで反映
hoppin db copy --table 注文 --to-table raw.注文 --mode upsert --keys 注文番号 \
  --incremental 更新日時 --state 注文.state.json
```

`--truncate`、`--mode upsert|update|delete`、`--keys`、`--update`、`--incremental` は、パイプラインの `db-input` / `db-output` ステップと同じ動作をする（[パイプライン](pipelines.ja.md) を参照）。`--full` を付けると一度だけ全件を読む。同じマシン上の MySQL 8.0 から PostgreSQL 16 への 100 万行のコピーは約 4 秒。

PostgreSQL・SQLite・MySQL の対応構成では、中断したパイプラインの追加書き込みや増分取り込みを再開できます。[データベース復旧ガイド](recoverable-runs.md)（英語）と [Web UI での除外行の再投入手順](recoverable-runs.ja.md)を参照してください。

## 期間指定の洗い替え

どの DB でも同じ手順:

1. 取込履歴テーブルを `CREATE TABLE IF NOT EXISTS` で作成。
2. MySQL / MariaDB のみ: 対象が InnoDB でなければ中止（MyISAM は失敗した DELETE を戻せない）。
3. 対象と同じ形の一時ステージ表を作り、元データを投入。
4. 指定月以外の行がある、または指定月の行がない場合は中止。
5. `--sum-columns` の各列について、ステージの合計が元ファイルから Hoppin が厳密に計算した合計（128 ビット十進数。浮動小数点は使わない）と違えば中止。
6. 1 トランザクションで: 指定月を `DELETE`、ステージから `INSERT`、件数と合計を照合、履歴を記録して `COMMIT`。途中で失敗したらロールバックし、履歴に `failed` として残す。

## Hoppin が対処する CJK の落とし穴

- **MySQL の `utf8` は `utf8mb3`**: 𠮷（吉野家の「吉」）、𩸽、CJK 拡張 B の人名漢字、絵文字などの 4 バイト文字を保存できない。Hoppin は常に `utf8mb4` で通信し、`hoppin db check` は `utf8mb4` でない列を一覧する。
- **黙った切り捨て**: strict モードでない MySQL は 21 文字の名前を `VARCHAR(20)` に切り詰め、𠮷 を `?` にして警告だけ出す。Hoppin は自分のセッションで strict モードを有効にするので、これらはエラーになりロールバックされる。
- **ゆるい照合順序**: `utf8mb4_0900_ai_ci`（MySQL の既定）、`utf8mb4_uca1400_ai_ci`（MariaDB の既定）、`utf8mb4_unicode_ci` では ハ = パ、あ = ア、ｱ = ア が等しい。MySQL の `general_ci` / `unicode_ci` では 🍣 = 🍺（いわゆる寿司ビール問題）。期間指定の洗い替えは `YYYYMM` の数字で比較するので影響しないが、日本語の UNIQUE キーや検索は影響を受ける。完全一致が必要な列は `utf8mb4_bin`（MySQL なら `utf8mb4_ja_0900_as_cs_ks`）を使う。
- **PostgreSQL のエンコーディング**: `SQL_ASCII` のデータベースはどんなバイト列も受け入れるため、Shift_JIS と UTF-8 の混在に気づけない。`EUC_JP` は韓国語や 𠮷 を保存できない。`hoppin db check` はどちらも警告する。
- **SQLite の列の型**: 1 つの列に数値と文字列が混在でき、`1` と `'1'` は別の値として比較される。`hoppin db check --table` はそういう列を一覧にする。
- **識別子の長さ**: PostgreSQL は 63 バイト（日本語 21 文字）、MySQL は 64 文字まで。ステージ表は短いハッシュ名を使うので、長い日本語テーブル名でも動く。
- **文字列リテラル**: PostgreSQL はバックスラッシュをそのまま保持し（`C:\data\売上.csv`）、MySQL は二重にする。Hoppin は `standard_conforming_strings = on` を設定し、MySQL の `NO_BACKSLASH_ESCAPES` を外すので、常に正しく引用される。

## 読み込み

バイナリ列（`BLOB`、`VARBINARY`、`bytea`）は `0x...` の文字列として読み、書き込むときはバイト列に戻すので、コピーで変わらない。中に入った文字列を読むときは、クエリで cast する。MySQL の `BIT` は数値として読む。

`NUMERIC` / `DECIMAL` は正確な桁のまま（浮動小数点にしない）、`DATE` / `TIMESTAMP` / `DATETIME` は日付になり、それ以外（`TIMESTAMPTZ`、`JSON`、`UUID` など）は DB 自身の文字列表現のまま保持する。MySQL の `0000-00-00` や PostgreSQL の `infinity` のように型に合わない値も、捨てずに文字列として残す。
