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
| `[[expect]]` | `step` and `file` (CSV, UTF-8, header row) of the rows the step must produce; `columns` maps step columns to file columns; `order` sorts both sides before comparing (without it, row order counts); `compare`, `formats` and `types` set how values match (below) |
| `[[input]]` | `step` (an input step) and `file`: the step reads the CSV file instead; `columns` maps step columns to file columns |

The pipeline runs as usual, so its outputs are written. The rows of each `expect` step are captured on the side (for an output step, the rows it gets), with their types. Only the file's columns are compared, so the step may have more.

## How values are compared

In the expected file, an empty field without quotes is NULL and `""` is empty text, so `a,,b` and `a,"",b` differ. In a file with one column an empty line is a row whose value is NULL (`v` and a newline is zero rows; `v`, a newline and an empty line is one NULL row); with more columns empty lines are skipped. A row with fewer or more values than the header, or a quote that is never closed, is an error that names the line, and a captured row without one of the file's columns fails the test instead of counting as NULL. A step whose rows were not captured at all fails the test; it is not taken as zero rows. `compare` sets how strict the match is:

| `compare` | Matches |
| --- | --- |
| `typed` (default) | Numbers by value (`48` and `48.0`, `001` and `1`), truth values (`true` and `Y`), dates and times by value (`2026-11-01` and `2026/11/01`, `10:00:00` and `10:00:00.000`); text exactly. NULL only matches NULL |
| `strict` | The same text only (`48` is not `48.0`); NULL only matches NULL |
| `compatible` | As `typed`, and also NULL with empty text, text that reads as the same number or truth value, and numbers with thousands separators (`444,444`) |

A date such as `01/02/2026` can be 1 February or 2 January. `typed` matches it only when one reading is possible; name the order with `formats` (`dd/MM/yyyy` or `MM/dd/yyyy`), or use `compatible`, which accepts either reading.

```toml
[[expect]]
step = "by month"
file = "expected/by-month.csv"
formats = { amount = "#,##0", day = "dd/MM/yyyy" }  # how the file writes these columns
types = { id = "number" }                           # text from the step (" 70") is read as a number
```

`formats` says how the file writes a column: a number format with `,` lets `444,444` match 444444, a number format with decimals (`#.0###`) compares the step's number rounded to as many decimals as the format shows, and a date format fixes the order of day and month. `types = { column = "number" }` reads text the step gives as a number before comparing, as Hop does for number fields in its golden data sets; `types = { column = "text" }` lets an empty field match NULL or empty text, as Hop writes both the same way.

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

The data sets' field types and formats carry over as `types` and `formats`. On the unit tests of Hop 2.20's `transforms` integration-test project, 182 of 184 import; 61 of their pipelines import today, and 51 of those tests pass with `typed` comparison. The [compatibility report](hop-compat-report.md) tracks this number.

## Reproducing the curated Hop golden tests

The repository includes 73 selected Hop 2.20.0-rc1 unit tests: 52 pure transform cases, 17 cases with local inputs, and four from the JSON, XML and partitioning projects. They use copied inputs and expected data, with no database, shell, network or file-output transforms. The harness checks transform types and paths before running. These selected cases do not establish the output match rate of an entire Hop project.

```sh
HOPPIN_HOP_TRANSFORMS=/path/to/apache-hop/integration-tests/transforms \
  cargo test -p hoppin --test hop official_golden_tests -- --ignored
```

The `official_golden_tests` filter additionally runs the Regex Evaluation fixture as a separate case; it does not change the identity of the original 73-case set.

For the reference corpus, use Apache Hop commit `f7b464dbf123de6832f79dc0e53a0673066c9d51`. Other Hop versions may change the fixtures.

Two other cases examined under the same conditions are excluded from the passing set: `0006-groupby-basics` differs because Hop returns NaN and Hoppin returns NULL for sample standard deviation of one row; `0084-string-to-timestamp-6306` differs in error descriptions and codes. Tests that require external services or files produced by other runs are outside this comparison.

The fixed-cohort release summary also reports how many distinct importable files have at least one executed output test and at least one matched test. It maps each test's pipeline filename to the same analyzed Hop corpus and writes `fixed-output-file-coverage.json` with the mapped paths and any tests that could not be mapped. A file can have both passing and failing tests; one passing test does not prove all of its output matches. These figures cover only the fixed cohort, not every possible test.

To produce the file coverage outside the release workflow, pass the analysis report and the transforms project from the same corpus:

```sh
python3 scripts/hop_output_summary.py \
  --results fixed-output-results.json \
  --inventory fixtures/hop/coverage/0.8.3-golden-inventory.json \
  --analysis hop-coverage/from-0.8.4/report.json \
  --transforms /path/to/apache-hop/integration-tests/transforms \
  --output fixed-output-summary.md
```
