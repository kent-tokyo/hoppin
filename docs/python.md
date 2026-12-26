# Python

English | [Japanese](python.ja.md)

The `hoppin` Python package runs Hoppin's engine (Rust) from Python. You can use it to:

- run pipeline and workflow definitions;
- import Apache Hop pipelines and workflows, check them and run them;
- read CSV, Excel, JSON, Parquet, XML and database tables into a table you can hand to pandas or Polars;
- build pipelines step by step.

The rows never pass through Python until you ask for them, so large files stay fast and use little memory.

```sh
pip install hoppin            # Python 3.9 or later; one wheel per OS, no other dependency
pip install "hoppin[pandas]"  # with pandas (also: polars, arrow)
```

## Run a definition

```python
import hoppin

r = hoppin.run("sales.toml", params={"YM": "202611"})
print(r["rows_read"], r["rows_written"])
```

`run` works like `hoppin run`, and takes the following arguments:

- `params`: values for `${NAME}`. They come before environment variables, then `env_file`, then the defaults in the file.
- `env_file`: a file of `NAME=VALUE` lines.
- `full=True`: makes incremental inputs read every row.
- `on_rejected`: what rejected rows do besides being counted. `"warn"` (default) issues a `hoppin.RejectedRowsWarning`, `"ignore"` does nothing, `"raise"` raises `HoppinError`. With `"raise"` a pipeline writes nothing; a workflow raises after it ran, and what it wrote stays. `Pipeline.run` takes it too, and `collect()` warns.

It returns a dict, with these keys for a pipeline:

