# Audit log

`hoppin serve` records who changed or started what: sign-ins (failed ones too), runs started and stopped, saved, moved, tagged and restored definitions, schedules, connections, users and roles. Reading, checking and previewing are not recorded.

Open **More → Audit log** to search by user or file, or download everything that matches as CSV. With [users](users.md), only administrators can.

- Each entry has the time, user, action, the file or name it was about, and whether it was done or refused. Request bodies, passwords and tokens are never stored.
- Kept for 400 days in the history file (`.hoppin/history.sqlite`). `hoppin serve --no-history` records nothing.
- Only requests to the web server are recorded. Commands such as `hoppin users` or `hoppin run`, edits to files made elsewhere, and scheduled runs are not (scheduled runs are in the run history).
- The log is not tamper-proof: anyone who can write the history file can change it.
