//! Inspect and optionally apply non-destructive Snowflake schema changes.
use crate::replace_exec::CsvFiles;
use hoppin_core::locale::ValueFormat;
use hoppin_csv::{ColumnType, CsvOptions};
use hoppin_snowflake::RowSource;
use hoppin_snowflake::schema::{Column, actual_columns, apply, inspect};
use std::path::Path;

const HELP: &str = "\
hoppin snowflake-schema --table DB.SCHEMA.TABLE [--from FILE] [--column NAME=TYPE ...]\n\
                        [--offline] [--check] [--execute]\n\
--from reads the columns and their types from a CSV or Excel file (every row);\n\
--column overrides the type of one of them, or names columns without a file.\n\
Inspect the live table and print CREATE TABLE or ADD COLUMN statements.\n\
--offline prints CREATE TABLE without connecting to Snowflake.\n\
--check reads every value of --from and reports those that do not fit the\n\
column types (the live table's types when it exists). --decimal, --date-order\n\
and --locale say how the file writes numbers and dates.\n\
Without --execute nothing is changed. Type mismatches prevent all changes.\n\
Names are case-sensitive; quote shell arguments containing spaces or parentheses.\n\
Example: --column 'ID=NUMBER(38,0)' --column 'NAME=VARCHAR(200)'\n\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables, or from\n\
HOPPIN_SNOWFLAKE_NAME_* with --connection NAME.\n";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    table: String,
    columns: Vec<Column>,
    from: Option<String>,
    offline: bool,
    check: bool,
    format: ValueFormat,
    execute: bool,
    connection: Option<String>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut table = None;
    let mut columns: Vec<Column> = Vec::new();
    let mut from = None;
    let (mut execute, mut offline, mut check) = (false, false, false);
    let mut format = ValueFormat::default();
    let mut connection = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--table" => {
                if table.is_some() {
                    return Err("--table may be given once".into());
                }
                table = Some(value()?.clone());
            }
            "--column" => columns.push(Column::parse(value()?)?),
            "--from" => {
                if from.is_some() {
                    return Err("--from may be given once".into());
                }
                from = Some(value()?.clone());
            }
            "--connection" => connection = Some(value()?.clone()),
            "--execute" => execute = true,
            "--offline" => offline = true,
            "--check" => check = true,
            name if crate::format_opts::is_format_option(name) => {
                crate::format_opts::apply(name, value()?, &mut format)?
            }
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    if offline && execute {
        return Err("--offline cannot --execute".into());
    }
    if check && from.is_none() {
        return Err("--check needs --from".into());
    }
    if let Some(file) = &from {
        columns = merge(columns_of(Path::new(file), format)?, columns)?;
    }
    let options = Options {
        table: table.ok_or("--table is required")?,
        columns,
        from,
        offline,
        check,
        format,
        execute,
        connection,
    };
    hoppin_snowflake::schema::plan(&options.table, &options.columns, None)?;
    Ok(options)
}

/// The Snowflake type that keeps every value seen in a column.
fn snowflake_type(ty: ColumnType, scale: usize) -> String {
    match ty {
        ColumnType::Integer => "NUMBER(38,0)".into(),
        // More places than NUMBER holds: keep the text.
        ColumnType::Decimal if scale <= 37 => format!("NUMBER(38,{scale})"),
        ColumnType::Boolean => "BOOLEAN".into(),
        ColumnType::Date => "DATE".into(),
        ColumnType::Timestamp => "TIMESTAMP_NTZ(9)".into(),
        _ => "VARCHAR(16777216)".into(),
    }
}

