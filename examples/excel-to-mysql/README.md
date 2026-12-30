# Excel to MySQL

English | [日本語](README.ja.md)

`sales_202612.xlsx` has seven rows. Two of them are wrong: one has no order ID and one has the category `sample`. The pipeline writes those two to `out/rejected.csv` with the reason, and upserts the other five into the `sales` table by `order_id`, so running it again adds no rows.

## Run it

```sh
mysql -u USER -p DATABASE < create_table.sql
export HOPPIN_DB_URL='mysql://USER:PASSWORD@HOST:3306/DATABASE'
hoppin run --check sales_to_mysql.toml   # checks columns, writes nothing
hoppin run sales_to_mysql.toml
```

`out/rejected.csv` then matches [expected/rejected.csv](expected/rejected.csv). The password stays in the environment variable, not in the definition.

## Build it with an AI client

Connect [`hoppin mcp`](../../docs/mcp.md) with `--root` set to this folder and `HOPPIN_DB_URL` in the server's environment, then ask for what you want in plain words, for example:

> Load sales_202612.xlsx into the MySQL table sales (see create_table.sql). Set aside bad rows in out/rejected.csv instead of loading them, and make a second run safe. Write it as a Hoppin pipeline, check it with the hoppin tools, and do not load anything yet.

[sales_to_mysql.toml](sales_to_mysql.toml) is what such a request should produce. The client writes the definition; `hoppin mcp` lets it check the work without changing the database:

1. `inspect` reads the column names, types and empty values of the Excel file.
2. `pipeline_check` checks every step's columns.
3. `pipeline_preview` with `"step": "check"` shows which rows would be loaded and which rejected, with reasons.

![MCP tool calls and their results for this example](../../docs/images/mcp-excel-to-mysql.gif)

The animation shows calls and results recorded from hoppin 0.8.37, shortened; it is not a recording of a chat window. You run the load yourself with `hoppin run`. Without `--allow-execute` the server has no tool that runs a pipeline.

To replace a whole month instead of upserting by ID, see `hoppin db load --period` in [Databases](../../docs/databases.md).
