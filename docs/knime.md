# Moving from KNIME

English | [Japanese](knime.ja.md)

Give a workflow folder (the one with `workflow.knime`) or a `.knwf` export.

```sh
hoppin knime analyze ./knime-workspace
hoppin knime import ./MyWorkflow           # writes MyWorkflow/workflow.hoppin.toml
hoppin run ./MyWorkflow/workflow.hoppin.toml
```

If a `.knwf` export reads files stored inside it, unzip it and import the folder. Existing files are never overwritten.

## What converts

| KNIME | Hoppin |
|---|---|
| CSV Reader, Excel Reader, Table Creator | `csv-input`, `excel-input`, `data-grid` |
| CSV Writer, Excel Writer | `csv-output`, `excel-output` |
| Column Filter, Row Filter, Column Renamer, Constant Value Column | `select` / `remove`, `filter`, `rename`, `calc` |
| GroupBy, Joiner, Sorter, Concatenate, Duplicate Row Filter | `group-by`, `join`, `sort`, `append`, `unique` |
| Math Formula (arithmetic, comparisons, `if`, `abs`, `mod`, `pow`, `round`, `floor`, `ceil`), String Manipulation (`upperCase`, `lowerCase`, `strip`, `join`, `replace`, `substr`) | `calc` |
| Rule Engine, Rule-based Row Filter, Column Resorter, Number To String, String To Number | `calc`, `filter`, `select`, `cast` |
| The nodes inside metanodes and components | as above |
| Table View, and any result nothing reads | `log` |

Flow variables, loops, database, Python, R, Java and analytics nodes (training, prediction, charts) are not converted: the import names them and writes nothing. KNIME's own analytics are outside what Hoppin does.

## Check the results

KNIME's row IDs are not carried over. Read the `#` notes at the top of the imported file, then [compare the output](migration.md#comparing-outputs) with KNIME's.
