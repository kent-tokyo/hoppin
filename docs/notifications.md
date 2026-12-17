# Webhook notifications on success and failure

English | [日本語](notifications.ja.md)

When a job ends, Hoppin POSTs its result as JSON to a webhook. Available on `hoppin replace --execute` (Snowflake) and `hoppin db load` (PostgreSQL / MySQL / MariaDB / SQLite). In a [workflow](workflows.md), a `notify` action posts a message to a webhook instead.

## Options

| Option | Sent on |
|---|---|
| `--notify URL` | success and failure |
| `--notify-success URL` | success only (repeatable) |
| `--notify-failure URL` | failure only (repeatable) |

To check the setup, `hoppin notify-test --notify URL --status failure` sends a sample notification.

## Payload

```json
{
  "text": "✅ Hoppin: monthly sales load succeeded | target SALES.PUBLIC.SALES_DETAIL | periods 202611 | skipped 202612 | 1234 rows",
  "hoppin": {
    "job": "monthly sales load",
    "status": "success",
    "load_id": "...",
    "target": "SALES.PUBLIC.SALES_DETAIL",
    "periods": "202611",
    "skipped_periods": ["202612"],
    "files": ["sales_detail_202611.xlsx"],
    "rows": 1234,
    "duration_ms": 5321
  }
}
```

- The `text` field lets Slack and Microsoft Teams incoming webhooks take the payload as it is.
- On failure, `status` is `"failure"` and `error` is set.
- Connection settings and passwords are never included. Logs show only the webhook's host name (webhook URLs contain tokens).

## Delivery

- 10-second timeout, up to 3 retries (4xx responses other than 429 are not retried).
- A failed notification never changes the job's result (exit code); the failure is printed to standard error.