/// The columns of a file, typed by all its values.
fn columns_of(file: &Path, format: ValueFormat) -> Result<Vec<Column>, String> {
    let name = file.to_string_lossy();
    let stats = if crate::replace_exec::is_csv(&name) {
        let options = CsvOptions {
            format,
            ..CsvOptions::default()
        };
        hoppin_csv::inspect::inspect(file, options)
            .map_err(|e| format!("{name}: {e}"))?
            .columns
    } else {
        let options = hoppin_excel::ExcelOptions {
            zero_padded_text: true,
            ..Default::default()
        };
        hoppin_excel::inspect::inspect(file, options)
            .map_err(|e| format!("{name}: {e}"))?
            .columns
    };
    if let Some(c) = stats.iter().find(|c| c.name.chars().any(char::is_control)) {
        return Err(format!(
            "{name}: the header {:?} contains a line break or another control character; \
             fix it in the file",
            c.name
        ));
    }
    Ok(stats
        .into_iter()
        .map(|c| Column {
            ty: snowflake_type(c.ty, c.max_scale),
            name: c.name,
        })
        .collect())
}

/// `--column` replaces the type of a column of `--from`.
fn merge(mut read: Vec<Column>, given: Vec<Column>) -> Result<Vec<Column>, String> {
    for column in given {
        let found = read
            .iter_mut()
            .find(|c| c.name == column.name)
            .ok_or_else(|| format!("--column {}: the file has no such column", column.name))?;
        found.ty = column.ty;
    }
    Ok(read)
}

/// Words Snowflake reserves: as column names they need double quotes.
const RESERVED: &str = " ACCOUNT ALL ALTER AND ANY AS BETWEEN BY CASE CAST CHECK COLUMN CONNECT \
    CONNECTION CONSTRAINT CREATE CROSS CURRENT CURRENT_DATE CURRENT_TIME CURRENT_TIMESTAMP \
    CURRENT_USER DATABASE DELETE DISTINCT DROP ELSE EXISTS FALSE FOLLOWING FOR FROM FULL GRANT \
    GROUP GSCLUSTER HAVING ILIKE IN INCREMENT INNER INSERT INTERSECT INTO IS ISSUE JOIN LATERAL \
    LEFT LIKE LOCALTIME LOCALTIMESTAMP MINUS NATURAL NOT NULL OF ON OR ORDER ORGANIZATION \
    QUALIFY REGEXP REVOKE RIGHT RLIKE ROW ROWS SAMPLE SCHEMA SELECT SET SOME START TABLE \
    TABLESAMPLE THEN TO TRIGGER TRUE TRY_CAST UNION UNIQUE UPDATE USING VALUES VIEW WHEN \
    WHENEVER WHERE WINDOW WITH ";

/// Names that hand-written SQL has to put in double quotes: all but
/// upper-case ASCII words that are not reserved.
fn needs_quotes(name: &str) -> bool {
    let plain = name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '$');
    !plain || RESERVED.contains(&format!(" {name} "))
}

/// How the values of one column fit its type.
#[derive(Default)]
struct Checked {
    values: u64,
    failed: u64,
    examples: Vec<String>,
    integer_digits: usize,
    decimals: usize,
}

/// The value type and, for `VARCHAR(n)`, the longest text of a column type.
fn limits(ty: &str) -> (hoppin_core::sql::ColumnType, Option<usize>) {
    let (base, args) = ty.split_once('(').unwrap_or((ty, ""));
    let mut args = args
        .trim_end_matches(')')
        .split(',')
        .map(|a| a.trim().parse::<u32>().ok());
    let first = args.next().flatten();
    let second = args.next().flatten();
    let max_chars = (base == "VARCHAR").then_some(first).flatten();
    (
        hoppin_snowflake::values::column_type(base, first, second),
        max_chars.map(|n| n as usize),
    )
}

