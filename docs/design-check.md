# Design check

Hoppin looks for likely mistakes in how a pipeline or workflow is put together, without running it: failures that nobody notices, rows added twice, parallel actions that get in each other's way.

```sh
hoppin run monthly.toml --check          # findings after the usual check
hoppin run monthly.toml --check --json   # the same as JSON, under "findings"
```

```text
monthly: 4 actions, 3 hops; ok: the files they run read correctly; nothing was run
warning: `load`: when `load` fails, `tell` runs and the workflow ends as a success. Add a `fail` action after `tell` so that the run counts as failed [failure-ends-ok]
```

The web editor shows the same findings above the canvas while you edit; click one to go to its step or action. The **Schedules** panel shows the ones about timing.

A finding is advice. The definition is valid, it can be run, and the exit status of `--check` stays 0 unless `--strict` is given. A **warning** means that some run gives a wrong result; a **note** is fine if it is meant that way.

## Fail a CI job on findings

```sh
hoppin run monthly.toml --check --strict         # exit status 3 on a warning
hoppin run monthly.toml --check --strict=notes   # also on a note
```

Exit status 1 still means that the definition is wrong. With `--json`, `strict_failed` says which it was.

Without `--check`, `--strict` runs the check first and runs nothing when it would fail (exit status 3):

```sh
hoppin run monthly.toml --strict
```

`--strict` also fails on a definition whose [Hop formulas lost brackets](hop-migration.md) in an older import; accepting does not apply to that. Schedules of `hoppin serve` and the Python package have no strict mode.

## Accept a finding that is meant

`--check` prints an entry under each finding. List it at the top of the file:

```toml
accept-findings = ["rerun-adds-again@write-log#3f9a1c07b2de"]
```

The part after `#` is a mark of what you approved. For a workflow it covers the actions the finding names, their hops, the parameter defaults they use and the pipelines, workflows and SQL files they run. For a pipeline it covers all of its steps. When any of that changes, for example the table written to, the finding shows again as "accepted before, but what it does has changed since" and fails `--strict` again. Names, notes, descriptions, tags, the editor's layout and comments do not count. A value given when running (`-p`, an environment variable) is not part of the mark. A later version of Hoppin that writes definitions differently can ask once again.

An entry without a mark (`code@action`, as written for 0.8.17) still accepts the finding, **but then a later change to the table or the processing is not noticed**. `--check` lists these entries with the marked form to replace them with. `--update-approvals` writes that form into the file and leaves the rest of the file as it is:

```sh
hoppin run monthly.toml --check --update-approvals
```

It approves the content as it is now, so check the listed findings first. An entry whose mark no longer matches is never rewritten.

An accepted finding is not shown in the web editor, is counted apart by `--check` (under `accepted` with `--json`), and does not fail `--strict`. It stops applying when the action or step is renamed. Hoppin 0.8.16 and earlier cannot read a file with `accept-findings`.

## What it finds

In workflows:

| Code | Level | What it means |
|---|---|---|
| `failure-hidden` | warning | An action fails and has no failure hop, but a later action succeeds and [decides the result](workflows.md#how-a-workflow-runs), so the run counts as a success. |
| `failure-ends-ok` | warning | A failure only leads to a notification, a log line or a clean-up, and the run counts as a success. A `success` action at the end says that this is meant. |
| `failure-ignored` | note | An `always` hop goes on after a failure, and the run can count as a success. |
| `failure-not-told` | note | The workflow sends notifications, but none when the listed actions fail. |
| `retry-adds-again` | warning (note for `INSERT ... VALUES`) | `retries` or a loop runs an action again although its rows are already in the table. |
| `rerun-adds-again` | note | A pipeline adds rows and a later action can fail. Running everything again adds the rows twice; `--resume-from` does not. |
| `parallel-write` | warning | Two actions that can run at the same time write the same file, or one of them empties a table the other uses. Two that only add rows to one table are fine. |
| `parallel-read` | note | An action reads a table while a parallel one may still be changing it. |
| `runs-twice` | warning | Several hops reach an action in one run, and it runs for each of them. |
| `join-never-runs` | warning | The hops into a `join` can never all be followed in one run. |
| `endless-loop` | warning | The hops form a loop that nothing but a failure leaves. |
| `never-runs` | warning | No hop that can be followed leads to the action. |
| `not-waited` | note | `wait = false`: a failure of the child is not noticed. |

In pipelines:

| Code | Level | What it means |
|---|---|---|
| `same-output` | warning | Two steps write the same file, or one replaces the table another one writes. |
| `adds-again` | note | A `db-output` adds the same rows again when the pipeline runs again with the same input. |
| `incremental-adds-again` | note | A `db-output` appends the rows of an `incremental` input. A stop before the position is saved adds them again; `--atomic-incremental` does not. |

For schedules (web UI only):

| Code | Level | What it means |
|---|---|---|
| `turns-skipped` | warning | Runs usually take longer than the shortest time between two starts. Hoppin skips a start while the previous run of the same schedule is going. |
| `schedules-overlap` | warning | Two schedules can run at the same time and write the same place, as in `parallel-write`. |

## How it works, and what it cannot see

A workflow is followed through every combination of outcomes in which at most one working action (a pipeline, SQL, a file operation, a program) fails. Actions that ask a question, such as `file-exists` or `check`, are followed both ways, and their failure is not treated as a problem. Very large workflows are looked at up to 4,000 ways.

To see what is written, the check reads the pipelines, child workflows and `.sql` files that the actions run. It leaves out what it cannot know:

- names that depend on a value set during the run (`set-variables`, a column with the file name)
- what a `shell` program, a web request, SFTP or Kafka changes
- SQL it does not understand, such as stored procedures. In SQL it recognizes `INSERT`, `UPDATE`, `DELETE`, `MERGE`, `TRUNCATE`, `COPY INTO` and the tables after `FROM` and `JOIN`
- the same database under two different URLs

Rows are not counted as added twice when they come from an `incremental` input, when the pipeline also reads the table it adds to, when the rows are deleted first, or when the input file is moved away or deleted afterwards. No finding does not prove that a workflow is correct.
