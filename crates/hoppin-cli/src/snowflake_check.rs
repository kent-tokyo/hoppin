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
#[path = "../tests/unit/snowflake_check_tests.rs"]
mod tests;
