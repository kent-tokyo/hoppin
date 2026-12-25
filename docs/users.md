# Users and roles in the Web UI

`hoppin serve` can ask people to sign in with a user name and a password, and limit which pipelines and workflows each of them may view, run and edit. This is off until the first user is added; used alone on your own computer, nothing changes.

## Setup

1. Add an administrator in the folder `hoppin serve` works in. A first password is printed.

   ```sh
   hoppin users add boss --admin --folder DIR
   ```

2. Start `hoppin serve` again and sign in. The first password has to be changed.
3. Open **Settings** (the gear in the header). Add a role under **Roles** and choose what it may do, then add people under **Users** and give them the role. Each new user gets a first password, shown once.

People who are not administrators see one page, **Workflows**, with the files their roles let them view, run or edit, and the recent runs of those files.

`hoppin users` also lists (`list`) and removes (`remove NAME`) users and gives a new first password (`password NAME`). `hoppin users off` removes all users but keeps the roles; nobody is asked to sign in after the next start.

## Permissions

A role has three separate switches for each pipeline or workflow, for a folder with everything below it, or for all files:

| | Allows |
|---|---|
| View | Open the definition and read the error messages of its runs |
| Run | Run the saved file, and stop that run |
| Edit | Change and save the file (includes View) |

Only pipelines and workflows are covered. Other `.toml` files in a folder stay closed. Relative paths in a definition are read from the folder `hoppin serve` works in, also when the definition is in a subfolder, as everywhere in the Web UI.

They can be combined as needed. For example:

- **Run only**: the name and the result are shown, but not the definition. When a run fails, the reason is not shown either, as it can quote the definition.
- **View only**: the definition can be read, not started.
- **View and edit, not run**: changes are saved for someone else to run. **Preview rows** reads the real data, so it needs Run as well.

Someone with several roles has the permissions of all of them. A permission for a folder also covers files added to it later. Permissions follow the path: a file that is moved or renamed gets those of its new place.

### Parameters

A run uses the values in the file. To let people choose some, such as the month, enter those parameter names in the role. The values may contain letters, digits and `-` `_` `.` `:` `,` only, so that a value cannot change a statement, a path or a command. Parameters that look like passwords cannot be offered.

### What may be edited

A definition can read and write files, use connections and run commands with the rights of the account `hoppin serve` runs under. Free editing would therefore undo every other limit. Unless **May also change files, connections and commands** is on for the role:

- Steps that only work on rows (filter, calc, sort, join and so on) can be added, changed and removed.
- Other steps can be moved, renamed or removed, not changed or added. Parameters stay as they are, and new `${…}` references are refused.
- A definition with a step that takes a statement, an address or a file name from the rows (such as `db-query`, `http` or `file-exists`) cannot be changed.

Turn the option on only for people you would also trust as administrators.

Passwords and tokens written into a definition are shown as `__HIDDEN__` to everyone but administrators, in error messages as well, and put back on saving. If the file was changed by someone else in the meantime, saving is refused; open it again.

## Administrators only

Everything else needs an administrator: settings, users, roles, schedules, connections, file checks, period replace, Hop migration, the AI chat, and new files. `/metrics` needs an administrator's session too, so a scraper cannot read it once there are users. A schedule runs the definition as it was when the schedule was saved, whatever is edited in the file later.

## Good to know

- **The limits hold in the Web UI and its API.** Someone who can sign in to the computer itself and use the command line, `hoppin mcp` or the files is not limited.
- **The connection is plain HTTP**, passwords included. When others connect over a network, put a TLS proxy in front of `hoppin serve`.
- `HOPPIN_SERVE_TOKEN` is not accepted once there are users, and `--no-auth` is refused.
- Users, roles and sessions are kept in `.hoppin/users.sqlite` in the folder; passwords only as Argon2id hashes. Keep that file out of version control. On Linux and macOS only the account that runs `hoppin serve` can read it; on Windows it has the permissions of the folder.
- A session ends after 12 hours. After five wrong passwords, that name has to wait 30 seconds.
- The run history shows who started each run.