/// Read every value of `file` and fit it to the type of its column, as a
/// load would.
fn check_values(
    file: &str,
    columns: &[Column],
    format: ValueFormat,
) -> Result<Vec<Checked>, String> {
    let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let types: Vec<_> = columns.iter().map(|c| limits(&c.ty)).collect();
    let mut source = CsvFiles::new(vec![file.to_string()], names)
        .with_excel_options(crate::excel_cmd::default_options())
        .with_csv_options(CsvOptions {
            format,
            ..CsvOptions::default()
        });
    let mut checked: Vec<Checked> = columns.iter().map(|_| Checked::default()).collect();
    while let Some(row) = source.next_row()? {
        let line = source.position().map_or(0, |(_, line)| line);
        let format = if source.reading_spreadsheet() {
            ValueFormat::default()
        } else {
            format
        };
        for ((value, (ty, max_chars)), c) in row.iter().zip(&types).zip(&mut checked) {
            let Some(text) = value else { continue };
            c.values += 1;
            let failure = match hoppin_snowflake::values::fit_text(*ty, &format, text) {
                Ok(fitted) => {
                    if matches!(ty, hoppin_core::sql::ColumnType::Decimal { .. }) {
                        let digits = fitted.trim_start_matches('-');
                        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
                        c.integer_digits = c.integer_digits.max(int.trim_start_matches('0').len());
                        c.decimals = c.decimals.max(frac.len());
                    }
                    max_chars
                        .filter(|max| fitted.chars().count() > *max)
                        .map(|max| format!("{text:?} is longer than {max} characters"))
                }
                Err(why) => Some(why),
            };
            if let Some(why) = failure {
                c.failed += 1;
                if c.examples.len() < 5 {
                    c.examples.push(format!("row {line}: {why}"));
                }
            }
        }
    }
    Ok(checked)
}

/// Print the result of [`check_values`]; `false` when a value does not fit.
fn report(columns: &[Column], checked: &[Checked]) -> bool {
    for (column, c) in columns.iter().zip(checked) {
        if column.ty.starts_with("NUMBER") {
            eprintln!(
                "check: {} {}: {} values, up to {} integer digits and {} decimals",
                column.name, column.ty, c.values, c.integer_digits, c.decimals
            );
        }
        if c.failed > 0 {
            eprintln!(
                "check: {} {}: {} values do not fit",
                column.name, column.ty, c.failed
            );
            for example in &c.examples {
                eprintln!("check:   {example}");
            }
        }
    }
    let ok = checked.iter().all(|c| c.failed == 0);
    if ok {
        eprintln!("check: every value fits");
    }
    ok
}

/// The declared columns with the types the live table already has.
fn with_live_types(declared: &[Column], live: &[Column]) -> Vec<Column> {
    declared
        .iter()
        .map(|c| live.iter().find(|l| l.name == c.name).unwrap_or(c).clone())
        .collect()
}

