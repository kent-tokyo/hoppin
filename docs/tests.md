# Pipeline tests

A test runs a pipeline and checks the rows that some of its steps produce against expected rows in CSV files, like Apache Hop's pipeline unit tests with golden data sets. Keep tests next to your pipelines and run them after every change, or from a workflow before a release.

## A test file

```toml
# sales.test.toml
format = 1
name = "sales by month"
pipeline = "sales.hoppin.toml"

[parameters]
YM = "202611"

[[expect]]
step = "by month"
file = "expected/by-month.csv"
columns = { amount = "total" }   # step column = file column, where they differ
order = ["month"]                 # sort both sides by these columns first

[[input]]
step = "orders"                   # read these rows instead of the step's own input
file = "data/orders.csv"
```

| Key | Meaning |
| --- | --- |
| `pipeline` | The pipeline definition to run (paths are relative to the test file) |
| `[parameters]` | Values for the pipeline's parameters (and the `${NAME}`s it uses) |
| `[[expect]]` | `step` and `file` (CSV, UTF-8, header row) of the rows the step must produce; `columns` maps step columns to file columns; `order` sorts both sides before comparing (without it, row order counts) |
| `[[input]]` | `step` (an input step) and `file`: the step reads the CSV file instead; `columns` maps step columns to file columns |

The pipeline runs as usual, so its outputs are written. The rows of each `expect` step are captured on the side (for an output step, the rows it gets). Values match when the text is equal, when both are the same number (`48` and `48.0`), the same truth value (`true` and `Y`), or the same date or time written another way (`2026-11-01` and `2026/11/01`). An empty cell matches NULL. Only the file's columns are compared, so the step may have more.

## Running tests

```sh
hoppin test sales.test.toml        # one test
hoppin test tests/                 # every *.test.toml in the folder and below
hoppin test --json tests/          # results as JSON
```

Each test prints PASS or FAIL with what differs: the row and column with both values, a different row count, or a column the step does not have. When rows are missing and the run rejected rows, the first rejected row and its reason are shown too. The exit status is 0 when every test passes and 1 otherwise. `--param NAME=VALUE` and `--env-file FILE` work as for `hoppin run` (over the test's own `[parameters]`).

In a workflow, the `run-tests` action runs tests and fails when one fails:

```toml
[[actions]]
name = "tests"
type = "run-tests"
files = ["tests/sales.test.toml", "tests/stock.test.toml"]
```

In the web editor (`hoppin serve`), **Tests** lists the test files in the folder `hoppin serve` was started in, runs one or all of them and shows what differs; the tested pipeline opens from its name. Passwords typed in the editor and kept in the credential store are used.

## From Apache Hop

`hoppin hop import` converts Hop pipeline unit tests (`metadata/unit-test/<name>.json`) into `<name>.test.toml` next to them, with their golden and input data sets (`metadata/dataset/*.json`, CSV files in the project's data sets folder) and field mappings; the pipeline the test runs is imported too. Importing a workflow that runs tests (`Run pipeline unit tests`) imports its tests as well and turns the action into `run-tests`. Variable values carry over as `[parameters]`. Database replacements are not carried over (a note says so), and tests with tweaks (removing or bypassing transforms) are not imported yet.

On the unit tests of Hop 2.20's `transforms` integration-test project, 182 of 184 import; 53 of their pipelines import today, and 31 of those tests pass. The [compatibility report](hop-compat-report.md) tracks this number.
