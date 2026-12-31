# Workflows

A workflow runs actions in order: pipelines, child workflows, SQL statements and file operations. It is the counterpart of an Apache Hop workflow (`.hwf`). A workflow file is TOML with `[[actions]]` and `[[hops]]`; `hoppin run` recognises it by its `actions`.

```toml
name = "monthly"

[parameters]
YM = "202611"

[[actions]]
name = "check file"
type = "file-exists"
file = "inbox/sales_${YM}.csv"

[[actions]]
name = "load"
type = "pipeline"
file = "load.toml"
params = { YM = "${YM}" }

[[actions]]
name = "archive"
type = "move-files"
files = "inbox/sales_*.csv"
to = "done"

[[actions]]
name = "no file"
type = "fail"
message = "sales_${YM}.csv is missing"

[[hops]]
from = "check file"
to = "load"

[[hops]]
from = "load"
to = "archive"

[[hops]]
from = "check file"
to = "no file"
when = "failure"
```

```sh
hoppin run monthly.toml --param YM=202612
hoppin run monthly.toml --check   # read the workflow and every pipeline it runs, run nothing
```

`--check` also warns about likely mistakes, such as a failure that the result hides; see [Design check](design-check.md).

## How a workflow runs

- It starts at the actions that no hop leads to, in file order.
- After an action, the hops from it are followed in file order: `when = "success"` (the default) if the action succeeded, `"failure"` if it failed, `"always"` either way. The next action runs only after the previous branch has finished, unless the action has `parallel = true`: then its branches run at the same time, the workflow waits for all of them, and the result is a success only if every branch succeeded.
- The workflow's result is the result of the last action that ran. A failed action with a `failure` hop is therefore handled: if the actions on that route succeed, so does the workflow.
- `success` and `fail` actions stop the workflow at once with that result.
- `hoppin run` prints one line per action and exits with 0 on success and 1 on failure. With `--json` it prints the result as JSON: `ok`, `status`, and each action's `name`, `type`, `ok`, `message` and `seconds`.

## SFTP folders

`sftp-put` sends regular files from `local` to `remote`; `sftp-get` downloads them in the other direction. `pattern` is a regular expression matched against the entire file name, defaulting to `.*`. Both use the configured `known_hosts`; set `HOPPIN_SFTP_KNOWN_HOSTS` when it is elsewhere. Sign in with `HOPPIN_SFTP_KEY` or `HOPPIN_SFTP_PASSWORD`, or set `password` to a variable reference such as `${SFTP_PASSWORD}`. A literal password in the action is rejected.

```toml
[[actions]]
name = "send files"
type = "sftp-put"
host = "${SFTP_HOST}"
port = "22"
user = "${SFTP_USER}"
remote = "/upload"
local = "export"
pattern = '.*\.csv'
create-target = true
preserve-time = true
fail-if-empty = true
```

`create-target` creates the destination folder, `preserve-time` preserves modification times to SFTP's one-second precision, and `fail-if-empty` fails when no file matches. Transfers commit each file separately: a later failure may leave earlier files transferred. Subfolders and symbolic links are skipped. Existing remote files are replaced atomically when the server supports that operation; otherwise an unsupported replacement fails without deleting the existing file.

## Actions

Every action has a `name`, a `type` and an optional `note`. Any action can also have `retries = N` (try again up to N times when it fails), `retry-wait = SECONDS` (wait between tries) and `parallel = true` (see above). Relative paths are relative to the workflow file.

