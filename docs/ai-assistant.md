# Writing Hoppin definitions with an AI assistant

English | [Japanese](ai-assistant.ja.md)

For people who ask an AI assistant (Claude or another) to write a Hoppin pipeline, and for the assistant itself. The rule that matters: **write the file, then let Hoppin check it** (`hoppin run --check`) before running it.

## What Hoppin is

An ETL tool in Rust: one binary (`cargo install hoppin`) or a Python package (`pip install hoppin`), no JVM. A pipeline is a TOML file of steps. It is 0.x, so check the version with `hoppin --version` and the step list in [Pipeline definitions](pipelines.md). Do not invent step types or keys.

## A pipeline

Every file starts with `format = 1`. Without `[[hops]]`, steps run in the order written: an input, transforms, an output.

```toml
format = 1
name = "Summarize sales"

[[steps]]
name = "Read sales"
type = "csv-input"
file = "sales.csv"

[[steps]]
name = "Type amount"
type = "cast"
columns = { amount = "integer" }

[[steps]]
name = "Sum by branch"
type = "group-by"
group = ["branch"]
aggregates = { total = "sum(amount)", orders = "count()" }

[[steps]]
name = "Write summary"
type = "csv-output"
file = "summary.csv"
```

`sales.csv` here has the columns `branch,amount`.

## Check, then run

```sh
hoppin inspect sales.csv          # encoding, columns, types
hoppin run --check summary.toml   # every step's columns; writes nothing
hoppin run summary.toml
```

The exit status is 0 (success), 2 (rows rejected) or 1 (error). `--json` prints the result as JSON.

## Common mistakes

- CSV columns are text until a `cast` step or an expression converts them. Cast amounts to `decimal(p,s)` or `integer`, not to `float`.
- Paths are relative to the definition file, not to the current folder.
- Passwords are not written in definitions. Use environment variables (`HOPPIN_DB_URL`, `HOPPIN_SNOWFLAKE_*`) or `${NAME}` parameters.
- To reload a month without duplicates, use [period replace](period-replace.md), not an append.
- To convert from Apache Hop, do not rewrite by hand: run `hoppin hop analyze` and `hoppin hop import` ([guide](hop-migration.md)).

## Letting the assistant run Hoppin itself

`hoppin mcp` is a Model Context Protocol server, so an assistant can inspect files and check pipelines. Tools that change data are off unless it is started with `--allow-execute`. See [AI clients (MCP)](mcp.md).
