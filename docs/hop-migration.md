# Moving from Apache Hop

English | [Japanese](hop-migration.ja.md)

Hoppin's first goal is to run the jobs people run on Apache Hop today ([roadmap](../ROADMAP.md), [parity plan](hop-parity.md)). The first step is knowing what a Hop project needs. The [compatibility report](hop-compat-report.md) shows how much of Hop's own sample projects Hoppin covers today.

## `hoppin hop analyze`

```sh
hoppin hop analyze ./hop-project
hoppin hop analyze ./hop-project/pipelines/sales.hpl
hoppin hop analyze --env ./environments/dev.json --json ./hop-project > report.json
```

It reads every `.hpl` (pipeline) and `.hwf` (workflow) below the folder, and the project settings, and prints:

- **Counts**: pipelines, workflows, transforms (and how many have a Hoppin equivalent today), workflow actions.
- **With this version of Hoppin**: how many pipelines and workflows are *Ready* (`hoppin hop import` converts them and leaves nothing out), *Ready with warnings* (they convert, but some settings are not carried over or a variable or file needs checking; the notes say which), *Partial* (every part is supported, but the import stops on a setting or a file the workflow runs is not ready, so a manual change is needed first), *Planned* (a later roadmap phase) or *Unsupported* (needs a rewrite). Ready, ready with warnings and partial come from converting each file as `hoppin hop import` would, without writing anything.
- **Covered after each roadmap phase, including planned work**: how many pipelines and workflows Hoppin covers completely once each phase is done, cumulative. A file is covered after the latest phase any of its parts needs. *rewrite/other* counts files with a part that needs a rewrite (JavaScript, Java, shell scripts, metadata injection) or a plugin that is not on the roadmap.
- **Transform and action types**: uses, files, and Hoppin's support: *equivalent* (Hoppin has it today and `hoppin hop import` maps it), *planned: Phase N*, *needs a rewrite*, or *not planned*.
- **Connections**: name, uses, database type and Hoppin's support (PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, SQLite and Snowflake today; BigQuery in Phase 5).
- **Files**: for each pipeline and workflow, its status with the notes behind it, what it needs by phase, and warnings.

Nothing is changed or run, and no database is contacted.

### What makes a pipeline need a later phase

| Reason | Phase |
|---|---|
| Every transform has an equivalent, one chain from one input to one output | 1 |
| Branches or merges (a transform with two outputs or inputs, several inputs, a filter sending true / false rows to two transforms) | 2 |
| Error rows sent to another transform (error handling) | 2 |
| A transform such as Merge Join, Group By, Sort Rows, Stream Lookup, Calculator | 3 |
| Sub-pipelines, variables (Get / Set Variables, Pipeline Executor) | 4 |
| JSON, XML, REST, Parquet, bulk loaders, Insert / Update | 5 |
| Every workflow (the workflow engine is Phase 4) | 4 or later |

### Warnings

- **Variables not defined**: a `${NAME}` or `%%NAME%%` that is not a parameter of the file, a parameter of a pipeline or workflow that runs it, a project variable (`project-config.json`), a variable set by Set Variables anywhere in the project, a variable of an `--env` file, or a Hop built-in (`PROJECT_HOME`, `Internal.*`, `HOP_*`, Java system properties). Variables that come from the shell or a Hop environment you did not pass with `--env` show up here.
- **Connection not defined**: a transform or action uses a connection that has no file in `metadata/rdbms/`.
- **Runs a file that does not exist**: a Pipeline / Workflow action or an executor transform names a `.hpl` / `.hwf` that is not there (after `${PROJECT_HOME}` and the current-folder variables are replaced; paths with other variables are not checked).

### Projects

The project is the nearest folder at or above the given path that has `project-config.json`; its `metadataBaseFolder` and `config.variables` are used. Folders below it with their own `project-config.json` are separate projects: their files use their own `PROJECT_HOME`, variables and connections. Without `project-config.json`, the given folder is the project and `metadata/` below it is used if it exists.

### Checked against Hop's own files

The parser and the catalogue of transform and action types were checked against every `.hpl` and `.hwf` in the Apache Hop 2.20 source release (1,945 pipelines and 1,037 workflows, 249 transform types, 81 action types; mostly the integration tests). Analysing the integration tests (68 projects, 2,521 files) takes about 0.5 s. Only one file could not be read, a deliberately broken one used by Hop's linter tests.

## `hoppin hop import`

```sh
hoppin hop import sales.hpl                 # writes sales.hoppin.toml next to it
hoppin hop import -o jobs/sales.toml --env ./environments/prod.json sales.hpl
hoppin run sales.hoppin.toml
```