| Type | Keys | What it does |
|---|---|---|
| `pipeline` | `file`, `params` | Runs a pipeline definition. Fails if the pipeline fails. Rows its `to-result` steps hand on go to the next pipeline's `from-result` steps. |
| `pipeline-each-row` | `file`, `params`, `row-params` (parameter = result column) | Runs a pipeline or a workflow once for each result row, one after another, with that row as its `from-result` rows. With no rows it does not run. |
| `workflow` | `file`, `params` | Runs a child workflow. |
| `sql` | `url`; `sql` or `file` (a `.sql` file read when the action runs; `${...}` is replaced in it too) | Runs SQL on a database. |
| `snowflake-warehouse` | `warehouse`, `operation`; `size` for resize; `connection` | Shows status or manages a Snowflake warehouse. |
| `file-exists` | `file` | Succeeds if the file exists (`*` and `?` allowed in the file name). |
| `file-fresh` | `file`, `max-age`; `allow-missing` | Succeeds if the file was changed less than `max-age` ago: `"90s"`, `"30m"`, `"24h"`, `"2d"` or `"1d12h"`. With `*` or `?` in the file name, or a folder, the newest file counts. A missing file fails; with `allow-missing = true` it follows `when = "missing"` hops instead. Local files only. See [Notify when a file is old](#notify-when-a-file-is-old). |
| `folder-empty` | `folder`, `regex` (optional), `subfolders` (default `false`) | Succeeds if no regular file matches the whole-name regex. Empty subfolders do not count; symbolic links and remote folders are unsupported. |
| `file-metrics` | `source`, `metric` (`count` or `size`), `is`, `value`, optional `regex`, `subfolders`, `scale` (`bytes`, `kbytes`, `mbytes`, `gbytes`) | Compares the number or total bytes of matching local files. A direct file ignores `regex`; folders are searched optionally recursively. Missing files and symbolic links fail. |
| `copy-files` | `files`, `to`, `if-exists`, `subfolders`, `to-file` | Copies the matching files into the folder `to`. When a file of the same name is there: `if-exists = "fail"` (default), `"overwrite"`, `"skip"` or `"rename"` (`name_1.csv`, ...); `overwrite = true` is short for `"overwrite"`. `subfolders = true` also copies matching files in folders below, into the same folders below `to`. `to-file = true`: `to` is the target file name (one file must match). |
| `move-files` | the same | Moves the matching files, with the same settings. |
| `delete-files` | `files`, `subfolders` | Deletes the matching files; with `subfolders = true`, also in the folders below. |
| `create-folder` | `folder` | Creates a folder (and its parents). |
| `log` | `text` | Writes the text to the output. |
| `wait` | `seconds` | Waits. |
| `notify` | `url`, `text` | Posts `{"text": ..., "workflow": ...}` to a webhook (Slack, Teams, or your own). Fails if the webhook cannot be reached or answers with an error, so a failure hop can handle it. |
| `mail` | `server`, `from`, `to`; `port`, `security` (`starttls`, the default, `tls` or `none`), `user`, `password`, `from-name`, `cc`, `bcc`, `reply-to`, `subject`, `body`, `html`, `date` | Sends one e-mail over SMTP. Several addresses are separated by spaces or commas; `date = true` adds `Message date: ...` under the body. Keep the password in a variable (`${MAIL_PASSWORD}`). No attachments. |
| `delete-folder` | `folder` | Deletes the folder and everything in it. A folder that does not exist is a success. |
| `compare-files` | `file`, `other` | Succeeds when the two files have the same bytes. |
| `create-file` | `file`; `fail-if-exists` | Creates an empty file. An existing file is kept, or fails the action with `fail-if-exists = true`. |
| `write-file` | `file`, `text`; `append` | Writes `text` (UTF-8, `${...}` filled in) to the file, creating its folder; `append = true` adds to the end. |
| `set-variables` | `values` | `values = { YM = "202612" }`: sets values for the actions after it, and for the pipelines and workflows they run (for the parameters those declare, and for the `${NAME}`s a pipeline uses without declaring them). |
| `check` | `value`, `is`; `to`, `as` | Succeeds when `value` (usually `"${COUNT}"`) compares with `to` as `is` says: `equal`, `not-equal`, `less`, `less-or-equal`, `greater`, `greater-or-equal`, `contains`, `not-contains`, `starts-with`, `ends-with`, `empty`, `not-empty`, `in`, `not-in` (`to` is a comma-separated list). `as = "number"` compares as numbers (otherwise as numbers when both are numbers, else as text). |
| `row-count` | `url`, `table` or `query`; `is`, `to` | Counts the rows and compares the count with `to` (default 0) as `is` says (default `greater`: succeeds when there are rows). |
| `check-db` | `url` or `urls` | Succeeds when every connection opens. |
| `check-table` | `url`; `table` or `query`; `where`; `min-rows`, `max-rows`, `max-decrease`, `max-increase` (percent); `column` with `max-age`, `time-zone`; `result-variable` | Succeeds while the row count, its change since the last run and the newest date in `column` are within the limits; with none given, fails when the table is empty. See [Watching a table](#watching-a-table). |
| `check-system` | `max-cpu`, `max-memory`, `max-disk` (percent); `folder`, `seconds`, `result-variable` | Succeeds while the computer running Hoppin is below every limit given; with no limit given, all three are checked at 90. CPU use is averaged over `seconds` (default 10). `max-disk` checks the disk that holds `folder` (default: the workflow's folder). `result-variable` names a value that gets the measured numbers, for a later `notify`. See [Notify when the computer is overloaded](#notify-when-the-computer-is-overloaded). |
| `run-tests` | `file` or `files` | Runs [pipeline tests](tests.md); succeeds when every test passes, and the message lists what failed. |
| `shell` | `command`, or `program` and `arguments`; `folder`, `timeout` (seconds), `encoding` | Runs a command, program or batch file; see [Running programs](#running-programs). `command` runs with `sh -c` (Linux, macOS) or `cmd /C` (Windows) in `folder` (default: the workflow's folder); succeeds when it exits with 0. The workflow's values are filled in for `${NAME}` and passed as environment variables; other `${...}` stay for the shell. The last lines of standard error are shown when it fails. |
| `success` | | Ends the workflow successfully. |
| `download` | `url`, `file`; `headers` (`{ Accept = "text/csv" }`), `append`, `proxy` (`http://host:port`; otherwise `HTTP_PROXY` / `HTTPS_PROXY`), `insecure` (accept any certificate, for test servers) | Saves what the URL answers (HTTP GET) to the file. An answer other than 2xx fails. |
| `check-site` | `url` or `urls`; `status` (`200` or `"200, 401"`), `cert-days` (default 14), `timeout` (seconds, default 30), `result-variable` | Succeeds when every site answers with the expected HTTP status and its certificate is trusted and has at least `cert-days` days left. See [Watching web sites](#watching-web-sites). |
| `repeat` | `file`, `params`; `until`, `until-value`, `wait` (seconds between runs), `max` (default 10,000) | Runs a pipeline or workflow again and again. It stops, as a success, after a run in which an `end-repeat` action ran or in which `until` got a value (equal to `until-value` when given); a failed run fails it, and so does reaching `max`. |
| `end-repeat` | | Tells the `repeat` action that runs this workflow to stop after this run. |
| `join` | | Where parallel branches meet: waits until every branch is done, then goes on once. It succeeds when each action with a hop into it reached it (a branch whose action failed with a `success` hop makes it fail). |
| `fail` | `message` | Ends the workflow with a failure and the message. |

`files` takes a path whose last part may contain `*` and `?`, such as `inbox/sales_*.csv`, or a folder (the files in it).

## Running programs

A `shell` action runs a program or a Windows batch file, on a schedule too when the workflow has one:

```toml
[[actions]]
name = "nightly"
type = "shell"
program = 'C:\jobs\nightly.bat'
arguments = ["202612"]
folder = 'C:\jobs'
timeout = 1800
```

`timeout` is a number of seconds (or a parameter, `"${LIMIT}"`). When it passes, Hoppin stops the program and every program it started, the action fails, and the message shows the last lines of its output. Without `timeout` there is no limit. Cancelling the run stops the program in the same way. A program left running in the background after `program` itself has ended is not stopped; the exit code of `program` decides. On Linux and macOS, a program that has detached itself from the one that started it is not stopped either.

Output is read as UTF-8 where it is UTF-8. Other lines are read in the code page of the Windows console (CP932 on Japanese Windows) or, on Linux and macOS, in the encoding they look like. Set `encoding` (`"cp932"`, `"utf-16le"`, ...) when that guess is wrong; it then applies to all of the output.

Programs get no keyboard input. One that shows a window or waits for a click can wait forever, so give it a `timeout`.

## Notify when a file is old

`file-fresh` fails when a file has not been changed for `max-age` or longer. A `failure` hop from it to `notify` sends a webhook:

```toml
name = "watch sales.csv"

[[actions]]
name = "updated?"
type = "file-fresh"
file = "/data/inbox/sales.csv"
max-age = "24h"

[[actions]]
name = "tell"
type = "notify"
url = "${WEBHOOK_URL}"
text = "sales.csv is missing or has not been updated for 24 hours"

[[hops]]
from = "updated?"
to = "tell"
when = "failure"
```

Run it on a schedule from the web UI or with cron. Every check that finds the file old sends a notification.

## Watching web sites

A `check-site` action fails when a site is down, answers with another status, or has a certificate that is about to expire. A failure hop to `notify` tells a webhook:

```toml
name = "watch sites"

[parameters]
WEBHOOK_URL = ""

[[actions]]
name = "check"
type = "check-site"
urls = ["https://example.com/", "https://shop.example.com/health"]
cert-days = 30
result-variable = "RESULT"
retries = 2
retry-wait = 10

[[actions]]
name = "tell"
type = "notify"
url = "${WEBHOOK_URL}"
text = "${RESULT}"

[[hops]]
from = "check"
to = "tell"
when = "failure"
```

Run it on a schedule: from the web editor (**Schedules**, while `hoppin serve` is running), or with cron or Task Scheduler and `hoppin run`.

- `status`: without it, any 2xx answer is fine and redirects are followed. With a 3xx status in it, redirects are not followed.
- `cert-days`: the action fails when the certificate has fewer days left; `0` fails only once it has expired. The certificate checked is the one of the host in the URL, not of a host it redirects to. An expired certificate, one for another host name and one from an authority that is not public (a self-signed one, a company's own) always fail.
- `result-variable`: gets the message, so that later actions can use it as `${RESULT}`. On failure it lists only the sites with a problem, for example `https://example.com/: the certificate expires on 2027-01-10 (9 days left)`. Dates are in UTC.
- Every run that finds a problem sends the message again.
- `HTTP_PROXY` / `HTTPS_PROXY` / `NO_PROXY` are followed. Certificates can be checked only through an `http://` proxy.

## Watching a table

`check-table` looks at a table after it should have been loaded: how many rows it has, how that changed since the last run, and how old its newest date is. A `failure` hop to `notify` sends what it found:

```toml
name = "watch sales"

[parameters]
DWH_URL = ""
WEBHOOK_URL = ""

[[actions]]
name = "sales"
type = "check-table"
url = "${DWH_URL}"
table = "sales"
min-rows = 1000
max-decrease = 30
column = "updated_at"
max-age = "24h"
time-zone = "Asia/Tokyo"
result-variable = "RESULT"

[[actions]]
name = "tell"
type = "notify"
url = "${WEBHOOK_URL}"
text = "${RESULT}"

[[hops]]
from = "sales"
to = "tell"
when = "failure"
```

The message reads, for example, `sales: 612 rows (1,040 the run before, -41.2%); newest updated_at 2026-12-25 09:00:00, 1d 2h ago: fewer than min-rows 1,000, fell by more than max-decrease 30%, older than max-age 1d`.

- PostgreSQL, MySQL, MariaDB, SQLite, SQL Server, Oracle and Snowflake (`snowflake://`). Write `table` and `column` as the database stores them; in Snowflake that is usually upper case. Snowflake is tested against mocks only.
- `where` looks only at the rows it is true for, both for the count and for the newest date, for example `where = "region = 'east'"`. It is SQL of that database, put into the query as written after `${...}` is filled in, so do not fill it with values from outside. The run before is matched by the condition as written.
- `query` counts the rows of a `SELECT` instead of a table, for example the rows of one day.
- `max-decrease` and `max-increase` compare with the count of the last run that used the same connection, table and query (the query as written, before `${...}` is filled in). The first run has nothing to compare with and passes. A run that fails still counts, so a sudden change is reported once; use `min-rows` to be told on every run while rows are missing. The counts are kept in `.hoppin/table-checks.json` next to the workflow, without passwords. Retries within a run compare with the same earlier run.
- `max-age` takes `"90s"`, `"30m"`, `"24h"`, `"2d"` or `"1d12h"`. A value with no zone is read in `time-zone` (a name such as `Asia/Tokyo`, `UTC`, or `+09:00`), or in the zone of the computer running Hoppin. SQLite's `CURRENT_TIMESTAMP` writes UTC, so set `time-zone = "UTC"` for it. A date without a time counts to the end of that day. Text that is not a date or a time, a column with no value, and a date more than a day ahead all fail.

## Notify when the computer is overloaded

`check-system` fails when CPU, memory or disk use reaches its limit. A `failure` hop from it to `notify` sends a webhook with the measured numbers:

```toml
name = "watch this computer"

[[actions]]
name = "load"
type = "check-system"
max-cpu = 90
max-memory = 90
max-disk = 85
seconds = 30
result-variable = "STATUS"

[[actions]]
name = "tell"
type = "notify"
url = "${WEBHOOK_URL}"
text = "High load: ${STATUS}"

[[hops]]
from = "load"
to = "tell"
when = "failure"
```

The message reads, for example, `High load: CPU 97.2% (limit 90%), memory 41.0%, disk 62.3%`. Run it on a schedule from the web UI or with cron. Every check that finds a limit reached sends a notification. With `retries = 2` and `retry-wait = 60` on `load`, it is sent only when three checks in a row fail.

In a container, CPU and memory are those of the host, not the container's own limits. Disk space reserved for the system counts as used.

## Parameters

`${NAME}` in any value is replaced, as in [pipelines](pipelines.md#parameters): `--param NAME=VALUE`, then the environment variable `NAME`, then `--env-file`, then the default under `[parameters]`; `${NAME:-text}` gives a fallback. An unknown `--param` is an error that suggests the closest name. `hoppin vars monthly.toml` shows every value and where it came from.

A pipeline or workflow action waits for its child by default. Set `wait = false` to continue after starting it, or `timeout-ms = "500"` to request cancellation after 500 ms and follow the failure branch once the child has stopped. A timeout may use a parameter, such as `"${TIMEOUT}"`. Cancellation is cooperative: an action or connector that does not check the cancellation flag may finish before stopping. A detached child can keep running while the host process remains alive; its result and errors are not returned to the parent. A detached descendant is not joined when its enclosing workflow times out and may outlive it.

A child pipeline or workflow gets the values of the parameters it declares that the parent also has (a pipeline also those it uses as `${NAME}` without declaring them, as Hop variables reach child pipelines), plus anything listed in `params`. Values in `params` can use the parent's parameters.

## Layout

The web UI's editor (Pipeline page, **New** → **Workflow**) keeps where it draws each action in a `[layout]` section (`action name = [x, y]`), as in pipeline files. Running ignores it, and it can be left out or deleted.

## Importing from Apache Hop

`hoppin hop import monthly.hwf` writes `monthly.hoppin.toml` and imports each pipeline and workflow it runs next to its Hop file (`load.hpl` → `load.hoppin.toml`); see [Moving from Apache Hop](hop-migration.md#hoppin-hop-import).


The web editor can open an Apache Hop `.hwf` file directly or find one in the server folder. Opening a workflow does not import its child pipelines, workflows or tests; import and save those separately before running it.

An action’s optional `note` is saved as a value and can be edited as multiline text in the editor. Hop action descriptions are imported into the corresponding action.

## Snowflake warehouse actions

A `snowflake-warehouse` action uses the `HOPPIN_SNOWFLAKE_*` connection settings,
or `HOPPIN_SNOWFLAKE_NAME_*` with `connection = "NAME"` (`snowflake-replace-staged`
takes it too).
Warehouse names are case-sensitive and can be parameters. Use `status` to
report its type, state and size in the action result. Standard warehouses support
`resume`, `suspend` and `resize`; Snowflake Adaptive warehouses use `enable`
and `disable` instead. Snowflake checks the role's privileges and whether an
operation applies to the warehouse type. Resizing or resuming may consume credits.

```toml
[parameters]
WAREHOUSE = "MY_STANDARD_WH"

[[actions]]
name = "status"
type = "snowflake-warehouse"
warehouse = "${WAREHOUSE}"
operation = "status"

[[actions]]
name = "resize"
type = "snowflake-warehouse"
warehouse = "${WAREHOUSE}"
operation = "resize"
size = "X-Small"
```

`resize` accepts Snowflake's named sizes from X-Small through X6-Large. A
status response may omit size, for example for an Adaptive warehouse. `resume`
uses Snowflake's `IF SUSPENDED` option. Stop and resize actions require the
corresponding warehouse privileges.

Individual action settings can also have descriptions in `[[setting_notes]]`; see [pipeline setting descriptions](pipelines.md). These descriptions do not affect execution.
