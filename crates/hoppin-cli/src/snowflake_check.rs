//! `hoppin snowflake-check`: connect and check what a load needs, without
//! changing anything.

use hoppin_engine::snowflake_stage::StageLocation;
use hoppin_snowflake::{Executor, SnowflakeConfig, columns_query};

const HELP: &str = "\
hoppin snowflake-check [--connection NAME] [--table DB.SCHEMA.TABLE]\n\
                       [--stage @DB.SCHEMA.STAGE --stage-url s3://|az://|gs://FOLDER]\n\
Connect to Snowflake and report the account, user, role, warehouse, database\n\
and schema of the session. Optionally check that a table and a stage can be\n\
seen. Nothing is changed. Credentials come from HOPPIN_SNOWFLAKE_* variables\n\
(HOPPIN_SNOWFLAKE_NAME_* with --connection NAME).\n";

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    connection: Option<String>,
    table: Option<String>,
    stage: Option<(String, String)>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let (mut stage, mut url) = (None, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let value = it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--connection" => o.connection = Some(value?.clone()),
            "--table" => o.table = Some(value?.clone()),
            "--stage" => stage = Some(value?.clone()),
            "--stage-url" => url = Some(value?.clone()),
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    o.stage = match (stage, url) {
        (Some(s), Some(u)) => Some((s, u)),
        (None, None) => None,
        _ => return Err("--stage and --stage-url go together".into()),
    };
    Ok(o)
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return Ok(0);
    }
    let options = parse(args)?;
    let stage = options
        .stage
        .as_ref()
        .map(|(s, u)| StageLocation::parse(s, u))
        .transpose()?;
    let config = match &options.connection {
        Some(name) => SnowflakeConfig::from_url(&format!("snowflake://{name}")),
        None => SnowflakeConfig::from_env(),
    }
    .map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| format!("cannot connect to Snowflake: {e}"))?;
        let ok = check(&mut session, options.table.as_deref(), stage.as_ref()).await?;
        Ok(u8::from(!ok))
    })
}

/// Print each check; `false` when one of them failed.
async fn check<E: Executor>(
    session: &mut E,
    table: Option<&str>,
    stage: Option<&StageLocation>,
) -> Result<bool, String> {
    let mut ok = true;
    let sql = "SELECT TO_JSON(OBJECT_CONSTRUCT_KEEP_NULL('account', CURRENT_ACCOUNT(), \
               'user', CURRENT_USER(), 'role', CURRENT_ROLE(), 'warehouse', CURRENT_WAREHOUSE(), \
               'database', CURRENT_DATABASE(), 'schema', CURRENT_SCHEMA()))";
    let rows = session
        .query_strings(sql)
        .await
        .map_err(|e| format!("connected, but cannot query: {e}"))?
        .unwrap_or_default();
    let info: serde_json::Value = rows
        .first()
        .and_then(|r| serde_json::from_str(r).ok())
        .ok_or("connected, but the session cannot be described")?;
    println!("connected to Snowflake");
    for key in ["account", "user", "role", "warehouse", "database", "schema"] {
        match info[key].as_str() {
            Some(v) => println!("  {key}: {v}"),
            None => println!("  {key}: (none)"),
        }
    }
    if info["warehouse"].is_null() {
        println!("warning: no warehouse; set HOPPIN_SNOWFLAKE_WAREHOUSE or a user default");
        ok = false;
    }
    if let Some(table) = table {
        match session.query_strings(&columns_query(table)).await {
            Ok(Some(columns)) if !columns.is_empty() => {
                println!(
                    "table {table}: {} columns ({})",
                    columns.len(),
                    columns.join(", ")
                );
            }
            Ok(_) => {
                println!("table {table}: not found (names are case-sensitive), or no access");
                ok = false;
            }
            Err(e) => {
                println!("table {table}: {e}");
                ok = false;
            }
        }
    }
    if let Some(stage) = stage {
        match stage.check(session).await {
            Ok(()) => println!("stage {}: matches --stage-url", stage.location),
            Err(e) => {
                println!("stage {}: {e}", stage.location);
                ok = false;
            }
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_snowflake::exec::ExecError;

    struct Mock {
        warehouse: bool,
        columns: Vec<String>,
    }

    impl Executor for Mock {
        async fn execute(&mut self, _: &str) -> Result<(), ExecError> {
            unreachable!("the check changes nothing")
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), ExecError> {
            unreachable!("the check changes nothing")
        }
        async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
            unreachable!()
        }
        async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
            if sql.contains("CURRENT_ROLE") {
                let warehouse = if self.warehouse { "\"WH\"" } else { "null" };
                Ok(Some(vec![format!(r#"{{"warehouse":{warehouse}}}"#)]))
            } else {
                Ok(Some(self.columns.clone()))
            }
        }
    }

    fn ok(warehouse: bool, columns: &[&str]) -> bool {
        let mut mock = Mock {
            warehouse,
            columns: columns.iter().map(|c| c.to_string()).collect(),
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(check(&mut mock, Some("T"), None))
            .unwrap()
    }

    #[test]
    fn missing_warehouse_or_table_fails() {
        assert!(ok(true, &["A"]));
        assert!(!ok(false, &["A"]));
        assert!(!ok(true, &[]));
    }

    #[test]
    fn arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse(&args(&["--connection", "prod", "--table", "T"])).unwrap(),
            Options {
                connection: Some("prod".into()),
                table: Some("T".into()),
                stage: None
            }
        );
        assert!(parse(&args(&["--stage", "@S"])).is_err());
        assert!(parse(&args(&["--table"])).is_err());
        assert!(parse(&args(&["--x", "1"])).is_err());
    }
}