Converts a pipeline to a [pipeline definition](pipelines.md). It imports CSV input, text file input (one file), Microsoft Excel input (one sheet), Select Values (select, rename, remove, type changes), Filter Rows (`=`, `<>`, `<`, `>`, `IS NULL`, `IN LIST`, `CONTAINS`, `STARTS WITH`, `ENDS WITH`, nested AND / OR / NOT; “send true / false data to” become `when = "true"` / `when = "false"` hops), Add Constants, Dummy, Data grid, Generate rows (a fixed number of rows), Abort, Write to log, Detect empty stream, Get file names (one folder; the mask becomes `*` / `?`), Get variables (one row when nothing feeds it, otherwise added to each row), REST client (as `http`; the login, proxy and trust store are not carried over), Blocking transform (as a pass-through: outputs are written together at the end anyway), Calculator (arithmetic, rounding, NVL, dates, text case and length; temporary fields are removed afterwards), String operations, Replace in string, Strings cut, Set field value to a constant, Null if, Value mapper, If null (by field or for all fields), Sort rows, Group by and Memory group by, Unique rows and Unique rows (HashSet), Merge join, Stream lookup, Switch / case, Append streams, Data validator, Database lookup, text file output, Excel writer, JSON input (from a file, with JSONPaths that read one array such as `$.data.items[*].name`), table input and table output, connected in any graph: several inputs and outputs, branches (a transform that distributes its rows becomes `send = "distribute"`; copying stays the default), merges and error handling (`when = "error"` hops; the error rows get `error_step`, `error_column` and `error_reason` columns instead of Hop's own error field names). Transforms that are not connected to any hop are left out, with a note. The pipeline's parameters, and the project and `--env` variables it uses, become `[parameters]`; `${Internal.Entry.Current.Folder}` becomes the definition's own folder.

Value transforms become `calc`, `map` and `if-null` steps with [expressions](pipelines.md#expressions). Differences from Hop: `trim` also removes full-width spaces; Calculator conversion masks and If null masks are not used (values are read like input data); a Calculator type the expression language has no counterpart for yet (hashes, fuzzy matching, file checks, XML escaping, ...) stops the import with its name.

Sort rows, Group by and Unique rows become `sort`, `group-by` and `unique` steps ([sorting and grouping](pipelines.md#sorting-and-grouping)). Differences from Hop: text sorts by code point, so case-insensitive sorting and collation are not carried over (with a note); Hoppin's `unique` removes every repeated value, not only repeats next to each other (the same result after a sort); Group by's “include all rows”, line numbers, cumulative and percentile aggregates, Unique rows' counter field and error on duplicates stop the import with their names.

Merge join becomes a `join` step and Stream lookup a `lookup` step ([joins and lookups](pipelines.md#joins-and-lookups)). The join sorts its inputs itself, so the Sort rows steps in front of it can stay or go; Stream lookup's value types, “preserve memory” and “sorted list” settings are not needed (the looked-up column keeps the lookup table's type). Switch / case becomes a `switch` step (case values are compared after converting them to the column's type; a value sent to several targets stops the import) and Append streams an `append` step. Database lookup becomes a `db-lookup` step that reads the table once (the order-by column becomes `ORDER BY` in a query; cache settings are not needed); conditions other than `=` and “do not pass the row if the lookup fails” stop the import. Data validator becomes a `validate` step ([validation](pipelines.md#validation)): null allowed, data type check, minimum / maximum value and length, regular expression, start / end text and allowed values are carried over; the reasons are Hoppin's own (Hop error codes and descriptions are not), and the other checks (only null, values read from another transform, texts or patterns that are not allowed) stop the import with their names. Add sequence and Add value fields changing sequence become a `sequence` step (a database sequence, or a start and increment read from another transform, stops the import). Field splitter becomes a `split` step (field types and the enclosure are not carried over, and the parts stay text; add a `cast` step after it) and Split field to rows a `split-rows` step (“exclude the split field” adds a `remove` step; a row number without “reset per row” stops the import). Row denormaliser becomes a `pivot` step and Row normaliser an `unpivot` step. The pivot groups all rows with the same group values, not only neighbouring ones, so the Sort rows step in front of it can stay or go; its output is sorted by the group fields. The new columns keep the value column's type (target types and formats are not used), and aggregations other than none, sum, average, minimum, maximum, count and concatenate with commas stop the import. Analytic query becomes a `window` step with `lag` and `lead`; as in Hop, the rows of a group must come next to each other, so keep the Sort rows step in front of it. Merge rows (diff) becomes a `diff` step; it sorts both inputs itself, so the Sort rows steps in front of it can stay or go. Dimension lookup/update (with update) becomes a `dimension` step: insert fields become `fields`, update fields `update` and punch-through fields `update-all`; the changes are written in one transaction at the end (the commit size is not used). Lookup only, technical keys from a sequence or auto-increment, an alternative start date and the date-of-last-update field types stop the import.

A workflow (`.hwf`) becomes a [workflow](workflows.md), and every pipeline and workflow it runs is imported next to its Hop file (`load.hpl` → `load.hoppin.toml`; files that already exist are kept unless `--force`, and one that cannot be imported is reported without stopping the rest). The start action is dropped (the actions it leads to run first; its repeat schedule is not carried over, so schedule `hoppin run` with cron or the Task Scheduler). Pipeline, Workflow, SQL, File exists, Copy files, Move files, Delete file(s), Create folder, Write to log, Wait for (delay), Dummy, Success, Abort, Delete folders, Check files exist, File compare, Create file, Write to file, Set variables, Simple evaluation (of a variable; “between” becomes two checks), Evaluate table content (row count), Check DB connections and Shell (an inline script or a script file) are imported; hops keep their success / failure / unconditional setting. Actions marked to run the next actions in parallel get `parallel = true`. Copy / Move files keep “include subfolders” (`subfolders = true`), “destination is a file” (`to-file = true`) and what to do when the target exists (Copy: overwrite or leave it, Move: overwrite, leave it, or a unique name; `if-exists`); an action with several source folders becomes one action per source, run one after the other, whose failure goes where the Hop action's failure went. Their wildcards (regular expressions) are turned into `*` and `?` (a pattern that cannot be stops the import). Differences from Hop: Move files' “delete” and “move to another folder” when the target exists leave the file where it is (with a note); child pipelines get the parameters they declare as well as the listed ones; running once per result row, parameters from result fields and SQL from a file stop the import.

What Hoppin does not carry over (field formats, Excel templates and styles, a header switched off, ...) is listed on the screen and at the top of the file. A pipeline Hoppin cannot import yet stops with each transform and what it needs (for example “branches need the graph engine (roadmap Phase 2)”); nothing is written then. An existing output file is kept unless `--force`.

Database connections (`metadata/rdbms`) become `${NAME_URL}` parameters, such as `DWH_URL = "postgres://etl@db.example.com:5432/dwh"`. A password that is a variable stays a variable (`${DWH_PASSWORD}`, read from the environment); an encrypted or plain password is never written to the file, so set `DWH_URL` with the password in the environment. Project variables with PASSWORD, SECRET, TOKEN or KEY in their name are not copied either. PostgreSQL (and Redshift / Greenplum), MySQL, MariaDB, SQL Server, Oracle and SQLite connections are supported (Oracle by service name: a database name written `/ORCLPDB1` becomes `oracle://…/ORCLPDB1`, and a note asks you to check a SID); others stop with the reason. Table output with “specify database fields” becomes select + rename steps; “truncate table” becomes `truncate = true`, in the same transaction as the load. PostgreSQL bulk loader and MySQL bulk loader become `db-output` with their field mapping (load action TRUNCATE becomes `truncate = true`); MySQL's REPLACE option becomes `mode = "upsert"` and IGNORE becomes `mode = "insert-new"`, both on the table's primary key (a key twice in the file stops the load, where MySQL kept one of the rows). Insert / update, Update and Delete become `db-output` with `mode = "upsert"`, `"update"` or `"delete"` and their keys (only `=` key conditions); fields with “update = N” are inserted but not overwritten. Insert / update with “don't perform any updates” is not supported yet. Synchronize after merge becomes `db-sync` with its operation field and values (`flag`, `insert-when`, `update-when`, `delete-when`); a table name from a field is not supported. Parquet output becomes `parquet-output` (fields become select + rename steps; Snappy, ZSTD or uncompressed; dates or split parts in the file name and partitioned output stop the import). Parquet input reads file names from incoming rows in Hop, so it is not converted: use a `parquet-input` step with its `file`. File names on Amazon S3 (`s3://bucket/...`) and SFTP servers (`sftp://user@host/...`) are kept and work as they are; a password in an `sftp://` name is removed (set `HOPPIN_SFTP_PASSWORD` or use a key).

## `hoppin hop compare`

```sh
hoppin hop compare --hop ~/tools/hop --param YM=202611 sales.hpl -- -j sales -e dev
hoppin hop compare --hop-output out/sales_202611.csv sales.hpl   # Hop already ran
```

Runs the pipeline with Apache Hop (`hop-run` from the `--hop` folder or `HOP_HOME`, with `--runconfig local`, the `--param` values and everything after `--`) and with Hoppin, and compares the two outputs row by row. Hoppin writes its output to a temporary folder, so Hop's file is kept. Values are compared as text, except that equal numbers are equal (`12000`, `12,000`, `12000.00`), since Hop formats numbers with the field's format mask. The first differences are listed with row, column and both values. `--ignore-order` sorts both outputs first, for pipelines where Hop changes the row order (several copies of a transform). Exit status: 0 same, 2 different, 1 error. Text and Excel outputs are compared; comparing tables comes later.
