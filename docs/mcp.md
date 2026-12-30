# AI clients (MCP)

English | [Japanese](mcp.ja.md)

`hoppin mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server on standard input / output, so Claude and other AI clients can inspect files, convert them, plan loads, check and run pipelines and workflows, and analyze and import Apache Hop projects with Hoppin. Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "hoppin": { "command": "hoppin", "args": ["mcp", "--root", "/Users/me/data"] }
  }
}
```

Claude Code: `claude mcp add hoppin -- hoppin mcp --root ~/data`

### Install without Rust

Since 0.8.37, each [release](https://github.com/kent-tokyo/hoppin/releases/latest) has a `hoppin-<version>.mcpb` file for clients that install MCPB bundles, such as Claude Desktop: open the file, choose the data folder, and optionally enter a database URL. The one file runs on macOS (Apple silicon and Intel), Windows x64 and Linux x64. The bundle does not offer the tools that run loads, pipelines or workflows; for those, install the command and start it with `--allow-execute`. The programs in it are not signed by Apple or Microsoft, so the system can ask before the first start.

For the setups above, install the command first with `cargo install hoppin --locked`, or use the Windows ZIP. In the [MCP Registry](https://registry.modelcontextprotocol.io/) the server is `io.github.kent-tokyo/hoppin` (since 0.8.37). For a worked example, see [Excel to MySQL](../examples/excel-to-mysql/README.md).

| Tool | What it does |
| --- | --- |
| `doctor` | version, encodings, connectors |
| `inspect` | how a CSV / TSV / Excel file is read (JSON) |
| `convert` | write a new CSV / .xlsx file (never overwrites) |
| `replace_plan` | Snowflake period replace, dry run |
| `db_check` | database settings that lose CJK text |
| `db_load_plan` | database load, dry run |
| `pipeline_check` | check a pipeline or workflow without running it (`hoppin run --check`) |
| `pipeline_preview` | preview a pipeline step using local inputs, with column types, counts and up to 100 sample rows per route |
| `hop_analyze` | what an Apache Hop project or file takes to move to Hoppin (JSON) |
| `hop_import` | turn a Hop pipeline, workflow or unit test into Hoppin definitions (new files only) |
| `pipeline_steps` | list pipeline and workflow types, roles and setting names |
| `pipeline_validate` | validate unsaved TOML or a structured editor model; optionally check one step with local data |
| `load_prepare`, `load_execute` | save a load plan for terminal review, then start the approved plan |
| `load_run_status`, `load_run_history` | read progress and results for reviewed loads |
| `run_execute`, `test_execute` | run a pipeline, workflow or its tests with `--allow-execute` in a session without `--review-dir` |

For example, call `pipeline_preview` with `{"definition":"sales.hoppin.toml","step":"Monthly totals"}`. It is available without `--allow-execute` and leaves the pipeline's destinations untouched. The preview uses a temporary directory, reads only local inputs within the configured roots, and takes parameter values from `params` and the definition defaults.

Call `pipeline_validate` with `source` (TOML text) or `pipeline` (the editor model). Include a `step` and optionally `base_dir` and `params` to check an actual local step, including warnings and rejected-row counts. A successful response contains the checked TOML. Without a step, validation checks the definition without reading input files.

For reviewed loads, start the server with `--root DATA --review-dir REVIEWS --allow-execute`. Use an existing private directory outside the data roots (on Unix, `chmod 700 REVIEWS`). Call `load_prepare` with `kind: "database"` and the `db_load_plan` arguments, or `kind: "snowflake"` and the `replace_plan` arguments. The operator runs `hoppin mcp review REVIEWS PLAN_ID` in their terminal and enters the plan ID after checking the SQL, input files, destination and affected periods. Then call `load_execute` with `plan_id` to start the load once. The worker verifies the current plan and loads copies of the reviewed input bytes. `load_run_status` and `load_run_history` read durable results, including the last phase and available rejected-row counts. This reviewed-load flow replaces `replace_execute` and `db_load_execute`. If a host stops while a run is in progress, reconcile the target before preparing another plan.

Safe by default: tools that change data are not offered unless the server is started with `--allow-execute`; every option is checked against a list per tool (a client cannot add `--execute`); `convert` and `hop_import` only write new files; `--root DIR` keeps every path inside the given folders, including the files a pipeline, workflow or test names and the definitions it runs (a path whose `${NAME}` is only known during the run is refused); workflows with `shell` actions and pipelines with an `external-udf` step that starts a program are not run. Connection settings come only from the environment the client starts the server with (`HOPPIN_DB_URL`, `HOPPIN_SNOWFLAKE_*`, set in its `env`), so passwords stay out of the conversation.
