# Differential checks for Hop migration

`scripts/hop_differential.py` runs explicit cases in isolated copies of the same fixture and compares declared CSV or JSONL outputs and expected exit codes. A match only covers the declared outputs of that case. It is not a static migration rate, a proof of semantic equivalence, or a substitute for checking database side effects and rejected rows.

With Apache Hop 2.20.0, Java 21, and a built Hoppin executable, run the tutorial case:

```sh
python3 scripts/hop_differential.py \
  --fixtures fixtures/hop/differential \
  --manifest fixtures/hop/differential/manifest.json \
  --hop /path/to/hop/hop-run.sh \
  --hoppin /path/to/hoppin \
  --java-home /path/to/java/home \
  --output /tmp/hop-differential-results.json
```

The sales fixture is a copy of `fixtures/hop/convert/売上変換.hpl`. The monthly workflow fixture uses the same pipeline and a copy of `fixtures/hop/convert/月次処理.hwf` with `wait_until_finished` set to `Y`. The default Hop project and local run configuration must exist. Pin the executable versions, input revision, environment and case list when publishing a result. The example runs Hop and Hoppin on the same original input, with Hoppin importing the `.hpl` before executing it. Failures and timeouts are not counted as matches. Review the JSON report; it contains command log tails that may contain sensitive data.

## Manifest

Each `cases` entry has a unique nonempty `id`, a relative fixture directory, `hop` and `hoppin` command argument arrays, an integer `expected_exit`, and at least one `outputs` entry. Commands are trusted local code; no shell is used unless explicitly requested. `{runner}` expands to the chosen executable and `{case}` to that side's fixture copy. An optional string-to-string `environment` map can use `{case}` and `{side}` (`hop` or `hoppin`); the runner reserves its isolation and locale variables. `timeout_seconds` defaults to 60 and must be between 1 and 3600.

For a generated output, set relative `path`, `format` (`csv` or `jsonl`) and `ordered` (boolean). Optionally set `expected_records` to require an exact count (CSV headers count as records), guarding against two identically empty outputs. For a file that must not exist, use `presence: "absent"`. A fixture cannot already contain a declared output. CSV is compared as exact parsed fields; JSONL distinguishes null, strings, booleans, integers and decimal numbers, and rejects duplicate keys. Unordered mode compares multisets including duplicates. There is no type inference, floating-point tolerance, schema equivalence or implicit treatment of headers. Each output is limited to 64 MiB; unordered comparison retains records in memory.

The fixture directories and temporary HOME directories are separate, but external services are **not** automatically isolated. DB cases must use separate databases or schemas, provision identical input snapshots, and export all relevant result tables and error records for comparison. The runner does not clean up external side effects. Commands must not leave background processes. Use trusted fixtures and commands only.

Cases with different expected exits, missing outputs, malformed data or differences are `failed`; a launch error, timeout or invalid case is `not_run`. Both statuses make the process return nonzero. The report distinguishes these from `matched`; it does not silently treat two matching failures as success unless that exit code is explicitly expected.

## Saved Hop output (runs in CI)

`fixtures/hop/parity/` holds <!-- parity-pipelines -->2,004<!-- /parity-pipelines --> small pipelines (calculations, rounding, filters with NULL values, date comparisons, sorting, type changes, number formats, string steps) and the CSV that Apache Hop 2.20 wrote for each. `cargo test -p hoppin --test hop_parity` imports and runs them with Hoppin and compares the output row by row, without Java or Hop (only the groups of a Memory Group By, which Hop returns in no particular order, are compared as a set). `scripts/check_docs.py` fails when the number above differs from the files. When a pipeline is added, create its `.csv` by running it in Apache Hop; never copy Hoppin's output.

Intended differences, not covered by these files:

- Apache Hop 2.20 rounds `BigNumber` multiplication and division to the precision of the inputs (`7.0 × 2.0` is `10.0`). Hoppin keeps the exact result (`14`).
- Hoppin rejects a row whose result needs more than 28 digits, where Hop rounds or wraps around.
- A script the importer translates into expressions computes decimals exactly (`0.1 + 0.2` is `0.3`); Hop's JavaScript uses floating point (`0.30000000000000004`).
- In a `javascript` step `typeof` of a column is `string`, `number` or `boolean`; in Hop it is `object`.
- In Hop's JavaScript a column is a Java object: `0` and empty text from a column count as true, `Number.isInteger` and `includes` do not find a whole number, and a Date column compared with another date is always false. A `javascript` step (and a translation that keeps a column in a variable through a condition such as `x = n == null ? 0 : n`) uses plain values instead. The import names the columns a script tests this way.
- `localeCompare`, and the last digit of `Math.cbrt`, `Math.log2` and `Math.log10`, can differ: the engines use other libraries.
- A `BigNumber` median or cumulative result can be written `9` where Hop writes `9.0`, and Split fields keeps the space of a blank piece that Hop drops.
- Text with leading zeros (`007`) is not turned into a number.
- In a Formula, an empty Date stays empty (`YEAR` of it is not `1900`).
- Group by writes nothing as the median of a group with no values, where Hop writes `NaN`.
- A field's number or date format is followed up to Text File Output only through transforms the importer knows (sorting, filtering, joins, Select values, group by, Calculator and a few more). Other transforms end it, and the value is written in Hoppin's text form.
- A JSON number without a format keeps its digits as written (`1.50`); Hop reads it as a Number and writes `1.5`. Hoppin does this so that large amounts stay exact.
- A lazy-conversion CSV field that a step reads is typed. Its output uses the field's format, where Hop may write the file's own text.
- A date written in a loose form that Hop reads is rejected, except a one-digit month, day, hour, minute or second followed by a separator or the end of the value.
- Date mask letters for week numbers and time zones (`w`, `F`, `z`, `Z`, `X`) are not applied; the import says so.

## Known difference: missing CSV field metadata

`fixtures/hop/differential/known-differences.json` is separate from the passing tutorial manifest. It records the existing `売上計算.hpl` fixture with no CSV field declarations. On Hop 2.20.0 the Calculator cannot find its first input field and the pipeline exits 1; Hoppin's importer warns that it keeps the input columns, and its run exits 0 with three rows. At Hoppin revision `4bf5c75`, the analyzer reports this as `Ready with warnings`; the two executions are not equivalent. Reproduce it by changing `--manifest` above to `fixtures/hop/differential/known-differences.json`; a nonzero runner exit is expected until the difference is addressed. The fixture and input are copies of the similarly named files in `fixtures/hop/convert`.

To retain a failed case's original fixture and both generated outputs for diagnosis, add `--artifacts /path/to/new-directory`. The path must not already exist. Files can contain sensitive input and output values; secure and remove them as appropriate. Output files larger than the comparison limit are not copied. An artifact-copy error is recorded separately and cannot turn a failed comparison into a match.

## Child pipeline completion

The passing manifest also runs the monthly workflow with explicit `wait_until_finished=Y` and checks the generated report and copied input. The separate known-differences manifest includes the original workflow without that flag. In a Hop 2.20.0 run, the parent completed while the child pipeline was still executing; the Hoppin workflow waited for the child. The observed output difference is timing-dependent and may vary across runs. Waiting for the child is necessary when later workflow steps depend on its result.
