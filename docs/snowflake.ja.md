# Snowflake への接続と実行

`hoppin replace … --execute` は、期間指定の洗い替え計画（[period-replace.ja.md](period-replace.ja.md)）を Snowflake で実行する。`--execute` を付けない場合は SQL を表示するだけ（ドライラン）。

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

認証は キーペア → OAuth → パスワード の順に、設定されているものを使う。

## 必要な権限

ロールに次の権限が必要:

- ウェアハウスの `USAGE`
- データベース・スキーマの `USAGE`、スキーマでの `CREATE TABLE`（一時テーブル・取込履歴テーブル用）
- 対象テーブルの `SELECT`・`INSERT`・`DELETE`

## 実行の流れ

1. 取込履歴テーブルが無ければ作成
2. 一時テーブル（対象テーブルと同じ形）を作成し、CSV の行をバッチ `INSERT` で投入
3. 検査（期間外の行・行の無い月）。0 件でなければ中止（対象テーブルは変更しない）
4. トランザクション: 指定月を `DELETE` → 一時テーブルから `INSERT` → **件数と `--sum-columns` の合計を突合** → 取込履歴に記録 → `COMMIT`
5. 途中で失敗したら `ROLLBACK` し、取込履歴に `status = 'failed'` とエラー内容を記録
6. `--notify` などを指定していれば、結果を Webhook で通知

CSV はヘッダー行の列名で `--columns` と対応づける（列の順序は問わない）。読めない行が 1 行でもあれば中止する。

## 再実行の管理（`--skip-unchanged`）

取込履歴には、読み込んだ各ファイルの SHA-256（`source_hashes`）も記録する。`--skip-unchanged` を付けると、実行前に取込履歴を見て、対象テーブルへの**直近の成功した取込**が同じ月・同じ内容のファイルだった場合は何もせずに終了する（成功として通知され、`unchanged: true` が付く）。

- ファイルの中身が 1 バイトでも変われば通常どおり洗い替えする
- 直近の成功取込が別の月の組み合わせ（例: 年指定の取込）だった場合も洗い替えする
- 失敗した取込は比較対象にならない（失敗の後は必ず再実行される）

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

## 現時点の制限

- 入力は CSV / TSV / TXT のみ（Excel は 0.2.0 で対応予定）
- ステージは一時テーブルへのバッチ `INSERT`。大容量向けの `PUT` + `COPY INTO` 経路は今後追加