fn note_quoted_names(columns: &[Column]) {
    let quoted: Vec<String> = columns
        .iter()
        .filter(|c| needs_quotes(&c.name))
        .map(|c| format!("\"{}\"", c.name.replace('"', "\"\"")))
        .collect();
    if !quoted.is_empty() {
        eprintln!(
            "note: in hand-written SQL these names need double quotes: {}",
            quoted.join(", ")
        );
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return Ok(0);
    }
    let options = parse(args)?;
    note_quoted_names(&options.columns);
    if options.offline {
        let plan = hoppin_snowflake::schema::plan(&options.table, &options.columns, None)?;
        for sql in &plan.statements {
            println!("{sql};");
        }
        return match &options.from {
            Some(file) if options.check => {
                let checked = check_values(file, &options.columns, options.format)?;
                Ok(u8::from(!report(&options.columns, &checked)))
            }
            _ => Ok(0),
        };
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_connection(options.connection.as_deref())
        .map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| e.to_string())?;
        let plan = inspect(&mut session, &options.table, &options.columns).await?;
        for sql in &plan.statements {
            println!("{sql};");
        }
        for mismatch in &plan.mismatches {
            eprintln!("type mismatch: {mismatch}");
        }
        let mut fits = true;
        if let Some(file) = options.from.as_ref().filter(|_| options.check) {
            let columns = match actual_columns(&mut session, &options.table).await? {
                Some(live) => with_live_types(&options.columns, &live),
                None => options.columns.clone(),
            };
            let checked = check_values(file, &columns, options.format)?;
            fits = report(&columns, &checked);
        }
        if !plan.mismatches.is_empty() {
            eprintln!("no schema changes applied; resolve type mismatches first");
            return Ok(1);
        }
        if plan.statements.is_empty() {
            println!("No schema changes needed.");
            return Ok(u8::from(!fits));
        }
        if !fits {
            eprintln!("no schema changes applied; some values do not fit the column types");
            return Ok(1);
        }
        if !options.execute {
            println!("-- dry run: nothing was changed. Add --execute to apply.");
            return Ok(0);
        }
        let count = apply(&mut session, &plan).await?;
        println!("Applied {count} schema change(s).");
        Ok(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn types_from_a_file() {
        let dir = std::env::temp_dir().join(format!("hoppin-schema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sales.csv");
        std::fs::write(
            &file,
            "月,金額,郵便番号,日付\n202611,\"1,234.50\",0120,2026/11/01\n",
        )
        .unwrap();
        let p = parse(&args(&[
            "--table",
            "T",
            "--from",
            file.to_str().unwrap(),
            "--column",
            "月=VARCHAR(6)",
        ]))
        .unwrap();
        let types: Vec<_> = p.columns.iter().map(|c| c.ty.as_str()).collect();
        assert_eq!(
            types,
            ["VARCHAR(6)", "NUMBER(38,2)", "VARCHAR(16777216)", "DATE"]
        );
        assert!(
            parse(&args(&[
                "--table",
                "T",
                "--from",
                file.to_str().unwrap(),
                "--column",
                "x=INT"
            ]))
            .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn offline_check_finds_values_that_do_not_fit() {
        let dir = std::env::temp_dir().join(format!("hoppin-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sales.csv");
        std::fs::write(
            &file,
            "ID,金額,order\n1,\"1,234.5\",abc\n2,1.234,abcd\n3,100000,\n",
        )
        .unwrap();
        let path = file.to_str().unwrap();
        let p = parse(&args(&[
            "--table",
            "T",
            "--from",
            path,
            "--offline",
            "--check",
            "--column",
            "金額=NUMBER(6,2)",
            "--column",
            "order=VARCHAR(3)",
        ]))
        .unwrap();
        let checked = check_values(path, &p.columns, p.format).unwrap();
        assert_eq!(
            checked.iter().map(|c| c.failed).collect::<Vec<_>>(),
            [0, 2, 1]
        );
        assert!(checked[1].examples[0].starts_with("row 3:"));
        assert!(!report(&p.columns, &checked));
        assert!(needs_quotes("order") && needs_quotes("ORDER") && needs_quotes("金額"));
        assert!(!needs_quotes("ID"));
        assert!(parse(&args(&["--table", "T", "--column", "A=INT", "--check"])).is_err());
        assert!(
            parse(&args(&[
                "--table",
                "T",
                "--column",
                "A=INT",
                "--offline",
                "--execute"
            ]))
            .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parse_validates_required_and_duplicate_options() {
        let p = parse(&args(&[
            "--table",
            "DB.S.T",
            "--column",
            "ID=NUMBER(38,0)",
            "--column",
            "名=VARCHAR(100)",
        ]))
        .unwrap();
        assert!(!p.execute);
        assert_eq!(p.columns.len(), 2);
        assert!(parse(&args(&["--table", "T"])).is_err());
        assert!(
            parse(&args(&[
                "--table", "T", "--table", "U", "--column", "ID=INT"
            ]))
            .is_err()
        );
        assert!(
            parse(&args(&[
                "--table", "T", "--column", "ID=INT", "--column", "ID=INT"
            ]))
            .is_err()
        );
        assert!(
            parse(&args(&[
                "--table",
                "T",
                "--column",
                "ID=VARCHAR(1);DROP TABLE X"
            ]))
            .is_err()
        );
    }
}
