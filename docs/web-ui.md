# Web UI (preview)

English | [Japanese](web-ui.ja.md)

Use **Recovery** to edit rejected rows from a captured run, validate the corrections, and preview output before replay. The [recovery guide](recoverable-runs.md) covers the required inputs and results.

The step palette can search names in any supported UI language, regardless of the display language.

```sh
hoppin serve --open        # http://localhost:4580/
```

![A CSV file opened in the Web UI: detected as Windows-1252, 1,200 rows and 5 columns, with the type of each column and the first rows](images/check-file.en.png)

To enable [structured HTTP request logs](http-logging.md), start the server with `HOPPIN_HTTP_LOG=json`. 

### Checking a file

Drop a CSV / TSV file to see how Hoppin reads it: the detected encoding and how sure the guess is, the delimiter, column types, rows set aside, suspected mojibake and the first 200 rows. The encoding and delimiter can be changed on the page. Excel files (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) show the sheet itself with row numbers and column letters: switch sheets with the tabs, pick the header row by clicking its number, and drag over cells to read only that range (`B3:F200`), next to the table as Hoppin reads it. 

### Visual editor

The **Pipeline** page is a visual editor: add steps from the list, drag them into place, connect them (choosing which rows a hop carries: all, rows that match, rows that do not match, error rows) and fill in each step's settings. It opens Hoppin pipeline files and Apache Hop `.hpl` pipelines (drawn where Hop drew them), checks every change with Hoppin's own parser, and downloads a `.hoppin.toml` file for `hoppin run`. **Preview rows** on a step runs only that step and the steps before it and shows the first rows on each of its hops (nothing is written); **Run** runs the whole pipeline and shows the rows through each step on the canvas as it goes.

### History and failed runs

Past runs are listed under **History**, where they can be opened, run again or exported as CSV or JSON; they are kept for 90 days in `.hoppin/history.sqlite` in the folder `hoppin serve` was started in, without passwords (`--history FILE`, `--keep-days N`, `--no-history`). A failed run says whether it was rolled back or partly written (which outputs hold rows, and how a rerun recovers them). **Stop** requests cancellation; check the run history for outputs or external actions that have already completed. A failed workflow can be resumed from the action that failed, and every rejected row can be downloaded as CSV. 

### Schedules

**Schedules** runs the open pipeline or workflow every few minutes or hours, every day, on chosen weekdays or days of the month, including the nth or last weekday (at one or more times, or repeating between a start and an end time), or as a cron expression such as `0 9 * * 1-5`; the next starts are shown before saving while `hoppin serve` is running (starts missed while it was stopped are run once when it is back, or skipped, as each schedule says, and the schedule shows how many it missed); passwords are not saved with a schedule, so set them as environment variables for `hoppin serve` or keep them in the credential store. 

### Connections

Connections can be saved for other pipelines, with their passwords kept in the computer's credential store (Keychain, Credential Manager, Secret Service; `--no-keychain` turns this off). 

### Workflows, templates and tests

**New** → **Workflow** edits and runs workflows on the same canvas; **New** also offers templates, and **Find** searches the pipelines in the folder; **Tests** lists the pipeline tests (`*.test.toml`) in the folder and runs them, showing the rows and columns that differ. Select, remove, rename and cast steps list the columns coming in, to pick, rename or type them in a table. Calc steps also offer an expression table: read input columns, click or drag them into expressions, insert conversion functions, and opt in to a live row and inferred-type preview; a failed run marks the step it stopped at; changes can be undone and redone (Ctrl+Z / Ctrl+Shift+Z), and the steps can be laid out automatically. 

### Database connections and languages

Database connections (PostgreSQL, MySQL, MariaDB, SQLite) are set up in the editor with a connection test; passwords stay in the page and are never written to the file. Relative paths are read from the folder `hoppin serve` was started in. Text in the data is shown with the glyphs of its language (Japanese, Simplified / Traditional Chinese, Korean), and the UI is available in ja / en / zh-Hans / zh-Hant / ko. 

### Access and network

The server listens on `127.0.0.1` by default; `--host` can change this. When it listens beyond this computer it asks for an access token: a random one is printed as part of the URL at start, `HOPPIN_SERVE_TOKEN` sets a fixed one (16 or more letters, digits, `-` or `_`; with it set, loopback asks too), and `--no-auth` turns the check off. Programs send it as `Authorization: Bearer <token>`. The connection is plain HTTP, so put a TLS proxy in front of it on a network you do not trust. Pipeline steps may access configured external services. Cached input rows can be used to preview an edited step through a selected downstream step; the preview does not write the user output and stops if an intervening step needs an input outside the cache.

The editor can [suggest column renames](column-suggestions.md) against a user-provided target list.

To keep `hoppin serve` running so schedules run without anyone starting it, `hoppin service install --folder DIR` starts it with the computer under your account: a systemd user unit on Linux, a launchd agent on macOS, a Task Scheduler task at boot on Windows (`--dry-run` shows what it would set up; `hoppin service uninstall` removes it). `hoppin serve --folder DIR` works in DIR instead of the current folder.

When several people use one `hoppin serve`, `hoppin users add NAME --admin` turns on sign-in with a user name and a password. Roles then say, per pipeline, workflow or folder, who may view, run and edit; each is switched on and off separately. See [Users and roles](users.md).

Developing the UI: see [web/README.md](../web/README.md).

Server [health and readiness endpoints](server-readiness.md) report HTTP availability and configured history-store read readiness.

The [Library](library.md) page lists every pipeline and workflow in the folder: search, filter by folder, tag or last result, sort, tag and move them.

The pipeline page also has an [AI chat](ai-chat.md): Claude or OpenAI explains the open pipeline and proposes changes, which you review as a diff and apply. Add your API key under **Settings**.
