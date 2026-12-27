# Audit log

`hoppin serve` records who changed or started what: sign-ins (failed ones too), runs started and stopped, saved, moved, tagged and restored definitions, schedules, connections, users and roles. Reading, checking and previewing are not recorded.

Open **More → Audit log** to search by user or file, or download everything that matches as CSV. With [users](users.md), only administrators can.

- Each entry has the time, user, action, the file or name it was about, and whether it was done or refused. Request bodies, passwords and tokens are never stored.
- Kept for 400 days in the history file (`.hoppin/history.sqlite`). `hoppin serve --no-history` records nothing.
- Edits to files made elsewhere and scheduled runs are not recorded (scheduled runs are in the run history).
- The log is not tamper-proof: anyone who can write the history file can change it.

## Commands

Commands that change or start something are recorded too, in the history file of the folder they run in (`users` and `service` use their `--folder`), when that folder has a `.hoppin` folder:

- `run`, `users add|password|remove|off`, `service install|uninstall`, `mcp review`
- `db load|copy`, `hop import`, `kettle import`
- `replace`, `snowflake-copy`, `snowflake-schema`, `rejects` with `--execute`

An entry has the operating system's user name, the command, and the file, table or user it was about. Values such as parameters and addresses are not stored. Dry runs, checks and help are not recorded. What `hoppin mcp` and the Python package do is not recorded.

## Send entries elsewhere

So that a copy exists outside the folder, set either or both before starting `hoppin serve` or running a command:

- `HOPPIN_AUDIT_JSONL=/var/log/hoppin-audit.jsonl` appends one JSON object per line.
- `HOPPIN_AUDIT_WEBHOOK=https://…` posts each entry as JSON.

```json
{"time":"2026-12-26T01:02:03.456Z","user":"kim","method":"POST","route":"/api/schedules","target":"nightly","status":200,"source":"web"}
```

`source` is `web` or `cli`. This works with `--no-history` too. A file or webhook that fails is reported on the standard error output and does not stop the action. The webhook is tried up to three times (twice for a command) and entries are not saved for later, so use the file when none may be lost.
