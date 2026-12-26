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

## Scheduled run failures

To receive failure notifications from `hoppin serve`, set the environment variable `HOPPIN_SCHEDULE_FAILURE_WEBHOOK` to an HTTP or HTTPS webhook URL before starting the server. This setting applies to every schedule started by that server, including missed schedules caught up after a restart. It is not stored in the schedule or run history. Leave it unset to disable notifications.

A schedule can also set time limits: "Must finish by" a time of day (the first such time after the scheduled start) and "Must finish within" a number of minutes from the actual start. With both, the earlier one counts. A run that has not finished by then is shown in the schedule list and sent to the same webhook once, while it is still running or right after it ended late. The list keeps the warning until a later run finishes in time or the schedule is saved again. Limits are checked about every 15 seconds while `hoppin serve` runs. A start that never happened is not an overrun; missed starts are reported separately in the list.

**Expected delays.** With at least three finished runs of a schedule, the list says when the next or current run should end, going by how long past runs took, and warns when that is after its limit or when the newest runs have become much slower. A run that starts although runs usually take longer than the limit allows is also reported to the webhook at its start. It is an estimate from past runs only.

**Running an interrupted job again.** Nothing is run again by itself, because part of it may already be written. In the run history, "Run again" first says that the run did not finish and names the tables the same rows would be added to.

A scheduled run that was cut off because `hoppin serve` stopped is also reported, when the server is started again. It stays in the run history as stopped and is not run again, because part of it may already be written. The schedule list shows it, together with the starts skipped because the previous run was still going. With two servers on one history file, a server that starts can report a run the other one is still doing.

A failed, partially written, or cancelled scheduled run sends the existing `text` / `hoppin` JSON payload. The schedule name, run ID (`load_id`), status, and, when available, duration are included. The problem message, parameters, file names, row data, and webhook URL are not included. A worker that ends without returning a result also sends a failure notification. Successful runs and manually started runs do not send one.

Delivery is best effort: it is attempted up to three times (except non-429 HTTP 4xx responses), with a 10-second timeout per attempt. Delivery failure is logged without the URL and does not alter the run result. There is no durable notification queue: stopping the server before delivery completes can lose a notification. Run history remains the source for detailed results. Protect the webhook URL as a secret and ensure the server process inherits it; service managers need it in their own environment.
