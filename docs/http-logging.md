# Structured HTTP request logs

Set `HOPPIN_HTTP_LOG=json` before starting `hoppin serve` to emit one JSON request event per handled HTTP response to standard error:

```sh
HOPPIN_HTTP_LOG=json hoppin serve
```

The feature is disabled when the variable is unset or has a different value. Each event has `event: "http_request"`, a UTC `timestamp`, the HTTP `method`, the matched Axum `route` template, numeric `status`, and `duration_ms`. For example, `/api/pipeline/run/123?token=...` is recorded using the template `/api/pipeline/run/{id}`, not its concrete URL. An unmatched route is `unmatched`. Unrecognized HTTP methods are recorded as `OTHER`. The logger does not record request paths, query strings, headers, bodies, response bodies, or IP addresses. Other Hoppin messages on standard error are not necessarily JSON.

The duration runs from middleware entry until the response is produced; it does not measure a subsequent streaming body or an asynchronous pipeline run. Events are sent through a bounded queue of 1,024 entries to a background writer. If the queue is full, the log worker cannot start, standard error fails, or the process terminates before the queue drains, events may be lost. Log delivery never changes the HTTP response. These are best-effort operational logs, not an audit trail; run history remains separate. Normal operating-system permissions and log-collector controls still apply.
