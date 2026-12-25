# 成功・失敗時の Webhook 通知

[English](notifications.md) | 日本語

ジョブの終了時に、結果を Webhook に JSON で POST する。`hoppin replace --execute`（Snowflake）と `hoppin db load`（PostgreSQL / MySQL / MariaDB / SQLite）で使える。[ワークフロー](workflows.ja.md) では、`notify` アクションで Webhook にメッセージを送る。

## 指定方法

| オプション | 送るタイミング |
|---|---|
| `--notify URL` | 成功・失敗の両方 |
| `--notify-success URL` | 成功時のみ（複数指定可） |
| `--notify-failure URL` | 失敗時のみ（複数指定可） |

設定の確認には `hoppin notify-test --notify URL --status failure` を使う（サンプルの通知を送る）。

## 送る内容

```json
{
  "text": "✅ Hoppin: 売上明細 月次取込 succeeded | target SALES.PUBLIC.売上明細 | periods 202611 | skipped 202612 | 1234 rows",
  "hoppin": {
    "job": "売上明細 月次取込",
    "status": "success",
    "load_id": "...",
    "target": "SALES.PUBLIC.売上明細",
    "periods": "202611",
    "skipped_periods": ["202612"],
    "files": ["売上明細表_202611.xlsx"],
    "rows": 1234,
    "duration_ms": 5321
  }
}
```

- `text` があるので、Slack / Microsoft Teams の Incoming Webhook にそのまま送れる。
- 失敗時は `status: "failure"` と `error` が入る。
- 接続情報やパスワードは含めない。ログには URL のホスト名だけを出す（Webhook URL 内のトークンを隠すため）。

## 送信の動き

- タイムアウト 10 秒、最大 3 回まで再送（4xx は 429 以外は再送しない）。
- 通知に失敗しても、ジョブ自体の結果（終了コード）は変えない。失敗は標準エラーに出す。

## スケジュール実行の失敗通知

`hoppin serve` の開始前に環境変数 `HOPPIN_SCHEDULE_FAILURE_WEBHOOK` に HTTP または HTTPS の Webhook URL を設定すると、スケジュール実行の失敗を通知します。そのサーバーで開始したすべてのスケジュールが対象で、停止中に過ぎた予定を再開後に実行した場合も含みます。URL はスケジュールや実行履歴には保存されません。未設定なら通知しません。

`hoppin serve` の停止で中断したスケジュール実行も、サーバーを次に起動したときに通知します。実行履歴には停止として残り、途中まで書き込んだ可能性があるので再実行はしません。スケジュール一覧には、中断と、前回の実行が終わらず飛ばした回数が表示されます。1 つの履歴ファイルを 2 台のサーバーで使う場合、後から起動した側が、もう一方で実行中のものを通知することがあります。

失敗、一部書き込み後の失敗、キャンセル時に、既存の `text` / `hoppin` 形式の JSON を送ります。スケジュール名、実行 ID（`load_id`）、結果、取得できる場合は実行時間を含みます。エラー本文、パラメーター、ファイル名、行データ、Webhook URL は含めません。実行スレッドが結果を返さず終了した場合も失敗として通知します。成功時と手動実行時は通知しません。

送信はベストエフォートです。最大 3 回試行し（429 以外の HTTP 4xx は再試行しません）、1 回のタイムアウトは 10 秒です。送信に失敗すると URL を含めずログに記録し、実行結果は変更しません。永続的な通知キューはないため、送信完了前にサーバーが停止すると通知されないことがあります。詳細な結果は実行履歴で確認してください。Webhook URL は秘密情報として扱い、サービスマネージャーで起動する場合はそのプロセスに環境変数を渡してください。
