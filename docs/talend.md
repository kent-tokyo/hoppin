# Moving from Talend Studio

English | [Japanese](talend.ja.md)

Talend jobs are the `.item` files under `process/` in a Talend workspace or export.

```sh
hoppin talend analyze ./workspace          # what converts, and why not
hoppin talend import MyJob_0.1.item        # writes MyJob.hoppin.toml next to it
hoppin run MyJob.hoppin.toml
```

A job with one subjob becomes a pipeline; a job with several becomes a workflow and one pipeline per subjob. Existing files are never overwritten. A component or setting without an exact equivalent stops the import and is named.

## What converts

| Talend | Hoppin |
|---|---|
| `tFileInputDelimited`, `tFileOutputDelimited` | `csv-input`, `csv-output` |
| `tFileInputExcel`, `tFileOutputExcel` (`.xlsx`) | `excel-input`, `excel-output` |
| `t*Input`, `t*Output` for MySQL, PostgreSQL, Oracle, SQL Server, MariaDB, SQLite, Snowflake | `db-input`, `db-output` |
| `tFixedFlowInput` | `data-grid` |
| `tMap` (lookups, variables, expression filters, several outputs, reject outputs) | `lookup` / `join`, `filter`, `calc`, `select`, `rename` |
| `tNormalize`, `tDenormalize`, `tExtractDelimitedFields`, `tFileInputFullRow` | `split-rows`, `group-by`, `split`, `csv-input` |
| `tHashOutput`, `tHashInput` | a CSV file next to the definition |
| `tJoin`, `tFilterRow`, `tSortRow`, `tAggregateRow`, `tUniqRow` | `lookup`, `filter`, `sort`, `group-by`, `unique` |
| `tFilterColumns`, `tReplicate`, `tUnite`, `tLogRow`, `tMsgBox` | `select`, `pass`, `log` |
| `tRunJob`, `tDie`, `tWarn`, `t*Row`, `tFileDelete`, `tFileCopy` | workflow actions |
| `tJava` that only prints fixed text | `log` action |

Java in expressions converts only for column values, text, numbers, `+ - *`, comparisons, `&& || !`, `? :`, `equals`, `toUpperCase`, `toLowerCase`, `trim`, `startsWith`, `true`, `false`, `StringHandling.UPCASE/DOWNCASE/TRIM`, `Relational.ISNULL` and `TalendDate.getPartOfDate` for the year and the day of month. Division is refused because Java's integer and decimal division differ. `tJava`, `tJavaRow`, custom routines, XML, FTP and iteration components are not converted.

The table actions "create if not exists" and "drop and create" empty or fill a table that must already exist; the notes say so.

## Passwords and paths

Passwords are never copied. Database components use a `${NAME_URL}` parameter that you set when you run. Context variables become parameters; secret ones are left empty. Absolute paths from the Talend machine are kept and listed in the notes.

## Check the results

Read the `#` notes at the top of the imported file, then [compare the output](migration.md#comparing-outputs) with Talend's.
