//! Inspect and optionally apply non-destructive Snowflake schema changes.
use hoppin_snowflake::schema::{Column, apply, inspect};

const HELP: &str = "\
hoppin snowflake-schema --table DB.SCHEMA.TABLE --column NAME=TYPE [--column NAME=TYPE ...] [--execute]\n\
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
    let mut columns = Vec::new();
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
            "--execute" => execute = true,
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    let options = Options {
        table: table.ok_or("--table is required")?,
        columns,
        execute,
    };
    hoppin_snowflake::schema::plan(&options.table, &options.columns, None)?;
    Ok(options)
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