- `ok`, `kind` (`"pipeline"`)
- `status`: `"success"` or `"rejected_rows"` (the run finished, but some rows were not written; `ok` is still true)
- `rows_read`, `rows_written`, `rows_skipped`, `rows_rejected`
- `inputs` and `outputs` (step and target)
- `steps` (each step's counts)
- `rejects` (the first rejected rows, with where and why)
- `variables`

For a workflow, `kind` is `"workflow"`, `status` can also be `"failed"`, `rows_rejected` is the total of its pipelines, and `actions` gives each action's `ok` and `message` (pipelines also `rows_read` and `rows_rejected`). A failed run raises `hoppin.HoppinError` with the same message the command prints. With `check=False`, a failed workflow returns its result with `ok` false instead.

### A strict setup for production

By default a run that leaves rows out only warns. In a scheduled job, make it stop:

```python
import sys
import warnings

import hoppin

# collect() takes no on_rejected: make its warning an error.
warnings.filterwarnings("error", category=hoppin.RejectedRowsWarning)

try:
    hoppin.run("monthly.toml", params={"YM": "202611"}, on_rejected="raise")
except hoppin.HoppinError as e:
    sys.exit(f"load failed: {e}")  # a non-zero exit status for the scheduler
```

With `on_rejected="raise"` a pipeline writes nothing when a row is rejected. A workflow raises only after it ran, so put `fail-on-rejected = true` in each pipeline file it runs: then that pipeline fails, the workflow does not go on as if it had succeeded, and failure hops run.

## Import an Apache Hop file

```python
p = hoppin.import_hop("sales.hpl")      # or a workflow: "monthly.hwf"
print(p.notes)                          # settings not carried over
v = p.validate()                        # opens the inputs, checks every step's columns
if v["ok"]:
    p.run(params={"YM": "202611"})
```

`import_hop` converts the file like `hoppin hop import` ([Migrating from Apache Hop](hop-migration.md)), but writes nothing. `env_file` takes a Hop environment file (JSON). Its variables become parameters. The result has these members:

- `kind`: `"pipeline"` or `"workflow"`.
- `toml`: the Hoppin definition.
- `notes`: what was not carried over.
- `files`: every converted file. For a workflow, that includes each pipeline and workflow it runs.
- `problems`: files a workflow runs that could not be imported.

It has these methods:

- `validate(params=None)` returns `ok`, `problems` (what stops a run, as `(file, message)`), `notes` and `columns` (the pipeline's columns after each step). It runs nothing.
- `run(params=None)` runs a pipeline in memory. Relative paths are relative to the Hop file's folder. A workflow runs the definition files it names, so call `save()` first.
- `save(force=False)` writes `sales.hoppin.toml` (and, for a workflow, every file it runs) next to the Hop files, with the notes as a comment on top. It keeps existing files unless `force` is true.

### A whole project

```python
a = hoppin.analyze_hop("hop-project/")  # a folder (or one file)
a.counts()                              # {"ready": 120, "partial": 30, ...}
a.rate                                  # share of files that import, 0 to 1
for cause, n, paths in a.blockers(10):  # what to fix first, most files first
    print(n, cause)
a.to_pandas()                           # one row per file
a.import_all(save=True)                 # converts every ready file
```

To trace a workflow's blocked children, use `a.dependency_blockers("workflows/main.hwf")`. Each result contains the blocked file, its status, local reasons and the shortest chain of analyzed files leading to it. `a.files` also includes `dependencies` with the action name, path and final status of each resolved direct child. References outside the analyzed files or containing unresolved variables cannot be followed; check the file's warnings as well. Cycles are visited once.

The unsupported_types() method ranks transform and action types without a Hoppin equivalent by the number of parsed files that use them. Counts can overlap and include files with other blockers. The blockers() method also reports unsupported settings of otherwise supported types.

`analyze_hop` runs the same analysis as `hoppin hop analyze` and writes nothing. `files` lists each pipeline and workflow with its `status` (`ready`, `ready_with_warnings`, `partial`, `planned`, `unsupported`), `notes`, `needs` and `warnings`. `blockers()` groups the reasons that stop files: one cause per transform or action, and "runs a file that does not import" for a workflow that only waits on its pipelines. `import_all(save=False, force=False)` imports the ready files and returns `(path, HopImport or error message)` for each. In Jupyter, the analysis shows as a table of statuses and the top blockers.

## Read files into tables

```python
t = hoppin.read_excel("売上明細表_202611.xlsx", sheet="明細")
t.columns          # ['日付', '得意先', '数量', '金額', ...]
t.schema           # {'数量': 'integer', '金額': 'decimal(12,2)', ...}
t["金額"][:3]       # a column's values
t[0]               # a row as a dict
df = t.to_pandas() # also to_polars(), to_arrow(), to_dict(), to_dicts()
```

Types carry over exactly. An integer column becomes pandas' nullable `Int64` (an empty value is `<NA>`, and integers above 2^53 keep every digit), a boolean column `boolean`, a timestamp `datetime64`; exact decimals stay `decimal.Decimal`. `to_polars()` and `to_arrow()` use the matching types (`Int64` / `int64`, `Decimal` / `decimal128`, `Date` / `date32`, `Datetime` / `timestamp[us]`). A decimal column from a database, whose scale the database does not report, gets a scale wide enough for its values. The rows come from Hoppin's engine in memory, with no temporary file.

| Function | Reads |
|---|---|
| `read_csv(file, encoding=None, delimiter=None, header=None)` | CSV or text. The encoding (UTF-8, Shift_JIS / CP932, EUC-JP, GBK, Big5, EUC-KR, ...), delimiter and header are detected when left out. Every column is text; use `cast` for numbers and dates |
| `read_excel(file, sheet=None, header_row=None, range=None)` | `.xlsx`, `.xlsm`, `.xls`, `.xlsb`, `.ods`, with the cell types |
| `read_json(file, format=None, path=None)` | JSON lines or an array (`path`: where the array of rows is) |
| `read_parquet(file, columns=None)` | Parquet |
| `read_xml(file, loop, fields)` | one row per `loop` element |
| `read_db(url, query=None, table=None)` | PostgreSQL, MySQL / MariaDB, SQLite, SQL Server, Oracle |

Values come back as Python types:

| Hoppin type | Python type |
|---|---|
| `integer` | `int` |
| `decimal(p,s)` | `decimal.Decimal` (exact) |
| `float` | `float` |
| `boolean` | `bool` |
| `string` | `str` |
| `date` | `datetime.date` |
| `timestamp` | `datetime.datetime` |
| NULL | `None` |

Every other setting of the step in [Pipeline definitions](pipelines.md) can be passed as a keyword argument. Write `-` in the setting's name as `_`: `header_row=2` is the setting `header-row = 2`.

## Arrow, polars and large results

With pyarrow 14 or later installed (`pip install "hoppin[arrow]"`), rows come from the engine as Arrow record batches through the Arrow C stream interface: no temporary file and no Python object per value. `to_pandas()`, `to_polars()` and `to_arrow()` then convert from Arrow, and the pipeline runs on its own thread while the batches are read. Without pyarrow, rows come as Python values, as before.

```python
p = hoppin.scan_csv("orders.csv").cast(amount="decimal(12,2)")

p.collect_arrow()                # pyarrow.Table
p.collect_polars()               # polars.DataFrame
for batch in p.iter_batches(batch_size=100_000):
    ...                          # pyarrow.RecordBatch, as the pipeline runs
s = p.arrow_stream()             # any Arrow library: pyarrow.table(s), polars.DataFrame(s), DuckDB
t = p.collect()
t.to_pandas(dtype_backend="pyarrow")   # pandas with Arrow types: exact decimals, no Python objects
```

`iter_batches` keeps only a few batches in memory, so a result larger than memory can be processed batch by batch; stopping early stops the pipeline. A stream is read once. An error in the pipeline is raised as `HoppinError` with the engine's message. `to_pandas()` keeps exact decimals as `decimal.Decimal` objects, which is the slow part for large decimal columns; `dtype_backend="pyarrow"` keeps them as `decimal128` instead. In Jupyter, a `Table` shows its first 10 rows as an HTML table with the column types.

On one million rows of five columns (integer, decimal, text, date, float; 4 cores, Linux), `collect()` from a Parquet file takes about 0.5 s and from a CSV file with casts about 0.8 s (0.8.1: about 1.9 s). Then `to_pandas(dtype_backend="pyarrow")` takes about 1 ms, and `to_pandas()` 0.03 s without the decimal column (0.4 s with it, as `decimal.Decimal` objects).

## Build a pipeline

`scan_csv`, `scan_excel`, `scan_json`, `scan_parquet`, `scan_xml` and `scan_db` start a pipeline without reading anything. Each method adds a step and returns a new pipeline, so one pipeline can be continued in several ways. Nothing runs until `collect()`, a `write_...` method or `run()`.

```python
orders = (
    hoppin.scan_csv("orders.csv", encoding="cp932")
    .cast(金額="decimal(12,0)", 日付="date")
    .filter("金額 >= 0 and 区分 in ('通常', '返品')")
    .calc(税込="round(金額 * 1.1)")
)

stores = hoppin.scan_excel("stores.xlsx").select("店舗コード", "店舗名")

(orders
    .lookup(stores, keys="店舗コード", values=["店舗名"])
    .group_by(["店舗名"], 売上="sum(税込)", 件数="count()")
    .sort("売上 desc")
    .write_excel("店舗別売上.xlsx"))
```

| Method | Step |
|---|---|
| `filter(condition)` | `filter` |
| `select(*columns)` | `select` |
| `remove(*columns)` | `remove` |
| `rename({...})` or `rename(old="new")` | `rename` |
| `calc(new="expression")` | `calc` |
| `cast(column="decimal(12,2)")` | `cast` |
| `constant(column="text")` | `constant` |
| `if_null({...}, all=None)` | `if-null` |
| `sort(*columns)` | `sort` |
| `group_by(group, name="sum(x)")` | `group-by` |
| `unique(*columns)` | `unique` |
| `join(other, keys, how="inner")` | `join` |
| `lookup(other, keys, values)` | `lookup` |
| `append(other)` | `append` |
| `step(type, **settings)` | any step type |

Expressions and aggregates are the same as in pipeline definitions ([expressions](pipelines.md#expressions)).

To run a pipeline or get its result:

- **Rows:** `collect()` returns the rows as a `Table`, and `table.report` tells what the run did.
- **Columns:** `columns` gives the columns after the last step, and `check()` gives the columns after every step. Neither one reads the rows.
- **Write:**
  - `write_csv(file, encoding=None)`, `write_excel(file, sheet=None)`, `write_json(file)` and `write_parquet(file)` write a file.
  - `write_db(url, table, mode=None, keys=None, truncate=None)` loads a table in one transaction. `mode` is `upsert`, `update`, `delete` or `insert-new`.
- **Definition:**
  - `to_toml()` returns the pipeline definition, and `save(path)` writes it to a file.
  - A saved pipeline that ends in an output runs with `hoppin run`, on a server or in the web UI, with no Python.
- **Parameters:** `params(NAME="value")` sets defaults for `${NAME}`. `collect`, `run` and the `write_...` methods also take `params={...}`.

Keep passwords out of code. In `"postgres://app:${PG_PASSWORD}@db/sales"`, `${PG_PASSWORD}` is read from the environment variable when the pipeline runs.

## Errors

Every problem raises `hoppin.HoppinError`. Its message says where the problem is and how to fix it, as on the command line:

- a missing file
- an unknown column, with the likely intended name
- a wrong setting
- a value that does not fit its type

## Build from source

```sh
pip install maturin
cd crates/hoppin-python
maturin develop          # builds the Rust part and installs the package in the active virtualenv
python -m pytest tests
```
