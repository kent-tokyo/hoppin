# Server health and readiness

`hoppin serve` exposes two read-only endpoints:

- `GET /api/health` returns version and embedded-UI information while the HTTP server responds. It does not check storage.
- `GET /api/ready` reports whether the server can use its configured run-history store. For example, `curl -i http://127.0.0.1:4580/api/ready`.

Readiness returns `200 {"ready":true,"history":"ok"}` when the history store is open and a read query against the runs, schedules, and connections tables succeeds. With `--no-history`, it returns `200` with `history: "disabled"`; scheduled runs and saved connections are unavailable in that mode. When history is configured but could not be opened, the read fails, or a required table is missing, it returns `503` with `history: "unavailable"`. If a history connection cannot be obtained or the read does not finish within two seconds, it returns `503` with `history: "timeout"`. The response is not cached.

This is a bounded read check: it does **not** test whether the history DB is writable, whether an external database or file is reachable, whether a pipeline will succeed, or whether a scheduled run is currently active. Busy history operations can temporarily make the probe time out. Use `/api/health` to distinguish an unresponsive server from a history readiness failure. This does not implement graceful shutdown.

The endpoint follows the same Host restrictions as the rest of the web API; by default it is available on the loopback interface. These two endpoints answer without the access token. Restrict access if the server is deliberately exposed beyond the local computer.
