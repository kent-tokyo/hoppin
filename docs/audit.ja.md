# 監査ログ

`hoppin serve` は、誰が何を変更し、何を開始したかを記録します。サインイン（失敗を含む）、実行の開始と停止、定義の保存・移動・タグ変更・復元、スケジュール、接続、ユーザーとロールの変更です。閲覧、チェック、プレビューは記録しません。

**その他 → 監査ログ** で、ユーザーやファイルを検索したり、該当分を CSV でダウンロードしたりできます。[ユーザー管理](users.ja.md)を使っている場合は、管理者だけが使えます。

- 1 件ごとに日時、ユーザー、操作、対象のファイル名または名前、完了か拒否かを記録します。リクエストの本文、パスワード、トークンは保存しません。
- 履歴ファイル（`.hoppin/history.sqlite`）に 400 日間残ります。`hoppin serve --no-history` では記録されません。
- ほかの場所でのファイル編集とスケジュール実行は記録しません（スケジュール実行は実行履歴にあります）。
- 改ざんを防ぐ仕組みはありません。履歴ファイルに書き込める人は内容を変えられます。

## コマンド

何かを変更または開始するコマンドも記録します。実行したフォルダの履歴ファイルに残し（`users` と `service` は `--folder` のフォルダ）、そのフォルダに `.hoppin` がある場合だけ記録します。

- `run`、`users add|password|remove|off`、`service install|uninstall`、`mcp review`
- `db load|copy`、`hop import`、`kettle import`
- `--execute` を付けた `replace`、`snowflake-copy`、`snowflake-schema`、`rejects`

1 件には、OS のユーザー名、コマンド、対象のファイル・テーブル・ユーザー名が入ります。パラメータや接続先などの値は保存しません。ドライラン、チェック、ヘルプは記録しません。`hoppin mcp` と Python パッケージの操作は記録しません。

## 外部へ送る

フォルダの外にも控えを残すには、`hoppin serve` の起動前やコマンドの実行前に、次の片方または両方を設定します。

- `HOPPIN_AUDIT_JSONL=/var/log/hoppin-audit.jsonl`: 1 行に 1 件の JSON を追記します。
- `HOPPIN_AUDIT_WEBHOOK=https://…`: 1 件ごとに JSON を POST します。

```json
{"time":"2026-12-26T01:02:03.456Z","user":"kim","method":"POST","route":"/api/schedules","target":"nightly","status":200,"source":"web"}
```

`source` は `web` か `cli` です。`--no-history` でも送ります。ファイルや Webhook への送信に失敗した場合は標準エラーに出し、操作は止めません。Webhook は 3 回まで（コマンドは 2 回まで）試し、あとで再送はしません。欠落が許されない場合はファイルを使ってください。
