# fixtures/

## cjk/

Business-style CSV files in Japanese, Simplified Chinese, Traditional Chinese
and Korean, used by the CJK correctness tests
(`crates/hoppin-encoding/tests/cjk_fixtures.rs`,
`crates/hoppin-csv/tests/cjk_fixtures.rs`).

- `*.csv`: UTF-8 sources. They include the usual trouble makers:
  Shift_JIS "dame-moji" whose second byte is `\` (ソ 表 能 十 予), CP932
  NEC / IBM extensions (① ㈱ 髙 﨑), half-width katakana, Big5 characters
  ending in `\` (許 功 蓋), a 4-byte GB18030 character (𠀀), CP949-only
  Hangul (똠), quoted commas and line breaks, and a Japanese era date.
- `encoded/`: the same files in CP932, EUC-JP, GB18030, Big5, CP949, UTF-8
  with BOM and UTF-16 LE / BE, written by Python's codecs
  (`python3 fixtures/cjk/generate.py`), so the tests compare Hoppin against
  an independent implementation.

Every encoded file must decode to exactly its source (100 % value match),
be detected correctly with and without a language hint, and contain no
mojibake.

## Apache Hop

`hop/sales-project/`: a small Hop 2.x project (Japanese names) used by
`crates/hoppin-cli/tests/hop.rs`: a linear Excel → database pipeline (ready
after Phase 1), a pipeline with a merge join, a group by, a branch, an
Oracle connection and an undefined variable, and a workflow with a
JavaScript action and a pipeline file that does not exist.

`hop/convert/`: `売上変換.hpl` (CSV input → Filter Rows with AND / IN LIST →
Select Values → Add Constants → text file output) and its input CSV, for
`hoppin hop import` + `hoppin run` (`crates/hoppin-cli/tests/hop.rs`). The
data has a business-format amount (`12,000`, `▲300`) and a row whose amount
is not a number, which is rejected.

`hop/convert/売上振分.hpl`: the same data through a Filter Rows with true /
false targets and error handling, plus a copy of every row to a fourth
output, for importing and running a graph.

`hop/convert/売上計算.hpl` with `明細_202611.csv`: Calculator (a temporary
constant, multiply, round, last day of month), String operations (trim),
Value mapper to a new column with a default, If null and Replace in string
with a regular expression, for importing value transforms (Phase 3).

`hop/convert/売上照合.hpl` with `伝票担当.csv` and `担当マスター.csv`: a
left outer Merge Join (the right side through Sort rows) and a Stream Lookup
with a renamed value and a default, for importing joins and lookups
(Phase 3).

`hop/convert/売上区分振分.hpl`: Switch / Case on a trimmed column with a
default target, and Append streams (head, then tail), for importing row
routing (Phase 3).

`hop/convert/売上検証.hpl`: a Data Validator (required, start text, maximum
length, an integer range) with error handling, for importing validation
(Phase 3).

`hop/convert/顧客分割.hpl` with `顧客.csv`: Field splitter, Split field to
rows (with a row number, the split field left out), Add sequence and Add
value fields changing sequence (Phase 3).

`hop/convert/月別売上横持ち.hpl` with `月別売上.csv`: Row denormaliser (sum
per month, one group field) and Row normaliser back to rows (Phase 3).

`hop/convert/売上推移.hpl` with `月別売上.csv`: Sort rows and an Analytic
query with LAG and LEAD per customer (Phase 3).

`hop/convert/商品差分.hpl` with `商品_旧.csv` and `商品_新.csv`: Merge rows
(diff) with all four flags (Phase 3).

`hop/db-project/`: a Hop project with SQLite, PostgreSQL (encrypted
password) and Oracle connections, and pipelines that load a CSV into a table
(table output with truncate and field mapping) and read it back (table input
with a `${MIN}` parameter), for `hoppin hop import` of database steps. `売上照会.hpl` adds a Database lookup on that table and `区分ディメンション.hpl` a Dimension lookup/update (Phase 3).

The parser was also checked against every `.hpl` / `.hwf` in the Apache Hop
2.20 source release (see [docs/hop-migration.md](../docs/hop-migration.md));
those files are not copied here.
