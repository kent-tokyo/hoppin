# Pipeline definitions

English | [Japanese](pipelines.ja.md)

A pipeline definition is a TOML file that lists the steps of a pipeline. Pipelines imported from Apache Hop (`hoppin hop import`), and later pipelines built in the web UI or from Python, all use this one format and run on the same engine:

```sh
hoppin run sales.toml
hoppin run --param YM=202612 sales.toml
hoppin run --check sales.toml      # check the columns of every step; write nothing
```

```toml
format = 1
name = "売上明細の取込"

[parameters]
YM = "202611"

[[steps]]
name = "売上明細"
type = "excel-input"
file = "data/売上明細表_${YM}.xlsx"
sheet = "明細"

[[steps]]
name = "対象行"
type = "filter"
condition = "金額 >= 0 and 区分 in ('通常', '返品')"

[[steps]]
name = "列名"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out/売上_${YM}.csv"
```

Without `[[hops]]`, steps run in the order written: an input first, transforms, an output last. With `[[hops]]` a pipeline is a graph (see [Graphs](#graphs)). Relative paths are relative to the definition file.

For a step with incoming rows, **Cache input rows** runs the preceding steps separately for each incoming route and keeps a typed snapshot in server memory. Change the selected step and choose **Preview cached rows** to run that step again without rereading its inputs; this does not run downstream steps or write the pipeline's output files. The cache is replaced by the next cache, removed when the server stops, and can be cleared explicitly. It supports up to four distinct incoming sources, each with at most 20,000 rows and approximately 2 MiB of row data. Upstream definition, parameter or environment changes require a new cache; changes to external files are intentionally not reread. Repeated routes from the same source are not supported. Cached previews refuse steps that change external data. For a single-input transform, enter a **Break when** expression and start debugging to pause before each matching input row. The inspector shows the row, including NULLs, and can continue to the next match or cancel. This is a bounded cached preview, not a paused production run: it does not run downstream steps or write pipeline output files. Only one debug session is kept at a time; clearing or replacing its cache cancels it.

The column editor can search input names (ignoring case, width and kana differences). In `select` and `remove`, the bulk buttons affect only matching input columns; other selections and missing-column warnings remain. Newly selected columns are appended in input order, preserving the existing selection order.

In a `select` step, read the input columns in the column editor, then drag selected columns or use the arrow buttons to change their output order. The order is saved in the step definition.

In the editor, select a step and open **Data flow → Column lineage** to trace a named output column through select, remove, rename, cast, constant, calc, filter, sort and pass steps. The trace uses the definition only: it shows possible value dependencies, not row selection or evidence of execution. Input columns from external files or databases are not verified, and name collisions can yield multiple candidates. Joins are traced only when their input schemas are known from the definition; lookups show their source column, matching keys and possible default or NULL. Unsupported steps and special routes stop the trace; a displayed limit means the result is incomplete.

**Comparing definitions.** In the web editor, choose **Definition diff**, capture the current definition as the baseline, make changes or open another definition, and choose **Compare current**. Added and removed TOML lines include layout and metadata as well as execution settings. A warning appears if the editor changes after comparison; compare again to refresh it. The baseline is kept only in the current page and is lost on reload. Comparisons are limited to 2,000 lines and 500,000 characters per definition. This compares definitions, not output data.

## Steps

| Type | Settings |
|---|---|
| `csv-input` | `file`; `encoding` (detected if left out), `delimiter` (detected; `\t` for tab), `header` (`true` / `false`, detected) `skip-leading` drops records before the header or data, and `skip-trailing` drops records at the end. Both default to 0 and count parsed CSV records. `file-name-column` adds a first column with each row's full file path. `refuse-text` stops the run at a value that holds that text (used for Hop's escape character). Excel's first line `sep=;` (also `,`, tab, `|`) sets the delimiter. `min-file-rows` requires at least that many parsed data rows in each matched file (default 0). `structure` (`auto`, or a rules file from `inspect --structure-out`) reads a [report-style file](csv-structure.md); `header-join` joins header rows and `skip-total-rows` drops total rows. `missing-columns` lists the output columns when an optional local file or mask has no match; inaccessible directories and broken links remain errors. A minimum does not check expected filenames, freshness, or rows after transformations, and does not undo immediate side effects. |
| `json-input` | `file`; `format` (`lines`: one object per line, `array`, `yaml`: a list, one mapping or several `---` documents, each one row; detected, `.yaml` / `.yml` files are YAML; `hop-yaml` is used for imported Hop YAML inputs, where selected lists are aligned by position and scalar values are repeated; nested list values are not supported), `path` (where the array of rows is, `data.items`; `"$"` reads a document that is one object as one row), `columns` (default: every key of the first 1,000 rows). Nested objects become columns with dots (`customer.name`), arrays stay JSON text; numbers keep their digits (`0.10`, `12345678901234.567`). `explode` makes an array inside each record into rows: see [Arrays into rows](#arrays-into-rows) |
| `yaml-fields` | `column` contains YAML text; `fields` maps new column names to dotted paths and `[*]` array wildcards. Original columns are kept; selected lists are aligned by position and singleton values repeat. Empty input adds no rows; invalid YAML is rejected. Nested list values and filters are not supported. |
| `xml-input` | `file`, `loop` (the element that makes one row: `/orders/order`; without the leading `/`, at any depth), `fields` (column = path inside that element: `{ id = "@id", customer = "customer", city = "address/city" }`). Every column is text (add a `cast` step for other types); a missing element or attribute is NULL. Paths are element names separated by `/`, `.` for the element itself and a final `@attribute`; `ns:name` also matches `name`, and `*[name()='x']` matches only the name as written. An attribute of an element above the row is read with `../@id`, `../../@id` or `/root/@id` (the root element). Any other absolute attribute path outside the rows, such as `/order/header/@date`, gives every row the first value in the document. The file is read as a stream, so large files are fine |
| `parquet-input` | `file`; `columns` (default: all, in the file's order). Parquet `DECIMAL(p,s)` reads as an exact decimal, integers as integers, `DATE` as dates, timestamps as timestamps (one stored with a time zone is read as UTC), lists, structs and maps as JSON text, binary as `0x...`, other types as text; a second column of the same name gets `_1` |
| `parquet-read` | `file-column`, `columns = { name = "string" }`: reads the Parquet file each row names and adds its columns; a row without a name is passed over |
| `fixed-width-input` | `file`; `fields` (in order: `{ name, width, align = "right", pad = "0", trim }`; `width` is in bytes of the file's encoding, a field without `name` is filler; the padding is removed when read, so set `trim = false` to keep the leading zeros of a zero-padded code), `encoding` (UTF-8 if left out, for example `cp932`; not UTF-16), `records` (`lines` default, or `fixed`: records follow each other with no line breaks), `starts-with` (read only records that start with this, such as the data records of a Zengin file), `skip-header`, `skip-footer`, `allow-short`. A record that does not have the fields' length is an error. Every value is text; add a `cast` step for types. Host (mainframe) files: see below. Instead of `fields`, `copybook` names a COBOL copybook (UTF-8 or Shift_JIS, relative to the pipeline) and `record` picks a record when it has several: `PIC X` / `N` / `9` and edited pictures, `COMP`, `COMP-3`, `SIGN ... SEPARATE`, `OCCURS n` (`NAME_1`, `NAME_2`), `REDEFINES` (the first definition is used) and `FILLER` are read. Unsigned whole numbers without `V` stay text, so leading zeros are kept. `OCCURS DEPENDING ON`, `SYNC` and floating point are refused. Packed and binary fields need `records = "fixed"` |
| `spss-input` | `file` (`.sav`, `.zsav`); `columns`, `encoding` (to override the file's own). Values are the stored codes, not their value labels; user-defined missing values are kept as stored; SPSS dates and times become dates and times. Encrypted and `.por` files are not read |
| `stata-input` | `file` (`.dta`); `columns`, `encoding` (for files older than Stata 14, Windows-1252 if left out). Values are the stored codes, not their value labels; `.`, `.a`–`.z` are null; `%td` and `%tc` become dates and times, and `%tw`, `%tm`, `%tq`, `%th`, `%ty` the first day of the period |
| `shapefile-input` | `file` (the `.shp`, with its `.dbf` beside it; or a zip holding them); `columns`, `encoding` (of the attributes, as for `dbf-input`). Each row has the attributes and a `geometry` column with the shape as WKT (`geometry_wkt` if the table already has `geometry`). Coordinates are as stored: the `.prj` projection is not applied. Multipatch shapes are not read |
| `dbf-input` | `file` (dBase III / IV, Visual FoxPro, with memo files); `encoding` (from the `.cpg` file or the header's language byte if left out), `columns`, `include-deleted`. Numbers are read exactly. VFP tables with nullable columns are not supported |
| `geojson-input` | `file` (a FeatureCollection or a Feature); `columns`. Each row has the properties (and `id`) and a `geometry` column with the shape as WKT. A column of whole numbers is `integer`, `true` / `false` is `boolean`, everything else is text (nested values as JSON) |
| `geopackage-input` | `file` (`.gpkg`); `table` (needed when it has several); `columns`. Shapes become WKT in a `geometry` column, with coordinates as stored. `INTEGER` columns are `integer`, `BOOLEAN` is `boolean`, the rest text (blobs as hex). Every row of the table is read, and the run fails if the count differs from the table's. Curved shapes are not read |
| `ltsv-input` | `file` (one record per line, `label:value` parts separated by tabs); `encoding` (`utf-8` by default), `columns`. The columns are the labels found on any line, all text |
| `avro-input` | `file` (an Avro object container); `columns`. Decimals are exact, nested records, arrays and maps become JSON text |
| `access-input` | `file` (`.mdb` or `.accdb`); `table`; `columns`, `password`. Read only |
| `arrow-input` | `file` (an Arrow IPC file, also called Feather version 2, or an Arrow stream); `columns`. Types as for Parquet |
| `regex-input` | `file`; `pattern`, a regular expression with one named group per column (`'(?<ip>\S+) (?<status>\d+)'`) that must match the whole line; `encoding`, `skip-header`, `unmatched` (`error` default, `reject` keeps the line with the rejected rows, `skip` leaves it out). Empty lines are skipped, all columns are text |
| `sas-input` | `file` (a SAS data set, `.sas7bdat`); `columns`; `encoding` (to override the one the file declares). Read only. Value labels from format catalogs are not applied |
| `firebird-input` | `url` (`firebird://user:password@host:3050/path/to/data.fdb`, or a database alias after the host; password also from `HOPPIN_FIREBIRD_PASSWORD`); `query` (a `SELECT`) or `table`. Firebird 3 or later. `NUMERIC` and `DECIMAL` keep every digit |
| `cassandra-input` | `url` (`cassandra://user:password@host1,host2:9042/keyspace`, `cassandras://` for TLS, private authority in `HOPPIN_CASSANDRA_CA`; password also from `HOPPIN_CASSANDRA_PASSWORD`); `query` (`SELECT ...`) or `table`. Cassandra and ScyllaDB. `decimal` and `varint` are read as text with every digit (add a `cast`); collections and user types as JSON |
| `dynamodb-input` | `url` (`dynamodb://ap-northeast-1`, or `dynamodb+http://localhost:8000` for another endpoint); `table`. Keys come from `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`, as for S3. The whole table is scanned (it costs read capacity) and every attribute becomes a column: whole numbers as `integer`, `true` / `false` as `boolean`, other numbers as text with every digit (add a `cast`), lists, maps and sets as JSON |
| `clickhouse-input` | `url` (`clickhouse://user:password@host:8123/database`, `clickhouses://` for TLS); `query` (`SELECT ...`, without its own `FORMAT`) or `table`. 64-bit integers and decimals keep every digit. A query that fails partway stops the run. A user with `readonly = 1` is refused; use `readonly = 2` |
| `elasticsearch-input` | Elasticsearch or OpenSearch. `url` (`http://user:password@host:9200` or `https://`; `HOPPIN_ELASTICSEARCH_PASSWORD` or `HOPPIN_ELASTICSEARCH_API_KEY`), `index` (a name, alias or pattern), `query` (the search API's query as JSON), `columns`. The columns are `_id` and the top-level fields of the mapping; objects are JSON text, which the output writes back as JSON into object, nested, geo and vector fields. A list in a field of another type is read as JSON text and written back as that text. A search that timed out or failed on a shard stops the run |
| `trino-input` | `url` (`trino://user@host:8080/catalog/schema`, `trinos://` for TLS, which a password needs; `HOPPIN_TRINO_PASSWORD`); `query` or `table`. Decimals are exact; timestamps with a time zone are read as text; a timestamp with more than 9 digits after the second is an error (cast it in the query). Reaches Hive, Iceberg and Delta Lake tables through Trino |
| `rest-input` | `url`; `headers` (`{ Authorization = "Bearer ${API_TOKEN}" }`), `method` (`GET` default, `POST` with `body`), `path`, `columns` and `explode` as in `json-input`. Pages: `next` (where the response gives the next page's URL, `links.next`; with `cursor-param = "cursor"` the value is a cursor sent back as that query parameter), or `page-param = "page"` (from `page-start`, default 1, until a page has no rows), or else the `Link: rel="next"` header; `max-pages` (default 1000) stops a run that never ends. HTTP 429 and 5xx are retried 3 times (`Retry-After` is honored). Messages show the URL without its query; headers are never shown |
| `excel-input` | `file`; `sheet` (first sheet if left out), `header-row` (1-based; `0`: no header; detected if left out), `range` (cells to read, `B3:F200`; `B3:F` to the last row), `columns` (names by position that replace the sheet's; only these are read) |
| `db-input` | `url`; `query` (`SELECT ...`) or `table` (`schema.table`, read whole); `incremental` (a column: read only rows after the last run), `incremental-key`, `lookback`, `incremental-nulls` (see [Incremental loads](#incremental-loads)) |
| `select` | `columns = ["a", "b"]`: keep these columns, in this order |
| `remove` | `columns = ["a"]`: drop these columns |
| `rename` | `columns = { "old" = "new" }` |
| `constant` | `columns = { "name" = "value" }`: add columns with a fixed text |
| `cast` | `columns = { "amount" = "decimal(12,2)" }`: `string`, `integer`, `decimal(p,s)`, `float`, `boolean`, `date`, `timestamp`; a value that does not fit rejects the row. `integer` and `decimal` also take scientific notation (`1.5E+05`), exactly |
| `filter` | `condition`: keep matching rows |
| `hop-row-status` | Ordered `cases` and `otherwise` set `continue`, `skip`, or `error`. `string-fields` requires String schema for JavaScript text comparisons. |
| `hop-year-guard` | `field`, `year`, optional `footer-values`: require a real `YYYY/MM/DD` or `YYYY-MM-DD`, keep the configured year, skip other years and named footer rows, and stop on missing or invalid dates. |
| `calc` | `columns = { "税込" = "round(金額 * 1.1)" }`: set columns from [expressions](#expressions); an existing column is replaced, a new one is added at the end; later columns can use earlier ones |
| `map` | `column`, `values = { "A" = "法人", "B" = "個人" }`; `to` (write to this column instead), `default` (for values not in the table; without it the value is kept, or empty with `to`). The key `""` matches empty values |
| `if-null` | `columns = { "備考" = "なし", "数量" = "0" }` and / or `all = "0"`: fill empty values; the value is converted to the column's type (a value that does not fit stops the run before it starts) |
| `sort` | `columns = ["支店", "金額 desc"]`: sort rows (`desc` for descending, `ignore-case` to compare text without letter case, as in `"名前 desc ignore-case"`; empty values first, numbers by value, text by code point; equal rows keep their order); `memory` (see [sorting and grouping](#sorting-and-grouping)) |
| `group-by` | `group = ["支店", "月"]`, `aggregates = { "売上" = "sum(金額)", "件数" = "count()" }`: one row per group, sorted by the group columns; without `group`, one row for all rows; `memory` |
| `sql` | `sql`: a `SELECT` over the rows of the step before; `with` (a second step whose rows are another table), `memory`. See [SQL](#sql) |
| `unique` | `columns = ["伝票番号"]` (all columns if left out): keep the first row of each value, drop the rest. Every distinct value is held in memory (about 6 GB for 100 million short keys); for more, `sort` by the columns, then `unique-consecutive` |
| `unique-consecutive` | `columns = ["伝票番号"]` (all columns if left out): keep the first row of each consecutive group; `count = "件数"` optionally adds the group size. Used for imported Hop Unique Rows. |
| `join` | `left`, `right` (step names), `keys = ["商品コード"]`; `right-keys` (when the right columns have other names), `how` (`inner`, the default; `left`, `right`, `full`; `cross` takes no `keys`), `memory`. See [joins and lookups](#joins-and-lookups) |
| `lookup` | `from` (the step with the lookup table), `keys = { "商品コード" = "コード" }` (main column = lookup column; `["コード"]` when the names are the same), `values = ["商品名"]` or `{ "名前" = "商品名" }` (lookup column = new column), `defaults = { "商品名" = "不明" }`, `keep = "first"` (a key found more than once takes its first row; default `"last"`), `memory`. Match modes, periods and similar keys: see [generic ETL reliability](generic-reliability.md) |
| `fuzzy-cluster` | `columns`, `block-by`, `threshold`, `normalize`, `nulls-equal`, output column names and `memory`; retains input rows with connected-component candidate metadata ([details](generic-reliability.md#candidate-clustering)) |
| `fuzzy-lookup` | `from` (the step with the lookup table), `column`, `lookup-column`, `algorithm` (`levenshtein`: edits between the texts, within `min`..`max`, default 0..5; `soundex`: equal US Soundex codes), `mode` (`closest`, the default; `all`: a row per match; `concat`: matches joined with `separator`), `max-matches` (10, at most 100), `case-sensitive`, `match-column` (`match`), `score-column`, `values = [{ column = "name", name = "new name" }]` (not with `concat`). A row without a match keeps empty columns. As Hop's Fuzzy match |
| `json-block` | `fields` (`[{ element = "id", column = "id" }]`), `key` (default `data`), `size` (0: all rows), `column` (default `json`). Every `size` rows give one row, the last of them, with the JSON `{"data":[{…}]}` added, as Hop's JSON Output writes it. Dates have to be text already |
| `text-chunk` | Splits `column` into chunks of at most `size` characters (1000), one row each: `strategy` `character` (cut at whitespace, `overlap` 200), `paragraph` (at empty lines or `separator`) or `markdown` (sections under their heading path). `chunk-column` (`chunk_text`), and optionally `index-column`, `position-column`, `id-column` (from `source-id-column`, else numbered), `count-column`. An empty text gives one row with an empty chunk. As Hop's Text Chunker |
| `db-lookup` | `url` and `table` (or `query`), then the settings of `lookup` without `from`: the table is read once at the start. See [joins and lookups](#joins-and-lookups) |
| `db-query` | `url`, `query` with `?` for values, `params` (the columns for the `?`s, in order; `["*"]` = every column). Runs the query once per row and adds its columns (`first-row = true`: only the first row it returns): a row the query returns several rows for becomes several rows, one it returns nothing for is dropped (kept with empty columns with `outer = true`). `keep-input = false` outputs only the query's columns. `execute = true` runs the SQL (statements split by `;`, each filled from the first value on) for its effect and passes the rows on unchanged; `query-column` (with `execute`, instead of `query`) takes the SQL from that column of each row. `inserted`, `updated`, `deleted` and `read` name columns that get how many rows the statements changed (MERGE counts as updated) or read. With `execute`, the step may end a branch. Values are written into the SQL as quoted literals. For a whole table read once, `db-lookup` is faster. `transaction = true` (with `execute`; PostgreSQL, SQLite, MySQL and MariaDB) runs all rows in one transaction, committed when the run succeeds. On MySQL and MariaDB only `SELECT`, `INSERT`, `UPDATE`, `DELETE`, `REPLACE`, `WITH`, `VALUES` and `SET @name` are allowed, since other statements can commit by themselves, and tables must use a transactional engine such as InnoDB (a statement that writes to another, or through a view that reads one, is refused before it runs; this needs `SHOW VIEW` on the view, and what a trigger writes is not checked). With it, `batch-size = 500` (PostgreSQL, no row counts) sends the statements of up to that many rows in one round trip; an error still names its row, but later steps may already have received up to that many rows when it is reported |
| `ldap-input` | `url` (`ldap://host:389` or `ldaps://host:636`), `user`, `password` (leave `user` out for an anonymous search), `base`, `filter`, `scope` (`subtree`, `one`, `object`), `attributes` (`{ column = "attribute" }`; `dn` is the entry's name). One row of text per entry; several values are joined with `separator` (`;`). `hex` lists columns given as hexadecimal text; `page-size`, `limit`, `time-limit`. A server that gives no answer for 60 seconds ends the run. Needs a build with `--features ldap` |
| `ldap-output` | `url`, `user`, `password` as above; `operation` (`insert`, `upsert`, `update`, `add`, `delete`, `remove-attribute`, `rename`), `dn` (column), `attributes` (`{ column = "attribute" }`; a value is split at `separator` into several), `update` (columns an `upsert` writes to an existing entry), `new-dn` and `delete-old-rdn` for a rename, `fail-if-missing`. Rows are written one by one, without a transaction |
| `mongodb-input` | `url` (`mongodb://host:27017` or `mongodb+srv://…`), `user`, `password`, `auth-database`, `database`, `collection`; `query` (a filter, or a list of stages with `pipeline = true`), `projection`, `columns` (`{ column = "items[0].name" }`), `document` (a column with the whole document as JSON). Needs a build with `--features mongodb` |
| `mongodb-output` | the same connection keys; `fields` (`{ column, path, match, operator, when, json, null }`), `truncate`, `update`, `upsert`, `multi`, `batch-size` (100). Without `update` each row is inserted; with it, documents are found by the `match` fields and replaced, or changed with the fields' `operator` (`$set`, `$inc`, `$push`, …); `when` is `insert` or `update` for a change that applies only then |
| `mongodb-delete` | the same connection keys; `conditions` (`{ path, operator, column, column2, json }`; `=`, `<>`, `<`, `<=`, `>`, `>=`, `between`, `is null`, `is not null`) or one `query`. A row with an empty value in a condition removes nothing |
| `neo4j-csv` | `folder`, `source` (the middle of the file names), `prefix`, `header` (`neo4j-admin`, the default, or `plain` column names), `from` and `to` nodes (`{ labels = [{ value = "Person" }], properties = [{ name = "id", column = "person_id", type = "string", primary = true }] }`; `type` is `string`, `integer`, `float` or `boolean`), `relationship` (`{ value = "KNOWS" }` or `{ column = "type" }`, with its `properties`), `only-relationships`, `unique` (`none`, `first` or `last`: write a node or relationship seen twice once), `filename-column`, `file-type-column`. Writes the CSV files of Hop's Neo4j Generate CSV under `<folder>/import/` when the input ends, replacing files of the same name, and gives one row per file |
| `neo4j-cypher` | `url` (`neo4j+http://user:password@host:7474/database` or `neo4j+https://` for Neo4j; `bolt://` or `bolt+s://` for Memgraph; `falkordb://host:6379/graph` or `falkordbs://`; `age://user:password@host:5432/database/graph` for Apache AGE, with `?create=true` to make the graph. FalkorDB commits each statement by itself and returns lists as text such as `[a, b]`), `query` (Cypher) or `query-column`, `params` (`{ name = "column" }`, sent as `$name`), `param-types` and `returns` (`{ name = "string" }`; `string`, `integer`, `number`, `boolean`; `param-types` also takes `list` (text split at commas), `list:;` and `vector`), `name-columns` (`{ n0 = "column" }`: each `` `{{n0}}` `` in the statement becomes that column as a quoted label or relationship type). Runs the statement once per row over HTTP (the Query API of Neo4j 5.19 and later, the older HTTP API before that). With `returns`, each returned record becomes a row with those columns added; without it, the rows go on unchanged. `unwind = "events"` sends `batch-size` rows (default 1000) as one list `$events`, and outputs only what the statement returns (`keep-input = true` passes the rows on instead). With `returns` and without `unwind`, `keep-unmatched = true` keeps a row the statement returns nothing for, with the new columns empty; a row whose `vector` parameter is empty is then not sent. A `sql` or `check-db` workflow action with such a `url` runs Cypher: statements separated by a `;` at the start of a line, in one transaction |
| `switch` | `column`, `cases = { "通常" = "売上処理", "返品" = "返品処理" }` (value = next step; `""` matches empty values); `default` (the next step for other values; without it they are left out), `contains = true` (a case matches when the value contains it; the first matching case wins). Every step named needs a hop from the switch |
| `append` | `head`, `tail` (step names): all rows of `head`, then all rows of `tail` (the same columns); `memory` (tail rows wait within it, then in temporary files) |
| `validate` | `rules = [{ column = "金額", required = true, min = "0" }, ...]`; `all = true` (report every broken rule of a row, not only the first). See [validation](#validation) |
| `sequence` | `column` (a new integer column); `start` (1), `increment` (1), `max` (after it, start again), `reset = ["顧客"]` (start again when these columns change from the row before) |
| `mask` | `columns = [{ column = "name", prefix = "fn", start = 1000, remember = true }]`: replaces each value with the prefix, a running number and `suffix` (personal data out of test and analysis copies). `remember = true`: the same value always gets the same masked value in a run, also across columns that name the same `pattern`; `trim` and `ignore-case` for how values compare; `token = "uuid"` for a random UUID instead of the number (text columns); `value = "null"` / `"empty"` to blank the column. NULL and empty values stay as they are. Number columns get the number without prefix (Hop's Mask fields) |
| `split` | `column`, `separator = ","` or `pattern` (a regular expression), `into = ["都道府県", "市区町村"]`: the parts go to these text columns, in place of the column (`keep = true` keeps it; add `append = true` to put the new columns at the end, as imported Hop Field Splitter does); missing parts are empty, extra parts are left out |
| `split-rows` | `column`, `separator` or `pattern`: one row per part; `to` (a new column for the part, instead of replacing the column), `number` (a new column with the part's position, 1, 2, ...), `enclosure` (with `separator`: a part may be enclosed, `enclosure = '"'`, so `a,"b, c"` gives `a` and `b, c`; a doubled enclosure inside is one character) |
| `file-exists` | `column`: local path column; `result`: boolean output column; optional `file-type`: text output column (`file`, `folder` or NULL). Relative paths use the definition folder. Remote URLs, non-text paths, unresolved variables, inaccessible paths and unrecognized file types are rejected. |
| `clone-rows` | `count` or `count-column`: emit the original row followed by that many copies. `flag` adds a boolean identifying copies, and `number` adds their number starting at 1 (0 for the original). An invalid or NULL count-column value rejects the row. |
| `detect-last-row` | `column` adds a boolean which is true only for the last input row. With no column it passes rows unchanged. |
| `xml-explode` | `column` holding XML text (with `from-file = true`: the name of an XML file): one row for every element `loop` finds, keeping the input columns and adding `fields` (`{ id = "@id", name = "name" }`, paths as in `xml-input`). A row whose XML has no such element makes none; an empty value stops the run, as in Hop |
| `json-explode` | `column` holding JSON text: one row per element of its array; `path` (where the array is inside the JSON, `items` or `$.data.items`; default: the JSON itself), `fields` (new text columns from each element, `{ sku = "sku", "品名" = "product.name" }`, in place of the JSON column; without `fields` the element replaces the column), `number` (a new column with the element's position), `keep-empty` (default `true`: a row whose array is empty or missing stays as one row with empty values; `false` leaves it out), `keep = true` (keep the JSON column, with `fields`). See [Arrays into rows](#arrays-into-rows) |
| `pivot` | `key` (the column whose value picks the new column), `columns = ["4月", "5月"]` (key values; each becomes a column) with `value = "金額"`, or entries `{ key = "4月", name = "4月売上", value = "金額", aggregate = "sum" }`; `aggregate` (how values of the same group combine: `last`, the default, `sum`, `count`, `avg`, `min`, `max`, `first`, `concat`), `group` (group columns; all columns but the key and values when left out), `memory`. One row per group, sorted by the group columns; the key and value columns are left out, and other columns take the group's last value |
| `unpivot` | `key` (a new column for the label), `columns = ["4月", "5月"]` with `value = "金額"` (each column becomes a row: the column name in `key`, its value in `value`), or entries `{ column = "4月売上", key = "4月", value = "売上" }` (several value columns: columns with the same `key` go to one row). The listed columns are left out; a value column whose sources have different types becomes text |
| `window` | `columns = { "前回" = "lag(金額)", "次回" = "lead(金額)", "2つ前" = "lag(金額, 2)" }`: the value of a column in an earlier (`lag`) or later (`lead`) row, empty where there is none; `group = ["顧客"]` (start again when these columns change). Rows of a group must be next to each other: put a `sort` step in front. Only as many rows as the largest offset are held |
| `repeat` | `columns = [{ to = "店舗", from = "店舗" }]` (each with `when`); `group` (columns whose change starts over). Carries a value down to the following rows (fill down, as in reports where a value is only written on the first row): `to` takes `from`'s value when `when` says so and keeps its last value otherwise. `when = "not-null"` (default: take it when it is not empty), `"first"` (only on the group's first row) or a condition (`"区分 = 'A'"`). Rows of a group must be next to each other |
| `diff` | `reference` (the step with the old rows), `compare` (the step with the new rows), `keys = ["コード"]`; `values` (columns compared; all but the keys when left out), `flag` (the new column, `flag` by default), `changes` (a new column with what changed as JSON: `{"changes":[{"name":{"from":"a","to":"b"}}]}`, empty list when nothing did), `keep` (columns copied from either version after the flag: `keep = { old_name = "reference.name", new_name = "compare.name" }`; NULL when that version has no row), `align = true` (the inputs may have different columns: the output has the old rows' columns, then the new rows' other columns, and a column a row's version lacks is NULL), `memory`. Adds `identical`, `changed`, `new` or `deleted` to each row: deleted rows are the old rows, the others the new rows, with the old rows' columns, sorted by the key. Both inputs are sorted by the step itself (within `memory`, then in temporary files) |
| `dimension` | `url`, `table`, `keys = { "顧客コード" = "code" }` (the natural key: row column = table column), `key = "customer_tk"` (the technical key column); new keys are the table maximum plus one, or `technical-key = "uuid"`, or `key-from = "column"` to take them from a row column; `fields` (a change adds a version), `update` (a change overwrites the current version), `update-all` (a change overwrites every version), `output` (the column the rows get the technical key in; `key` by default), `version`, `valid-from` / `valid-to` (`date_from` / `date_to`), `date` (the row column with the date of a change; the run's start by default), `start` / `end` (`1900-01-01 00:00:00` / `2199-12-31 23:59:59`), `trim` (`true` by default). With `valid-from = ""` and `valid-to = ""` (no `fields`, `version` or `date`) the table keeps no history: known keys get their technical key and new ones are added. See [dimensions](#dimensions) |
| `sftp-upload` | `host`, `port` (22), `user`, `password` (or `HOPPIN_SFTP_PASSWORD` or a key), `source` (column with the local file), `folder` (column with the folder on the server, created if missing), `name-column` (column with the name there; the local name by default), `delete-source = true` or `move-to` (column with the local folder to move the file to). Sends one file per row; rows pass through. The server's host key must be in `known_hosts` |
| `pass` | nothing (keeps the place of a Hop Dummy transform). May end a branch: the rows are dropped |
| `data-grid` | `columns = ["店舗", "金額"]`, `rows = [["東京", "1200"], ["大阪", ""]]`: rows written in the definition (an input; all text, an empty value is NULL; add a `cast` step for numbers and dates); `repeat` (send the rows this many times, default 1) |
| `abort` | `threshold` (rows allowed through, default 0), `message`: when more rows arrive, the run stops with an error and nothing is written (for checks: a filter's `false` route into `abort`). May end a branch |
| `log` | `columns` (default: all), `limit` (rows printed), `message`: prints the rows that pass to standard error and passes them on. May end a branch |
| `http` | One request per row; the response is added as columns. `url` (the same for every row; may use `${...}`) or `url-column`; `method` (`GET` default, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`, or a server's own method such as `LIST`) or `method-column`; `headers` (fixed, `{ Authorization = "Bearer ${API_TOKEN}" }`), `header-columns` (`{ X-Request-Id = "id" }`: header = column), `params` (`{ q = "商品名" }`: query parameter = column; NULL leaves it out), `body-column` (sent as the body, `content-type` default `application/json`), `form-columns` (`{ id = "id" }`: field = column, sent as a form-encoded body; NULL leaves the field out). Adds `result` (the response body; rename with `result = "..."`) and, when named, `status` (HTTP code), `time` (milliseconds) and `response-headers` (a JSON object). Any HTTP status is kept as it is; 429 and 5xx are retried 3 times first. A request that cannot be sent (host not found, refused, timed out) rejects the row (use a `when = "error"` hop to keep it). Requests are sent while the run goes, not at the end, so a failed run may already have sent some. May end a branch |
| `run-each` | Runs another pipeline or workflow (`file`, a `.hoppin.toml`) once per row, before the next row; `file-column` instead takes the file from a column on each row (a `.hpl` / `.hwf` name runs the `.hoppin.toml` imported next to it). `params` sets its parameters from columns (`{ YM = "month" }`: parameter = column), `values` from fixed text (`{ MODE = "daily" }`, `${NAME}` filled in); it also gets this pipeline's values for the names it uses. Rows pass on unchanged. A child that fails stops the run, unless `result` (true / false), `errors` (0 / 1) or `message` (the error, NULL when it worked) name columns to add: then every row passes on with the outcome. Each child writes its outputs when it finishes, even if this run fails later. `group = ["key"]` (rows of a group next to each other) or `group-size = 100` runs the child once per group instead, handing it the group's rows as result rows (`from-result`; the parameters come from the group's first row; a group also ends where the `file-column` value changes); `results = { total = "integer" }` then outputs the rows the child hands back with `to-result` (these columns and types) instead of the input rows. May end a branch |
| `set-variables` | `columns = { "合計" = "TOTAL" }` (column = variable), `defaults = { TOTAL = "0" }`: passes rows on and keeps the values of its one row as variables; in a [workflow](workflows.md), the actions after the pipeline get them as `${TOTAL}`. No row (or an empty value) gives the default, or empty; more than one row stops the run. May end a branch |
| `to-result` | (no settings) passes rows on and hands them to the [workflow](workflows.md): the next pipeline action reads them with `from-result` (Hop's Copy rows to result). Values are handed on as text. May end a branch |
| `from-result` | `columns = ["code", "qty"]` (without it, the columns handed on): an input that reads the rows the pipeline before handed on with `to-result` (Hop's Get rows from result). A column those rows do not have is NULL; values are text (add a `cast`). Run on its own, it gives no rows |
| `detect-empty` | nothing: sends one row of NULLs when its input has no rows, and nothing when it has some |
| `file-list` | `folder`; `pattern` (`*` and `?`, default `*`), `subfolders` (false), `types` (`files`, `folders` or `all`; default `files`), `fail-if-none` (false), `content` (false), `exclude-regex` (omit names that match the whole regular expression; matching folders are still traversed), `regex` (instead of `pattern`: a regular expression for the whole file name, such as `"main-[0-9]+-.*\\.hwf"`): one row per match, sorted, with `filename` (full path), `short_filename`, `path`, `type` (`file` or `folder`), `size`, `lastmodifiedtime` (UTC) and `extension`; `content = true` adds a `content` column with each file's text (UTF-8, read one file at a time); `hop-columns = true` gives every column of Apache Hop's Get File Names in its order, adding `exists`, `ishidden` (the name starts with a dot), `isreadable`, `iswriteable`, `uri` and `rooturi` (an input) |
| `properties-input` | `file`; `required` (true; `false` gives no rows when the file is missing): one row per entry of a Java `.properties` file, with `key` and `value` (comments, `=` / `:` / blank separators, continued lines and `\uXXXX` escapes as Java reads them; a key given twice keeps its last value) (an input) |
| `kafka-input` | `servers` (`"host:9092"`, comma-separated), `topic`; `from` (`"earliest"`, the default, or `"latest"`), `idle-ms` (stop after this long without a new record, default 5000), `max-ms`, `max-rows`. Reads the records of every partition of the topic: columns `key`, `message` (text), `topic`, `partition`, `offset`, `timestamp` (milliseconds). There is no consumer group: each run starts again at the earliest (or latest) records and commits nothing. Plain-text connections only (no TLS / SASL yet) |
| `kafka-output` | `servers`, `topic` (or `topic-column`: each row's topic), `message` (the column sent as the record's value), `key` (optional; records with the same key go to the same partition). Sends each row as a record (in batches of 1,000) and passes it on; records are sent as the rows go, not at the end of the run. May end a branch |
| `csv-output` | `file`; `encoding` (UTF-8), `delimiter` (`,`). `header-when-empty = true` (with `hop-compat`) writes the header although no row came. `file-column = "name"` writes one file per value of that column (`file` holds `{value}`; the column is not written; all files appear together when the run succeeds; at most 500) |
| `excel-output` | `file` (`.xlsx`) |
| `json-block-output` | `file`, `fields` and `key` as for `json-block`, `size`, `create-empty` (an empty file when there are no rows). Writes the blocks as files, as Hop's JSON Output does: with `size`, `name_0.json`, `name_1.json` and so on; without it, `file` |
| `json-output` | `file`; `format` (`lines` default, or `array`). Numbers are written with their exact digits, dates as ISO text |
| `xml-output` | `file`, `template`: the XML document with `{column}` where a value goes (in text or an attribute) and `hoppin:each` on the elements that repeat: `"row"` makes one element per row, column names (`"customer"`, or `"region, customer"`) one element per run of rows with the same values (sort the rows by them first). Repeating elements lie on one path from the top element; the others are written once inside their parent, with the first row's values. `<hoppin:xml column="extra"/>` copies XML held in a column (`strip="true"` drops its outer element); `{{` and `}}` write braces. A NULL `{column}` leaves out its attribute and writes the element empty (`<qty/>`), or leaves it out with `empty-elements = false`. `compact = true` writes no line breaks. Rows are written as they come. See the example below |
| `parquet-output` | `file`; `compression` (`snappy` default, `zstd`, `none`); `rows-per-file` starts a new file after that many rows, with `{split}` in `file` becoming `0001`, `0002`, ... (up to 500 files). Column types come from the rows' types: `decimal(p,s)` → `DECIMAL(p,s)`, integer → `INT64`, date → `DATE`, timestamp → microseconds without a time zone, text → UTF-8 string. Add a `cast` step to set a type; a value with more decimals than its column is an error, never rounded. 1M rows in about 1.2 s (7 MB from a 37 MB CSV) |
| `fixed-width-output` | `file`; `fields` as for the input, `encoding`, `line-ending` (`crlf` default, `lf`, `none`). A value longer than its field, or with a character the encoding cannot write, is an error; nothing is cut |
| `ltsv-output` | `file`; `encoding`. Labels cannot hold `:`, and labels and values cannot hold tabs or line breaks |
| `dbf-output` | `file` (dBASE III); `encoding`: without it only ASCII can be written. `shift_jis` is marked in the file; for `utf-8` the reading program has to be told. Names are at most 10 bytes and text 254 bytes; numbers 20 characters. Nothing is cut off: a value that does not fit stops the run |
| `ods-output` | `file` (`.ods`, LibreOffice and other spreadsheets); `sheet` (`Sheet1` by default). The first row holds the column names; numbers, dates and true / false keep their type, and numbers with more than 15 digits are written as text |
| `avro-output` | `file`; `compression` (`null` default, `deflate`, `snappy`, `zstd`). Column names must be letters, digits and `_` (add a `rename` step for others, such as Japanese names) |
| `arrow-output` | `file`; `compression` (`none` default, `lz4`, `zstd`). An Arrow IPC file (Feather version 2) with the types of `parquet-output` |
| `firebird-output` | `url`; `table` (it must exist; columns are matched by name). Appends only, after the run succeeds, in one transaction: all rows or none. A number with more decimal places than the column keeps, or a time finer than 4 digits after the second, is an error rather than rounded |
| `cassandra-output` | `url`; `table` (it must exist; columns are matched by name). Written after the run succeeds with `INSERT`, which replaces the row with the same primary key; an empty value is written as null. There is no transaction: when a write fails, the message says how many rows were written, and running again writes them again. Counters and tuples cannot be written |
| `dynamodb-output` | `url`; `table` (it must exist, and the rows must have its key columns). Written after the run succeeds; an item with the same key is replaced as a whole. Number columns are written as numbers (up to 38 digits), `boolean` as BOOL, the rest as strings (JSON text stays a string); empty values are left out. There is no transaction: when a write fails, the message says how many rows were written, and running again writes them again |
| `clickhouse-output` | `url`; `table` (it must exist; columns are matched by name). Appends only. Rows are kept in a temporary file and sent in one request after the run succeeds, so a failed run sends nothing. ClickHouse has no transactions: if the request itself fails partway, check the table. Values are converted by the column types first, and a value ClickHouse would cut or change (extra decimals, a date out of range, a missing value in a column that is not `Nullable`) is an error |
| `elasticsearch-output` | `url` as for the input; `index` (it must exist); `id-column` (default: `_id` if the rows have it). With ids a document is replaced, so running again does not add duplicates. Rows are kept in a temporary file and sent after the run succeeds; there is no transaction, and a refused document stops with the number already indexed |
| `db-output` | `url`, `table`; `truncate` (`true`: delete the table's rows first); `mode` (`insert` default, `insert-new`, `upsert`, `update`, `delete`) with `keys` (default: the table's primary key) and optional `update`; `replace-by` ([Snowflake only](snowflake.md#replacing-the-rows-that-arrive-replace-by)); `sum-columns` ([staged total validation](generic-reliability.md#validate-staged-database-outputs)) |
| `db-sync` | `url`, `table`; `keys` (default: the table's primary key), `update` (columns overwritten on an update; default all but the keys), `flag` (default `flag`), `insert-when` (`new`), `update-when` (`changed`), `delete-when` (`deleted`): applies the rows of a `diff` to the table: inserts the new rows (keys already there are left alone), updates the changed ones, deletes the deleted ones and leaves the others out; the flag column is not written. Each operation is its own transaction; all are prepared before any commits. A second run with the same input changes nothing |

**LDAP, MongoDB and JavaScript.** The released binaries, the Docker image and the Python wheels include these steps. `cargo install` leaves them out unless you add `--features ldap,mongodb,javascript`.

**`javascript`.** A script costs more than `calc`: on 1,000,000 rows, two calculated columns took about 1.2 s as a script and 0.4 s as `calc` expressions, reading and writing CSV included (one machine, 2027-01). `script` runs once for each row, `start` once before the first row. Columns named in the script are variables; `outputs` lists the columns to take from variables: `{ variable = "r", column = "name", type = "string", replace = false }` (`string`, `integer`, `number`, `boolean`, `date`, `timestamp`; `column` defaults to the variable's name). `replace(text, regex, replacement, …)` and `truncDate(date, level)` work as in Hop. A script cannot read files or use the network. It is limited to 256 MB of memory and 10 seconds per row, which are checked between the script's own operations: a single call over very much data, such as `join` over billions of elements, can pass them before it is stopped; `time-limit` (seconds, off by default) also stops the run when the script has taken that long over all rows together. With `hop-columns = true`, which `hop import` sets, a column reaches the script as an object, as in Hop: it is true even when it is `0` or empty text, `typeof` gives `object`, it is never `===` a plain value, and a date column is never before or after another date. The engine is quickjs-oxide, which follows QuickJS, not Rhino as in Hop: `with` statements stop the run, `**` can differ from `Math.pow` and Hop in the last digit, and Java classes and Hop's own functions are not available.

Every step has a `name` (unique) and may have a `note`. Input columns are text until a `cast` step converts them.

**XML output.** Orders grouped by customer, one `<order>` per row:

```toml
[[steps]]
name = "orders xml"
type = "xml-output"
file = "orders.xml"
template = '''
<orders>
  <customer hoppin:each="customer" name="{customer}">
    <order hoppin:each="row" id="{id}">
      <total>{total}</total>
    </order>
  </customer>
</orders>
'''
```

**Several files as one input.** `csv-input`, `excel-input`, `json-input`, `parquet-input` and `xml-input` take `*` and `?` in the file name: `file = "data/売上_*.csv"` reads every matching file in the folder, in name order, one after the other. The files need the same columns in the same order; a column read as a whole number in one file and a decimal in another becomes a decimal, other differences become text. An empty file (0 bytes, no columns) adds no rows and is skipped. No matching file stops the run. (Local files only; the folder itself is taken as it is.)

**Host (mainframe) files.** Set `encoding` to an IBM EBCDIC code page: `ibm037`, `ibm1047`, or for Japanese `ibm930` (katakana) and `ibm939` (Latin), which switch to double-byte characters between shift codes. EBCDIC files are read with `records = "fixed"` (the default for them), so download them in binary, without conversion. A field can also have a `type`: `packed` (`COMP-3`), `zoned` (`DISPLAY` numbers with the sign in the last byte), `binary` (`COMP`, big-endian, 1 to 16 bytes; `signed = false` for unsigned) or `dbcs` (double-byte text without shift codes, `PIC G` / `N`). `scale = 2` puts two decimal places (the `V` of the picture). Every digit is kept, and bytes that are not a number or not a character stop the run. `packed` and `binary` fields also need `records = "fixed"` in other encodings.

```toml
encoding = "ibm939"
fields = [
  { name = "名前", width = 20 },
  { name = "金額", width = 6, type = "packed", scale = 2 },
]
```

Not supported: writing EBCDIC, variable-length records (RDW), and the Japanese codes of other vendors (JEF, KEIS, JIPS).

**Files in Amazon S3.** Any file step (`csv-*`, `excel-*`, `json-*`, `parquet-*`, `fixed-width-*`, `dbf-input`, `avro-*`, `access-input`, `arrow-*`, `regex-input`, `sas-input`, `spss-input`, `stata-input`, `geojson-input`, `geopackage-input`, `ltsv-*`, `dbf-output`, `ods-output`, and `shapefile-input` from a zip) takes `file = "s3://bucket/folder/file.csv"`. An input is downloaded to a temporary folder before the run; an output is written there and uploaded after every output of the run has committed, so a failed run leaves the old object untouched. Credentials come from the environment as for the AWS CLI: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_REGION` (or `AWS_DEFAULT_REGION`); for MinIO and other S3-compatible storage also `AWS_ENDPOINT_URL` (path-style; `http://` allowed). Files over 16 MB are uploaded in parts. Temporary copies are removed after the run.

**Files on an SFTP server.** The same steps take `file = "sftp://user@host/data/売上.csv"` (port `:2222` after the host if needed; `sftp://user@host/~/in/売上.csv` is relative to the home folder). Downloads and uploads work as for S3: an upload goes to a temporary name next to the target and is renamed into place, and missing folders are created. The server's host key must be in `~/.ssh/known_hosts` (or the file in `HOPPIN_SFTP_KNOWN_HOSTS`): an unknown key stops the run and shows its fingerprint with the `ssh-keyscan` line to add it after you have checked it; a changed key always stops it. Sign-in: a password in the URL (`sftp://user:pass@host/...`, written `%40` for `@`) or in `HOPPIN_SFTP_PASSWORD`, else the private key in `HOPPIN_SFTP_KEY` (passphrase in `HOPPIN_SFTP_KEY_PASSPHRASE`), else `~/.ssh/id_ed25519`, `id_ecdsa` or `id_rsa`. Messages never show the password.

**Azure Blob Storage and Google Cloud Storage.** The same steps take `file = "az://container/folder/file.csv"` and `file = "gs://bucket/folder/file.csv"`, and work as for S3. Azure reads `AZURE_STORAGE_ACCOUNT` with `AZURE_STORAGE_KEY` (or `AZURE_STORAGE_SAS_TOKEN`, or a service principal: `AZURE_STORAGE_CLIENT_ID`, `AZURE_STORAGE_CLIENT_SECRET`, `AZURE_STORAGE_TENANT_ID`); `AZURE_STORAGE_ENDPOINT` points at Azurite. Google Cloud reads `GOOGLE_APPLICATION_CREDENTIALS` (a service account key file).

**Reading part of a Parquet file.** `parquet-input` takes `range = { column = "sales_date", from = "2026-12-01", to = "2027-01-01" }`: only rows with `from` <= value < `to` are read, and row groups whose statistics show no such value are skipped without being decoded. Give `from`, `to` or both. The column must be an integer or date column, and one of `columns` when `columns` is given. NULL is never in a range. Row numbers stay those of the file. Parameters work: `from = "${FROM}"`. Skipping helps when the file is sorted or clustered by that column.

**Files at a web address.** `csv-input`, `excel-input`, `json-input`, `parquet-input` and `xml-input` also take `file = "https://example.com/export/sales.csv"` (or `http://`), for an API or a site that hands out a whole file. The file is downloaded to a temporary folder before the run, as for S3. `headers` adds request headers, usually a token from a parameter or environment variable: `headers = { Authorization = "Bearer ${API_TOKEN}" }`. HTTP 429 and 5xx answers and time-outs are tried again 3 times (`Retry-After` is honored). Messages show the URL without its query (it often holds a key); headers are never shown. Web addresses are read only: an output with an `https://` file stops before the run (send rows to an API with an `http` step). For a JSON API that returns rows page by page, use `rest-input`.
**Files on an FTP server.** The same steps take `file = "ftps://user@host/data/sales.csv"` or `ftp://` (`/~/` for a path from the home folder; without a user the sign-in is anonymous). The password goes in `HOPPIN_FTP_PASSWORD`. `ftps://` starts TLS on port 21, or at once on port 990, and checks the certificate; name a private certificate authority in `HOPPIN_FTP_CA` (a PEM file). Plain `ftp://` sends the password and the data unencrypted and prints a warning. An upload goes to a temporary name next to the target and is renamed into place.

**Compressed input files.** An input step reads `.zip`, `.7z`, `.lzh` (`.lha`), `.tar` (also `.tar.gz` / `.tgz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`), `.gz`, `.bz2`, `.xz` and `.zst` files directly. An archive with several files needs the one to read: `file = "data.zip!2026/sales.csv"`. Japanese and Chinese file names are read. The password of a zip or 7z file comes from the environment variable `HOPPIN_ARCHIVE_PASSWORD`, never from the definition. A remote archive must hold one file, and `expected-sha256` cannot be used with a compressed file.


For `http`, `require-body = true` requires `body-column` and stops before the request if its resolved value is NULL or empty. `fail-on-error = true` makes transport errors and non-2xx responses fail the pipeline. These settings are opt-in.

## Graphs

```toml
[[hops]]
from = "東京"
to = "金額チェック"

[[hops]]
from = "大阪"            # a merge: both inputs feed the filter
to = "金額チェック"

[[hops]]
from = "金額チェック"
to = "通常"

[[hops]]
from = "金額チェック"
to = "マイナス"
when = "false"          # the rows the condition leaves out

[[hops]]
from = "金額チェック"
to = "エラー"
when = "error"          # rows the step rejects
```

- **Several inputs and outputs.** Every step without hops into it must be an input; every output ends the flow. A step whose rows go nowhere, or a hop that makes a loop, is reported before anything is read.
- **Branches.** A step with several next steps sends every row to each (`send = "copy"`, the default). `send = "distribute"` on the step deals the rows out in turn instead.
- **Merges.** A step with several previous steps takes their rows as they come; they must send the same columns in the same order (add `select` / `rename` steps otherwise; the error names both column lists).
- **Filter routes.** `when = "false"` gets the rows a filter leaves out (`when = "true"` is the same as no `when`).
- **Switch.** A `switch` step sends each row to the one next step its `cases` name for the row's value (see [steps](#steps)). A merge takes rows in the order they come; an `append` step keeps one input before the other.
- **Error routes.** `when = "error"` gets the rows a step rejects (a value that is not a number, ...) instead of reporting them, with three columns added: `error_step`, `error_column`, `error_reason`. Write them to a file or a table to look at later.
- **Threads.** Steps run in parallel, passing rows in batches through bounded queues, so memory stays bounded and a slow output holds back the steps before it. A plain chain of steps runs on one thread.
- **Output finalization.** File and database outputs are prepared before finalization, then committed in sequence. A failure during finalization can leave earlier outputs written; the result reports those known to have committed. Workflow actions and external requests may also have effects before a later failure. Inspect the run result and destination before retrying.

`hoppin run` lists each step's rows in and out, rows sent to the false and error routes, and rows rejected, when the pipeline is more than one chain.

## Databases

`db-input` and `db-output` work with PostgreSQL (`postgres://user:password@host:5432/db`), MySQL (`mysql://...`), MariaDB (`mariadb://...`) and SQLite (`sqlite://path/to/file.db`). Keep the password out of the file with a parameter whose value comes from the environment:

```toml
[parameters]
DWH_URL = "postgres://etl:${DWH_PASSWORD}@db.example.com:5432/dwh"

[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "public.sales"
truncate = true
```

`db-output` adds the rows to an existing table in one transaction: all rows or none. With `truncate = true` the old rows are deleted in the same transaction, so a failed run leaves the table as it was. Text values are converted to the column types (`12,000`, `▲300`, `令和8年11月4日`); a value that does not fit stops the load and rolls it back, with its row and column. Rows go straight into the table inside the transaction (PostgreSQL uses `COPY`); with `truncate = true` they are staged first, so the old rows are deleted and the new ones copied in one short step. Each load is recorded in `hoppin_load_history`. Columns are matched by name, with a hint when only the case differs.

#### Loads at the same time

Loads that replace rows (`truncate`, `mode`, and period replace with `hoppin replace` or `db load`) into one table take turns, so two runs started together leave what one of them loaded, never both. Plain appends do not wait for each other. PostgreSQL, MySQL / MariaDB and SQL Server use a lock only Hoppin takes: readers and other programs are not held up. Oracle locks the table for writing until the load commits (readers go on). On SQLite, writers wait for each other anyway. A pipeline with two `db-output` steps into one table, or with `run-each`, does not take the lock, so that it does not wait for itself.

A run that is killed (or a machine that stops) leaves a file output and a database table as they were, or completely written; running it again is enough. A file output written halfway may remain next to the output as `.NAME.hoppin-….tmp`, which can be deleted while no run is writing it.

Rows that may already be in the table are matched by key columns:

```toml
[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "sales"
mode = "upsert"          # update the rows whose key exists, insert the others
keys = ["伝票番号"]
update = ["金額"]        # optional: columns to overwrite (default: all but the keys)
```

`mode = "update"` only updates; a row whose key is not in the table stops the load before anything changes. `mode = "delete"` deletes the rows whose key is in the input. The rows are staged first, then the table is changed in one transaction. A key that appears twice in the input stops the load (remove duplicates first, for example with `unique`). Keys are compared with `=`, so a row with an empty key matches nothing (as in Apache Hop). No unique index is needed. Without `keys`, the table's primary key is used (a table without one stops with a hint). `mode = "insert-new"` adds only the rows whose key is not in the table yet and leaves the others as they are (like MySQL's `INSERT IGNORE`).

### Incremental loads

```toml
[[steps]]
name = "注文"
type = "db-input"
url = "${SHOP_URL}"
table = "orders"
incremental = "更新日時"   # read only rows with a later value than the last run

[[steps]]
name = "注文コピー"
type = "db-output"
url = "${DWH_URL}"
table = "orders"
mode = "upsert"
keys = ["注文番号"]
```

The first run reads every row. Each successful run saves the last row it read in a state file next to the definition (`注文同期.hoppin.toml` → `注文同期.hoppin.state.json`): its value in the column and its primary key. The next run reads only the rows after it:

```sql
WHERE 更新日時 > '2026-12-02 09:30:00'
   OR (更新日時 = '2026-12-02 09:30:00' AND 注文番号 > 1042)
```

So a row written after the run with the same time as the last row is still read. The checkpoint is saved only after every output has committed, so a failed run reads the same rows again. `hoppin run --full` reads everything and saves a new checkpoint. Pair it with `mode = "upsert"` so that changed rows replace their old version and a rerun does no harm.

| Key | Meaning |
| --- | --- |
| `incremental-key` | Columns that tell rows with the same value apart (`"id"` or `["店舗", "伝票番号"]`). Default: the primary key of `table`. A `query` has no primary key, so name it there; without a key, only rows with a later value are read, and rows added later with the same value as the last row are missed (each run then prints a warning). The key should be unique: when several rows share the value and key of the last row read, the run warns. |
| `lookback` | Read again the rows from this long before the last value, on every run: `"30m"`, `"2h"`, `"3d"` (s, m, h, d) for a timestamp or date column, or a number for a number column. For rows that are written late with an older time (a slow transaction, a clock that lags). Rows are read twice, so a `db-output` must use `mode = "upsert"` or `"insert-new"`; Hoppin stops otherwise. |
| `incremental-nulls` | Rows with no value (NULL) in the column are read by the first run only (`"first-run"`, the default). `"every-run"` reads them on every run (needs an upsert output, like `lookback`). |

Without `lookback`, a row whose time is set to a moment before the last run (for example by a transaction that started earlier and committed later) is not read. Use an update time set by the database at commit, or a `lookback` a little longer than your longest transaction.

A `real` (PostgreSQL) or `float` (MySQL, MariaDB) column is compared as the text it is read as, so the last row is not read again; that comparison cannot use an index.

Text values (a text `incremental` column or text keys) are compared in binary order on both sides: Hoppin picks the last row by code point, and the condition makes the database compare the same way whatever the column's collation (one that ignores case, accents, width or kana would otherwise read rows twice or miss them). SQL Server compares by UTF-16 code unit, and Hoppin follows it there. The binary comparison cannot use an index on the column; it only applies to rows with the same value as the last one when the incremental column is a time or number. When no key is known and there is no `lookback`, the run prints a warning that names the fix. If the state file is damaged, the run stops and says so; `hoppin run --full` reads everything and keeps the damaged file as `.json.broken`.

### Several outputs

Outputs commit one after the other at the end of the run. Before the first commits, every database output has loaded its rows and run its checks (a missing table, a duplicate key, a value that does not fit), so these stop the run with nothing written. A failure during sequential finalization can leave earlier outputs written and later ones not. The error lists what was written, and the checkpoint is not saved, so the next run reads the same rows again: with upsert outputs this repairs the run. (Outputs into the same SQLite file wait for each other, because SQLite allows one writer at a time.)

## Conditions

```text
金額 >= 0
区分 in ('通常', '返品') and 備考 is null
not (`売上 日` < '2026-11-01') or 区分 starts with '返'
```

`=`, `!=` (`<>`), `<`, `<=`, `>`, `>=`, `is null`, `is not null`, `in (...)`, `contains`, `starts with`, `ends with`, `and`, `or`, `not`, parentheses. Column names with spaces go in backticks. Numbers compare as exact decimals, and business formats in the data (`12,000`, `▲300`, `(500)`) count as numbers; other values compare as text. When one side is a date, timestamp or boolean, the other side is read as one too (text such as `2026/1/5`; `true`/`false`, `Y`/`N`, `yes`/`no`, `1`/`0`), so dates compare by time, not by spelling; a value that cannot be read that way rejects the row. A comparison with an empty value (NULL) is false. A row whose value is not a number where the condition expects one is rejected and reported, not dropped.

## Expressions

`calc` columns and `filter` conditions use the same language:

```text
数量 * 単価
round(金額 * 1.1)                          -- 四捨五入 (half away from zero)
trim(姓) || ' ' || trim(名)
case when 金額 < 0 then '返品' when 金額 = 0 then '無償' else '売上' end
coalesce(備考, 'なし')
format_date(売上日, 'yyyyMM')
add_months(first_day(売上日), 1)
regex_replace(電話, '[^0-9]', '')
```

Imported Hop steps also use functions that follow Hop where it differs from the ones below: `hop_divide(a, b)` (two integers divide without a fraction), `hop_round(x[, places])` (Calculator ROUND: a half goes up, so `-2.5` is `-2`), `hop_to_integer(x)` (a floating-point value is rounded half up, a decimal is cut), `hop_to_string(x, mask)` (a date in a Java-style pattern, or a number with a `#,##0.00` style mask), `hop_to_date(s, pattern)` and `hop_to_datetime(s, pattern)` (like Java, `2026/1/5` is read by `yyyy/MM/dd`), `hop_init_cap(s)` (a new word only after a space, `,`, `-`, `:`, `;` or `_`) and `hop_working_diff(a, b)` (Calculator working days).

Imported Hop String Operations use `hop_escape_xml10(s)` for XML 1.0 escaping and `hop_xml_cdata(s)` for CDATA wrapping. Like Hop, CDATA wrapping leaves an embedded `]]>` unchanged, and empty values stay empty. Other escaping modes are not yet imported.

Operators: `+`, `-`, `*`, `/`, `%`, `||` (joins text; an empty value joins as nothing), comparisons and `and` / `or` / `not` as in [conditions](#conditions), `case when ... then ... else ... end`. Put spaces around operators between names: `数量/箱` is one column name, `数量 / 箱` divides. Arithmetic is exact (decimals, not floating point) with up to 38 digits, as a Snowflake `NUMBER`: a result that would need more rejects the row instead of being silently rounded. The rounding functions, `floor`, `ceil`, `abs`, `to_number` and `to_text` also take 38 digits, and so does `power` with a whole-number exponent written in the expression; other functions read up to 28. `/` keeps 10 decimal places, more for a result below 0.1 so that small values keep their digits (`1 / 3000000` is not cut short). A quotient or an average too small for 28 places is an error, not 0; text columns with business formats (`1,234`, `▲500`) count as numbers. Arithmetic with an empty value gives an empty value. A row where a value cannot be used (text where a number or date is needed, division by zero) is rejected and reported with the column, not changed silently.

| Group | Functions |
|---|---|
| Empty values | `coalesce(a, b, ...)` (also `nvl`, `if_null`), `null_if(a, b)`, `if(condition, a, b)`, `if_error(a, b)` (`b` when `a` fails for the row) |
| Text | `trim`, `ltrim`, `rtrim` (also full-width spaces), `upper`, `lower`, `initcap`, `length`, `left(s, n)`, `right(s, n)`, `substr(s, start[, length])` (from 1, in characters), `replace(s, from, to)`, `regex_replace(s, pattern, to[, literal])` (`$1` for groups; with `true` as the 4th argument, `to` is used as written), `regex_match(s, pattern)`, `regex_extract(s, pattern[, group])`, `pad_left(s, n[, char])`, `pad_right`, `concat(...)`, `csv_line(separator, enclosure, values...)` (one CSV line: a value is enclosed only when it holds the separator, the enclosure or a newline; enclosures are doubled), `only_digits`, `remove_digits`, `split_part(s, separator, n)`, `json_value(json, path)` (one value from JSON text: `$.data.items[0].name`; objects and arrays come back as JSON text, a missing path as empty), `normalize_width` (full-width ASCII to half-width, half-width katakana to full-width), `md5(...)`, `sha1`, `sha256`, `sha384`, `sha512` (lowercase hex digest of the values one after another, NULL as nothing; NULL when every value is NULL), `crc32(...)`, `adler32(...)` (a number), `uuid()` (a random UUID, version 4), `fake(kind)` (a made-up value: `first_name`, `last_name`, `full_name`, `username`, `author`, `title`, `genre`, `publisher`, `company`, `industry`, `phone_number`, `digit`, `number`, `number:low:high` or `md5`), `random_text()` (26 random characters, 0-9 and a-v), `vector_text(s)` (a vector such as `[1, 2.5]` written as `[1.0,2.5]`), `hex_bytes(s)` (hex text as its bytes in decimal joined with `-`: `e3b0` → `227-176`), `base64_encode(s)` (UTF-8 bytes, padded with `=`), `base64_decode(s)` (standard or URL-safe, with or without `=`; the bytes must be UTF-8 text) |
| Numbers | `round(x[, places])` (half away from zero; negative places round to tens, hundreds, ...), `round_half_even(x[, places])`, `round_up(x[, places])` (away from zero), `round_down(x[, places])` (toward zero), `floor`, `ceil`, `abs`, `mod(a, b)`, `power(a, b)` (exact when `b` is a whole number from 0 to 64 written in the expression: `power(1.1, 2)` is `1.21`; otherwise floating point), `random()` (a random number from 0 up to 1, new on each row), `random_int()` (a random whole number) |
| Dates | `today()`, `now()` (when the expression runs, local time), `run_started()` (when the step was set up at the start of the run; the same on every row), `make_date(year, month, day)`, `year`, `month`, `day`, `quarter`, `day_of_week` (Monday = 1 … Sunday = 7), `day_of_year`, `week_of_year` (ISO), `hour`, `minute`, `second`, `add_days(d, n)`, `add_months(d, n)` (the 31st becomes the month's last day), `add_hours`, `add_minutes`, `add_seconds`, `days_between(from, to)`, `workdays_between(from, to)` (Monday to Friday, both days counted; negative when `to` is earlier), `first_day`, `last_day` |
| Conversion | `to_date(s[, pattern])`, `to_timestamp(s[, pattern])` (without a pattern, the date forms input files accept: `2026/11/4`, `20261104`, `令和8年11月4日`, ...), `format_date(d, pattern)`, `to_text(x[, decimals])` (with `decimals`, a number written with exactly that many: `to_text(60, 1)` is `60.0`), `to_number` (business formats, and scientific notation such as `1.5E+05`), `to_integer` (rejects fractions), `to_boolean` (true/false, Y/N or 1/0), `to_float` (floating-point number) |

Imported Hop String Cut steps use `hop_string_cut(s, from, to)`, which follows Hop's zero-based UTF-16 positions and negative offsets. If a cut splits a surrogate pair, the row is rejected: a lone surrogate cannot be represented as Hoppin text.

`iso_week_year(date)` returns the year of the ISO week. `date_to_jde_julian(date)` converts a date from 1900 onward to JD Edwards CYYDDD; `jde_julian_to_date(number)` converts a whole number back to a date. Invalid day-of-year values are rejected. Hoppin dates end at year 65535; Hop may accept a wider range. The ISO function uses a proleptic Gregorian calendar; Hop's historical calendar and time zone can differ. The Hop Calculator importer accepts the default Integer output type for ISO week-year and date-to-JDE, and Date for JDE-to-date; other declared output types stop import.

Date patterns: `yyyy`, `yy`, `MM`, `M`, `dd`, `d`, `HH`, `mm`, `ss`, `SSS`; other characters (`/`, `-`, `年`) stand for themselves, letters go in single quotes (`'T'`). Regular expression patterns and date patterns are text in quotes, checked before the run starts.

A `calc` column's type follows from its expression: `数量 * 2` with an integer column is an integer, `数量 * 単価` a decimal, `format_date(...)` text, `coalesce(数量, '0')` an integer (the text `'0'` is read as a number).

## SQL

A `sql` step changes the rows with a `SELECT`:

```toml
[[steps]]
name = "支店別"
type = "sql"
sql = """
SELECT m.地域, SUM(s.金額) AS 合計, COUNT(*) AS 件数
FROM 売上 AS s
JOIN 店舗 AS m ON m.支店 = s.支店
GROUP BY m.地域
ORDER BY 合計 DESC"""
with = "店舗"
```

The rows of the step before are a table with that step's name, and also `input`. `with` names a second step, whose rows are a table with its name; it needs a hop to the `sql` step too. More than two tables take several `sql` steps or a `join`. A name with spaces or symbols goes in double quotes (`"売上 2026"`), text in single quotes (`'東京'`).

Supported: `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, `DISTINCT`, joins, subqueries, `WITH`, `UNION`, `INTERSECT`, `EXCEPT`, `CASE`, `CAST` and `TRY_CAST` (NULL for a value that does not convert), `LIKE` (case-sensitive) and `ILIKE`; `count`, `sum`, `avg`, `min`, `max`, `group_concat` (also `string_agg`, `listagg`), each with `DISTINCT` and `FILTER (WHERE ...)`; window functions with `OVER (...)` (`row_number`, `rank`, `dense_rank`, `ntile`, `lag`, `lead`, `first_value`, `last_value`, `nth_value` and the aggregates). The functions of [expressions](#expressions) and the pipeline's own [functions](#functions) can be called as well. Only one `SELECT` is accepted: the step cannot change a database or read a file.

What differs from many databases:

- Decimals are exact, and calculations are those of `calc`: `0.1 + 0.2` is `0.3`, and `7 / 2` is `3.5`, not `3`. Decimals of up to 38 digits are read, compared, sorted, grouped and joined exactly; calculations, `sum` and `avg` keep up to 38 digits, as in `calc`, and one that needs more is an error, not rounded. Whole numbers have 64 bits. `RANGE` window frames with a distance are not available over decimals; use `ROWS`.
- In `||`, NULL makes the result NULL, unlike in `calc`; use `coalesce()`.
- Text compared or calculated with a number is read as a number, as in `calc`; text that is not one stops the run. `001` is a code, not the number 1.
- A column that is neither in `GROUP BY` nor in an aggregate is an error, as is a subquery used as a value that gives several rows.
- A value that cannot be converted or calculated stops the run; it does not go to an `error` hop.
- Without `ORDER BY`, the order of the rows is not defined.
- A `random()` or `uuid()` value of a subquery or `WITH` is the same wherever it is read. Its name cannot be used twice in one `SELECT`: calculate it in a query in brackets first.

The query runs after the last row has arrived. A simple query over one table (columns and calculations, `CASE`, `LIKE`, `CAST`, `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `DISTINCT`, `LIMIT`; or `row_number`, `rank`, `dense_rank`, `lag`, `lead`, `sum`, `count`, `avg`, `min` and `max` over one window, also with a `WHERE` around it), or over two joined with `JOIN` or `LEFT JOIN` on equal columns (without calculations in `WHERE`), is run by Hoppin itself, which is faster and gives the same result. Without `ORDER BY`, such a join gives the rows in the order of the first table, each with its matches in the order of the second. The rows it reads are held within `memory` (256 MB by default), then in a temporary file. `hoppin run --check` finds a wrong column or function name without running the query, and says whether Hoppin runs the query itself or SQLite does, and why. For one simple total per group, `group-by` is faster.

## Functions

A calculation used in several places can be written once:

```toml
[functions]
"税込(金額)" = "round(金額 * 1.1)"
"粗利率(売上, 原価)" = "if(売上 = 0, 0, round((売上 - 原価) / 売上, 3))"

[[steps]]
name = "計算"
type = "calc"
columns = { "税込額" = "税込(単価 * 数量)" }
```

Every `calc`, `filter`, `repeat` (`when`) and `sql` step of the pipeline can call them. The body is an [expression](#expressions); it sees only its parameters, not other columns of the row, and may call other functions of the pipeline in any order, but not itself. `${NAME}` parameters are filled in. A function cannot have the name of a built-in one. A value that changes from call to call (`random()`, `uuid()`, `now()`, ...) given to a function is calculated once, however often the function reads it: `"diff(x)" = "x - x"` of `random()` is 0.

To share functions between pipelines, put the `[functions]` section in a file of its own and name the file, relative to the pipeline's folder, before any section:

```toml
function-files = ["../common/functions.toml"]
```

A function defined twice, in the pipeline or its files, is an error. The files are read at the start of each run, so a change applies to every pipeline that names the file from its next run. In the web UI, functions and function files are set in the panel shown when no step is selected. A bundle for another server does not carry function files; it says which ones to copy.

## Sorting and grouping

```toml
[[steps]]
name = "支店別"
type = "group-by"
group = ["支店", "年月"]
aggregates = { "売上" = "sum(金額)", "件数" = "count()", "顧客数" = "count_distinct(顧客)", "品目" = "concat(品名, '、')" }
memory = "512MB"
```

Aggregates: `sum(column)`, `avg(column)`, `min`, `max`, `count(column)` (rows where the column is not empty), `count()` (all rows), `count_distinct(column)`, `first(column)`, `last(column)` (the first / last non-empty value), `first_value(column)`, `last_value(column)` (empty values included), `concat(column[, separator])` (`, ` if left out), `concat_distinct(column[, separator])` (each value once, in ascending order), `median(column)`, `percentile(column, 90)` (interpolated between neighbours, as Apache Hop), `percentile_nearest(column, 90)` (nearest rank: a value of the group), `stddev(column)` (population) and `stddev_sample(column)` (n − 1; empty for a group of one row). `sum` and `avg` are exact decimals (`avg` rounds like `/`; a sum beyond 38 digits stops the run); a value that is not a number (business formats such as `1,234` count) rejects the row. `min` and `max` compare numbers by value, dates in order, text by code point.

A Hop average of a `BigNumber` imports as `avg_hop(column)`, which rounds to as many significant digits as the sum has (half even), as Hop does. Hop `STD_DEV_SAMPLE` imports as `stddev_sample_hop(column)`. For one non-null value it produces floating-point `NaN`, while an empty group produces NULL. The regular `stddev_sample` retains its NULL result for a single value. `round` preserves NaN and `to_text(value, places)` formats it as `NaN`. JSON output still writes non-finite numbers as `null`.

`sort` and `group-by` keep rows in memory up to `memory` (default `256MB`; `KB`, `MB`, `GB`). Beyond that they write sorted parts to temporary files and merge them, so input larger than memory works, at the cost of disk I/O. Temporary files go to the system temporary folder (`TMPDIR` / `TEMP`) and are deleted at the end of the run, also when it fails.

## Joins and lookups

```toml
[[steps]]
name = "商品照合"
type = "join"
left = "明細"
right = "商品マスター"
keys = ["商品コード"]
how = "left"

[[steps]]
name = "担当者名"
type = "lookup"
from = "担当者マスター"
keys = { "担当" = "社員番号" }
values = { "氏名" = "担当者名" }
defaults = { "担当者名" = "不明" }

[[hops]]
from = "明細"
to = "商品照合"

[[hops]]
from = "商品マスター"
to = "商品照合"
```

Both steps need a hop from each of their two inputs (a join: from `left` and `right`; a lookup: from `from` and from the main step).

- **`join`** pairs every left row with every right row that has equal keys: `inner` keeps only pairs, `left` also keeps left rows without a partner, `right` right rows, `full` both (the missing side is empty). The output has the left columns, then the right columns; a right column whose name is already taken gets `_1` (`商品コード_1`), as in Apache Hop. Rows come out sorted by the key, so inputs need no sort step. Empty keys match each other, as in Hop's merge join. Both inputs are kept within `memory` (default `256MB`, half per side) and spill to temporary files beyond it. `how = "cross"` takes no `keys` and pairs every left row with every right row (a cartesian product, like Hop's Join rows); put a `filter` after it for a join condition such as a range. The pairs are made as they are sent on, a batch at a time, so the output is never held whole: the memory used is the right rows of one key (within half of `memory`, the rest in temporary files) plus one batch, however many rows come out. A cross join of 10,000 by 10,000 rows sends 100 million rows: check the row counts before you run one.
- **`lookup`** adds the `values` columns to every main row from the lookup row with the same keys; main rows keep their order, and rows without a match get the `defaults` (empty if none). When a key is in the lookup table more than once, the last row counts, as in Hop's stream lookup (`keep = "first"` for the first). The lookup table is kept in memory; main rows that arrive before it is complete wait, within `memory`, then in temporary files.
- **`db-lookup`** is a `lookup` whose table is a database table or query (`url`, `table` or `query`, as in `db-input`), read once when the run starts instead of one query per row; a key found more than once takes the first row, as in Hop's database lookup (use `query` with `ORDER BY` to choose it). The step list shows the read as `<step> (lookup table)`.
- Key columns must have the same type on both sides (add a `cast` step otherwise; the error says which).
- **No deadlocks.** The two inputs of a join or lookup are read as their rows arrive, never one after the other, so a join of a step with itself (or with something computed from it, such as a group-by) does not stop the run, a known pitfall in Apache Hop.

## Threads and memory

`hoppin run` uses several threads where that helps. Outputs are the same with any number.

| Setting | Meaning |
|---|---|
| `--threads N`, `HOPPIN_THREADS` | 1 to 64. `1` splits no work up and uses the least memory. Unset: one for each CPU, with a limit for each kind of work. More than the CPUs seldom helps and uses more memory. |
| `--memory SIZE`, `HOPPIN_MEMORY` | Memory that the sort, join, group by, lookup, append and diff steps of a pipeline share in equal parts (steps with their own `memory` are left out). It limits the rows they hold, not the memory of the whole program. With `--step-memory` as well, a step gets the smaller of the two. |
| `--step-memory SIZE`, `HOPPIN_STEP_MEMORY` | What a sort, join, group or other holding step keeps in memory before it writes temporary files: `256m` unless set. A step's own `memory` wins. A join gives each side half. `sql` steps do not use it. |

Some steps and readers use a thread of their own besides these. With 1,000,000 rows on 4 CPUs, a sort by three text columns took 1.5 s and about 215 MB with `--threads 1` and 0.8 s and 245 MB with 4. A join took 2.8 s with 1 thread, 1.5 s with 4 (about 210 MB) and 1.1 s with `--step-memory 1g` (430 MB).

## Arrays into rows

JSON often holds a list inside each record: the lines of an order, the items of an invoice. Hoppin can make each element a row of its own, repeating the record's other columns.

**In a JSON file or API response** (`json-input`, `rest-input`), name the array with `explode`:

```toml
[[steps]]
name = "orders"
type = "json-input"
file = "orders.json"
path = "data.orders"         # the array of records
explode = "lines"            # the array inside each record
explode-index = "line_no"    # optional: 1, 2, ... within each record
```

`{"id": 1, "customer": {"name": "山田"}, "lines": [{"sku": "A", "qty": 2}, {"sku": "B", "qty": 1}]}` becomes two rows with the columns `id`, `customer.name`, `line_no`, `lines.sku`, `lines.qty`. The element's keys become columns named after the array (nested objects with more dots); an element that is not an object goes into a column named like the array. A record whose array is empty or missing stays as one row with empty element columns; `explode-empty = "drop"` leaves it out. A single object where other records have a list counts as one element. For an array inside the array, list both: `explode = ["lines", "lines.serials"]` (with `explode-index = ["line_no", "serial_no"]`). An array name that no record has stops the run with the nearest key (`did you mean lines?`).

**In a column** (JSON text read from a CSV file, a database or an API), use a `json-explode` step:

```toml
[[steps]]
name = "lines"
type = "json-explode"
column = "lines_json"
path = "items"                                   # optional: where the array is inside the JSON
fields = { sku = "sku", "品名" = "product.name" }  # columns taken from each element
number = "line_no"
```

The new columns are text; add a `cast` step where a type matters. JSON that cannot be read rejects the row with the reason.

## Validation

```toml
[[steps]]
name = "入力チェック"
type = "validate"
rules = [
  { column = "伝票番号", required = true, pattern = "S-\\d{4}" },
  { column = "金額", type = "decimal", min = "0", max = "10,000,000" },
  { column = "区分", allowed = ["通常", "返品"] },
  { column = "売上日", type = "date", min = "2026-01-01" },
  { column = "備考", max-length = 100 },
]
```

Rules: `required` (not empty), `only-null` (only NULL or an empty string; whitespace is a value), `type` (the value converts to it, as in `cast`), `min` / `max` (numbers by value, business formats such as `1,234` count; with a `type`, dates and text compare in their order), `min-length` / `max-length` (characters), `pattern` (a regular expression the whole value matches), `not-pattern` (one the whole value must not match), `allowed` (a list of values); `message` replaces the reason given for any of them (`message = "金額 must be 0 or more"`). An empty value only breaks `required`. As in Hop with its default empty-string setting, `only-null` accepts an empty string but rejects whitespace; Hop can be configured to treat empty strings differently. A row that breaks a rule is rejected with the column and the reason (`` 金額: `▲300` is less than 0 ``), so a `when = "error"` hop gets it with `error_column` and `error_reason`; without one it is reported. Rules are checked before the run starts (unknown columns, bad patterns, bounds that do not fit the type).

## Dimensions

A `dimension` step keeps a slowly changing dimension (type 2) in a database table, like Apache Hop's dimension lookup / update. The table must exist with the technical key, version, validity and listed columns.

- At the first row, every version in the table is read once.
- A natural key that is not in the table gets the next technical key (the table's largest + 1), version 1, valid from `start` to `end`.
- When a `fields` column differs from the current version, the current version ends at the change date and a new version starts there. `update` columns overwrite the current version; `update-all` columns overwrite every version of the key.
- In a text column, `001` and `1` are different values, and so are NULL and empty text (except on Oracle, which stores empty text as NULL). In other columns numbers compare by value (`1.50` is `1.5`). Leading and trailing spaces are ignored; with `trim = false` they make text values different (`CHAR(n)` columns still drop the trailing spaces they pad with).
- A row whose `date` falls within an older version with the same values changes nothing, so loading a file again adds no versions.
- Each row gets the technical key of its version in `output`.
- The changes are written in one transaction when the run succeeds, together with the outputs; a failed run writes nothing.

## Layout

The web UI's pipeline editor keeps where it draws each step in a `[layout]` section (`step name = [x, y]`); `hoppin hop import` fills it from the positions on the Hop canvas. Running ignores it, and it can be left out or deleted.

```toml
[layout]
"売上明細" = [80, 120]
"出力" = [320, 120]
```

## Parameters

In the web editor, **Environment** provides session-only development, test, and production overrides for declared parameters. Choose a profile and enter its values; blank entries use normal resolution. The selected profile overrides editor-entered connection secrets for the same declared name. It applies to the current pipeline or workflow run, previews, and debug/cache operations, but not schedules, tests, connection tests, or retries of past runs. Values are not stored in the definition or browser storage; opening another definition or reloading clears them. Values used in output paths, data, or errors may appear in run results or history. Profiles do not provide persistent environment management.

`${NAME}` works in every text setting (`${1}`, digits only, is a regular expression group and stays as it is). The value comes from, in this order:

1. `--param NAME=VALUE`
2. the environment variable `NAME`
3. an environment file given with `--env-file FILE` (`NAME=VALUE` lines; `#` comment lines, `export ` and quotes are allowed)
4. the default under `[parameters]`

A default under `[parameters]` may itself use `${OTHER}`. `${NAME:-text}` uses `text` when `NAME` has no value or an empty one. `${HOPPIN_DIR}` is the folder of the definition file being run (an absolute path with `/`), so `${HOPPIN_DIR}/../data` keeps working when the files move together; `hoppin hop import` writes Hop's `PROJECT_HOME` this way. `${HOPPIN_TEMP}` is the system's folder for temporary files (Hop's `${java.io.tmpdir}` imports as it). Any other name with no value stops the run before anything is read. `--param` only accepts names listed under `[parameters]`, so a typo is caught.

`hoppin vars sales.toml` (with the same `--param` and `--env-file` options) lists every value the file would run with and where it came from, and names that have no value. Values of names with PASSWORD, PWD, SECRET, TOKEN, KEY or CREDENTIAL in them, and passwords inside URLs, are masked.

```
$ hoppin vars --env-file prod.env sales.toml
YM      202612  (environment file)
DWH_URL postgres://etl:********@db/dwh  (default)
```

## Results

`hoppin run` prints rows read, written, left out by filters and rejected, and the first rejected rows with file, row and reason. Each step also counts its rejected rows by column and kind of problem (values left out of the message). Exit status: 0, 2 when rows were rejected, 1 on an error. With `--json` the result is printed as JSON (rows per step, rejected rows, inputs and outputs; `{"ok": false, "error": ...}` on an error). A CSV output is written under a temporary name and moved into place at the end.

Canvas annotations imported from Hop are stored as `[[canvas_notes]]` with `text`, optional `x`, `y`, `width`, and `height`. They do not affect execution. Imported note geometry is expanded along with step positions for the editor; the original Hop geometry remains in `hop_source`. `hop_source` retains a JSON snapshot of the Hop note element, including display settings. The editor approximates font, text, background and border colors; fonts and other display settings may differ. After an edit, the explicit text and geometry are authoritative. The importer reports the display limitation. Hand-written XML comments are stored separately as described below.

The optional `note` on a step is its description. The editor provides a multiline field for it. Hop transform descriptions are imported into the corresponding step; when file-listing transforms are folded into an input, their descriptions are appended to that input’s note.

A description of an individual step setting is stored separately from its value:

```toml
[[setting_notes]]
step = "Input"
key = "file"
text = "The monthly sales file"
```

The editor can edit these descriptions and find them alongside canvas and step notes. They do not affect execution. Renaming a step moves its descriptions with it; deleting the step removes them.

### XML source comments

Hop and Pentaho XML comments are kept in `[[source_comments]]` metadata, in source order. Each entry records the comment text, its parent path (element positions are 1-based among all children), the number of preceding child elements, and the UTF-8 byte offset in the parent’s decoded, line-normalized text. The document itself has parent `/`; `before_child` is 0 before the root and 1 after it. The comment text itself keeps its original line endings.

This metadata does not affect execution and is retained when the editor saves TOML. It is not a complete XML representation, and Hoppin does not export Hop XML. The editor warns before downloading such a file; keep the original XML if its exact form is needed.

## Comparing outputs

The web UI can also [compare two UTF-8 text outputs](output-comparison.md).


`csv-output` also supports `header = false`, `footer = true`, `line-ending = "lf" | "crlf" | "cr" | "none"`, `enclosure`, `ending-line`, and `trim-columns = { column = "left" | "right" | "both" }`. A footer repeats the header after at least one output row; an ending line is written literally after it. With no record terminator, empty or NUL-containing fields are rejected. Trimming applies only to the file output. In ordinary CSV mode a value trimmed to empty is rejected to avoid a Hop quoting mismatch; `hop-compat = true` writes Hop-style empty fields. `min-rows` counts data rows only.

`hop-compat = true` uses Hop-style field-type-aware quoting and delays the header until the first output row. `hop-enclosure-fix-disabled` controls Hop’s optional enclosure correction. `null-tokens = { column = "TOKEN" }` sets per-column NULL strings. `validate-csv = true` rejects Hop-formatted records that cannot be safely interpreted as CSV; it requires `hop-compat`.

For guarded local CSV input, `expected-files` maps literal basenames to positive exact parsed row counts; extra, missing, or duplicate basenames fail. `min-modified-unix` optionally supplies a Unix-seconds string, including a runtime variable. These checks do not lock input files or verify output/COPY counts.

For uncompressed local CSV, `expected-sha256` maps every expected basename to a 64-hex digest of its exact input bytes. `expected-bytes` optionally maps a subset to exact byte counts. Verification happens while reading and only completes at EOF; use deferred output and rejected-row protection. `run --check` does not verify the full file.

## Pinned reference snapshots

`reference-input` consumes a local typed snapshot pinned by `reference`, `version`
and mandatory `sha256`; optional `columns` declares its expected schema.
`reference-output` atomically saves any typed stream with `file`, `reference` and
`version`. The Reference data page manages immutable catalog entries and creates
pinned definitions. See [format, integrity checks and runtime provenance](generic-reliability.md#managed-reference-versions-and-execution-provenance).
