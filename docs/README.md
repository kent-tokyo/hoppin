# Hoppin documentation

English | [Japanese](README.ja.md)

For installation and a first run, start with the [project README](../README.md).

## Start here

- [Use Hoppin from Python](python.md)
- [Use Hoppin from Rust](rust.md)
- [Pure Rust, and what is not](native-code.md)
- [Pipeline definitions](pipelines.md)
- [Workflows](workflows.md)
- [Pipeline tests](tests.md)
- [Design check](design-check.md)
- [Compatibility and upgrades](compatibility.md)
- [Problems other tools had, checked in Hoppin](competitor-issues.md)

## Files and data

- [Excel files that Apache POI cannot read](excel-compat.md)
- [Finding the tables on a sheet](excel-tables.md)
- [Report-style CSV files](csv-structure.md)
- [Matching, renaming and adding columns](columns.md)
- [Suggested column renames](column-suggestions.md)
- [Proposing column mappings](column-mapping.md)

## Loading data

- [Lost and duplicated rows](data-integrity.md)
- [Period replace (monthly reload)](period-replace.md)
- [Databases](databases.md)
- [What each connector is tested against](connectors.md)
- [Snowflake](snowflake.md)
- [Recover rejected rows](recoverable-runs.md)
- [Atomic incremental lookback](atomic-lookback.ja.md) (Japanese)
- [Webhook notifications](notifications.md)

## Web UI and server

- [Web UI guide](web-ui.md)
- [Users and roles](users.md)
- [Lineage and dependencies](lineage.md)
- [Versions of definitions](versions.md)
- [Change approval](approvals.md)
- [Audit log](audit.md)
- [Moving between environments](promote.md)
- [AI clients (MCP)](mcp.md)
- [Writing definitions with an AI assistant](ai-assistant.md)
- [Library of pipelines and workflows](library.md)
- [AI chat](ai-chat.md)
- [Comparing outputs](output-comparison.md)
- [Testing your checks with known faults](mutate.md)
- [Made-up test data](synth.md)
- [Monitoring server runs](monitoring.md)
- [Health and readiness](server-readiness.md)
- [HTTP request logs](http-logging.md)
- [Git status for definitions](git-status.md)

## Moving from another tool

- [Moving from another tool (start here)](migration.md)
- [Pentaho (Kettle) import](pentaho.md)
- [Pentaho migration tutorial](pentaho-migration-tutorial.md)
- [Talend Studio import](talend.md)
- [KNIME import](knime.md)
- [Tutorial](hop-migration-tutorial.md)
- [Moving from Apache Hop (reference)](hop-migration.md)
- [Behavior of imported transforms](hop-transforms.md)
- [Importing a whole project](hop-project-compatibility.md)
- [Moving Snowflake updates](hop-snowflake-migration-safety.md)
- [Text File Output compatibility](hop-text-output-compatibility.md)
- [Verify a migration](verify-migration.md)
- [Compare CSV outputs](compare-csv.md)
- [Compare saved execution reports](compare-runs.md)
- [Migration coverage reports](compatibility-reports.md)
- [How much of Hop's samples Hoppin covers](hop-compat-report.md)
- [Apache Hop pain points](hop-pain-points.md)

## For developers

- [Differential checks against Hop](hop-differential.md)
- [Metadata Injection inventory](hop-injection-inventory.md)

## Past plans and records

Superseded plans and one-off investigations are in [`archive/`](archive/). They describe the state at their date, not the current product.

- [Generic ETL reliability](generic-reliability.md) / [汎用ETLの信頼性](generic-reliability.ja.md): advanced/temporal lookup, quality gates, schema contracts, profiling, reconciliation and external batches.
