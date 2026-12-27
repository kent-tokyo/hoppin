# Moving from another ETL tool

English | [Japanese](migration.ja.md)

Start with one report over everything you have:

```sh
hoppin migrate ./project
hoppin migrate --json ./project > report.json
```

It looks for Apache Hop (`.hpl`, `.hwf`), Pentaho (`.ktr`, `.kjb`), Talend (`.item`) and KNIME (`workflow.knime`, `.knwf`) files, tries to convert each one and writes nothing. Open `report.json` on the migration screen of `hoppin serve` to filter it.

| You use | Guide | How much converts today |
|---|---|---|
| Apache Hop | [Moving from Apache Hop](hop-migration.md) | see the [compatibility report](hop-compat-report.md) |
| Pentaho Data Integration | [Pentaho](pentaho.md) | 150 of the 406 sample files in Pentaho's source |
| Talend Studio | [Talend](talend.md) | 29 of 128 sample jobs from two published books |
| KNIME | [KNIME](knime.md) | 2 of 183 public example workflows, mostly analytics |

"Converts" means Hoppin can write a definition. It does not mean the results match: the outputs of these samples have not been compared with the other tools. Do that for your own files before relying on them.

## Comparing outputs

1. Run the job in your current tool and keep its CSV output.
2. Import it, run it with `hoppin run`, and write to another file name.
3. Compare the two:

```sh
hoppin compare-csv old.csv new.csv
hoppin compare-csv --key id old.csv new.csv   # when the row order differs
```
