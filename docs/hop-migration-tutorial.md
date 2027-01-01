# Migrate an Apache Hop pipeline to Hoppin

English | [日本語](hop-migration-tutorial.ja.md)

Convert an Apache Hop sales pipeline (`.hpl`) into Hoppin TOML and check the results with the same input. The example reads a CSV, filters rows by amount and category, renames columns, and writes a monthly report.

Use Hoppin 0.8.5 or later and a shell with `git`, `mktemp`, and `cat`, such as Git Bash on Windows. Steps 1–4 run with Hoppin alone. Step 5 runs Apache Hop to produce a reference output.

## 1. Copy the sample and create its input CSV

```sh
cargo install hoppin --locked
hoppin --version

workdir=$(mktemp -d)
cd "$workdir"
git clone --depth 1 https://github.com/kent-tokyo/hoppin.git source
cp "source/fixtures/hop/convert/売上変換.hpl" .

cat > "売上_202612.csv" <<'CSV'
伝票番号,区分,金額,備考
S-0001,通常,12000,
S-0002,返品,-500,Negative amount
S-0003,サンプル,0,Excluded category
S-0004,通常,1980,
CSV
```

Skip installation if Hoppin is already available. Run the remaining commands from the working directory. When given `YM=202612`, the pipeline reads `売上_202612.csv` next to the definition file.

## 2. Check whether the pipeline can be imported

```sh
hoppin hop analyze "売上変換.hpl"
```

Under `Files:`, the sample is marked `Ready with warnings`. The CSV reader warns about possible differences in NULL markers, duplicate headers, invalid rows, and locale-specific conversions. Analysis checks whether the pipeline can be converted. Steps 4 and 5 check its output.

## 3. Import the pipeline and check its columns and paths

```sh
hoppin hop import "売上変換.hpl"
hoppin run --check --param YM=202612 "売上変換.hoppin.toml"
```

Import writes `売上変換.hoppin.toml` next to the original file. Open the TOML and look for the input `売上_${YM}.csv` and output `out/売上_${YM}.csv`. `run --check` reports the columns and types at each step without writing the output CSV. Keep the TOML next to the original to preserve the relative paths in this sample.

## 4. Run in Hoppin and check the two output rows

```sh
hoppin run --param YM=202612 "売上変換.hoppin.toml"
cat "out/売上_202612.csv"
```

The pipeline reads four rows and filters out two, one with a negative amount and one outside the selected categories. It reports zero rejected rows and writes this CSV:

```csv
SALES_NO,AMOUNT,区分,取込区分
S-0001,12000,通常,月次
S-0004,1980,通常,月次
```

## 5. Run Apache Hop with the same input and compare the CSVs

[Install Apache Hop](https://hop.apache.org/download/) The example uses the `local` run configuration in the `default` project shipped with Apache Hop 2.20.0. The sample needs no database connection. The commands below use macOS or Linux. On Windows, use `hop-run.bat`. See the [Hop Run manual](https://hop.apache.org/manual/latest/hop-run/index.html) for run configurations, projects, and environments.

Hop writes to the same relative path. Save Hoppin's output under a separate name first. Set `HOP_HOME` to the directory containing `hop-run.sh`.

```sh
cp "out/売上_202612.csv" hoppin-output.csv
HOP_HOME=/path/to/apache-hop
"$HOP_HOME/hop-run.sh" --file="$PWD/売上変換.hpl" \
  --project=default --runconfig=local --parameters=YM=202612
hoppin compare-csv "out/売上_202612.csv" hoppin-output.csv
```

`compare-csv` checks the header and fields in row order. A match prints `Equal: 2 rows compared.` in this example. The command exits with `0` for a match, `2` for differences, or `1` if the comparison fails. If a field differs, use the row and column in the report to check the input value, type, formatting, and filter conditions.

To compare a fresh import of the original `.hpl` with Hop's existing output, use the command below. After editing the saved TOML, use `run` and `compare-csv` to test that edited definition.

```sh
hoppin hop compare --param YM=202612 \
  --hop-output "out/売上_202612.csv" "売上変換.hpl"
```

## Apply the process to your own project

1. Copy your project for testing, including `project-config.json`, `metadata/`, and referenced `.hpl` and `.hwf` files. If you use a separate Hop environment JSON, pass the test environment file to analysis and import with `--env PATH`.
2. Run `hoppin hop analyze ./hop-project` and start with a pipeline that has few side effects. Review variables, connections, relative paths, and import warnings. Check every output if the pipeline writes to several destinations.
3. Run Hop and Hoppin with the same inputs and parameters and point both at test destinations. Compare row counts, totals, NULLs, dates, precision, and rejected rows. For database outputs, write to test tables and reconcile by key.
4. Move workflows (`.hwf`) after verifying their child pipelines. Test action order, failure branches, and what happens when the workflow runs again.

## When something does not import

`hop analyze` gives every file one of five results. Start with what is `Ready` or `Ready with warnings`.

| Result | What to do |
| --- | --- |
| `Ready` | Import, run and compare. |
| `Ready with warnings` | Import, then check each note against your data. |
| `Partial` | The note names what needs a manual change or behaves differently. Change it in Hop or in the imported definition, or keep this pipeline in Hop. |
| `Planned` or `Unsupported` | Keep it in Hop, or rewrite the step with [Hoppin steps](pipelines.md). |

`hoppin hop import --dry-run --json ./hop-project` checks a whole project without writing files. Count the pipelines that each missing feature blocks, so that you know which rewrites pay off first.

See the [Apache Hop migration reference](hop-migration.md) for command details and supported transforms and actions. For editing imported definitions, see [Pipelines](pipelines.md) and [Workflows](workflows.md).
