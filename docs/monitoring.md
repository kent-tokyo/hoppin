# Monitoring server runs

`hoppin serve` exposes `GET /metrics` in the Prometheus text exposition format. It reports runs started by the web server, including scheduled runs and retries:

- `hoppin_runs_started_total`: runs started since this process started.
- `hoppin_runs_active`: runs currently active.
- `hoppin_runs_finished_total{outcome="..."}`: completed runs, classified as `ok`, `failed`, `partial`, `cancelled`, or `interrupted` (the run thread ended without reporting a result).

These counters are process-local and reset when the server restarts. They do not include CLI or Python runs, historical runs loaded from storage, previews, or debug sessions. Counters and gauge are read independently, so a scrape concurrent with a run starting or finishing can briefly observe a transition. A cancelled run is counted as cancelled even when some workflow actions have already written output; consult the run history for details. No pipeline names, parameters, errors, or data values are included.

The endpoint follows the same Host restrictions as the rest of the web API. By default, scrape it from the local machine using a loopback address; if remote access is deliberately enabled, restrict access to the server appropriately. When the server asks for an access token (see the README), the scraper sends it as `Authorization: Bearer <token>`; set `HOPPIN_SERVE_TOKEN` so that it stays the same. Once `hoppin serve` has [users](users.md), the endpoint needs an administrator's session and the token is not accepted.
