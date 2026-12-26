# Moving from another ETL tool

English | [Japanese](migration.ja.md)

Start with one report over everything you have:

```sh
hoppin migrate ./project
hoppin migrate --json ./project > report.json
```

It looks for Apache Hop (`.hpl`, `.hwf`), Pentaho (`.ktr`, `.kjb`), Talend (`.item`) and KNIME (`workflow.knime`, `.knwf`) files, tries to convert each one and writes nothing. Open `report.json` on the migration screen of `hoppin serve` to filter it.

To convert everything at once:

```sh
hoppin migrate --out ./converted ./project
```

This copies the folder (data files included, links left out) into `./converted`, converts each file it can next to its copy, so relative paths keep working, and lists the rest with reasons in `./converted/migration-report.txt`. The originals are not changed.

| You use | Guide | How much converts today |
|---|---|---|
| Apache Hop | [Moving from Apache Hop](hop-migration.md) | see the [compatibility report](hop-compat-report.md) |
| Pentaho Data Integration | [Pentaho](pentaho.md) | 148 of the 406 sample files in Pentaho's source |
| Talend Studio | [Talend](talend.md) | 44 of 128 sample jobs from two published books |
| KNIME | [KNIME](knime.md) | 3 of 183 public example workflows, mostly analytics |

"Converts" means Hoppin can write a definition. It does not mean the results match.

## What has been compared with the real tools

Checked on 2026-12-26. The differences found were fixed or are named in the notes of the converted file.

| Tool | Compared | Result |
|---|---|---|
| Pentaho Data Integration 9.0 | 101 sample transformations that run on Pentaho without errors | about 61 the same, 10 the same apart from row order. The others differ in random values, file paths and times, the order of merged streams, or a case named in the notes |
| KNIME Analytics Platform 5.5.3 | 109 test workflows for the converted nodes | 74 the same, including row order differences. Known differences: standard deviation of a single value, full outer join with missing keys. Other cases are refused at import |
| Talend Open Studio | not compared | no engine to run it was available |

Compare your own files before relying on them.

## Comparing outputs

1. Run the job in your current tool and keep its CSV output.
2. Import it, run it with `hoppin run`, and write to another file name.
3. Compare the two:

```sh
hoppin compare-csv old.csv new.csv
hoppin compare-csv --key id old.csv new.csv   # when the row order differs
```
