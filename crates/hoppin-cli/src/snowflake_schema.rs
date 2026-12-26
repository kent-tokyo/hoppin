//! Inspect and optionally apply non-destructive Snowflake schema changes.
use hoppin_csv::{ColumnType, CsvOptions};
use hoppin_snowflake::schema::{Column, apply, inspect};
use std::path::Path;

const HELP: &str = "\
hoppin snowflake-schema --table DB.SCHEMA.TABLE [--from FILE] [--column NAME=TYPE ...] [--execute]\n\
--from reads the columns and their types from a CSV or Excel file (every row);\n\
--column overrides the type of one of them, or names columns without a file.\n\
Inspect the live table and print CREATE TABLE or ADD COLUMN statements.\n\
Without --execute nothing is changed. Type mismatches prevent all changes.\n\
Names are case-sensitive; quote shell arguments containing spaces or parentheses.\n\
Example: --column 'ID=NUMBER(38,0)' --column 'NAME=VARCHAR(200)'\n\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables.\n";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    table: String,
    columns: Vec<Column>,
    execute: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut table = None;
    let mut columns: Vec<Column> = Vec::new();
    let mut from = None;
    let mut execute = false;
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
            "--execute" => execute = true,
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    if let Some(file) = from {
        columns = merge(columns_of(Path::new(&file))?, columns)?;
    }
    let options = Options {
        table: table.ok_or("--table is required")?,
        columns,
        execute,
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
fn columns_of(file: &Path) -> Result<Vec<Column>, String> {
    let name = file.to_string_lossy();
    let stats = if crate::replace_exec::is_csv(&name) {
        hoppin_csv::inspect::inspect(file, CsvOptions::default())
            .map_err(|e| format!("{name}: {e}"))?
            .columns
    } else {
        hoppin_excel::inspect::inspect(file, Default::default())
            .map_err(|e| format!("{name}: {e}"))?
            .columns
    };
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

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return Ok(0);
    }
    let options = parse(args)?;
    let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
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
        if !plan.mismatches.is_empty() {
            eprintln!("no schema changes applied; resolve type mismatches first");
            return Ok(1);
        }
        if plan.statements.is_empty() {
            println!("No schema changes needed.");
            return Ok(0);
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
