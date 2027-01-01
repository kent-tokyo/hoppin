# Examples

English | [日本語](README.ja.md)

Small projects with their input files and expected results. The tests run all of them.

| Example | What it does | Needs |
| --- | --- | --- |
| [Excel to MySQL](excel-to-mysql/README.md) | Check a monthly Excel file, set aside bad rows, upsert the rest; also through an AI client | MySQL or MariaDB |
| [Apache Hop migration](hop-migration/README.md) | Analyze, import and run a `.hpl`, then compare the CSV | nothing else |
| [Data quality](data-quality/README.md) | Rules, rejected rows with reasons, repeated IDs | nothing else |
| [Pentaho migration](pentaho-migration/README.md) | Analyze, import and run a `.ktr`, then compare the CSV | nothing else |
| [Japanese CP932 data](japanese-cp932/README.md) | Unify widths, read era dates and amounts, total by store | nothing else |

Install `hoppin` with `cargo install hoppin --locked` or from the [releases](https://github.com/kent-tokyo/hoppin/releases/latest), copy a folder, and run the commands in its README.
