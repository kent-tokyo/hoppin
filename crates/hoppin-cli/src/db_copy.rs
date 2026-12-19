//! `hoppin db copy`: copy a table or query from one database to another
//! (PostgreSQL, MySQL, MariaDB, SQLite), through the pipeline engine.

use std::path::PathBuf;

use hoppin_db::{ColumnDef, Db, create_table, redact_url};
use hoppin_engine::definition::PipelineDef;
use hoppin_engine::runner::{self, RunOptions};

pub const HELP: &str = "\
hoppin db copy: copy a table or query from one database to another

Usage:
  hoppin db copy --from URL (--table NAME | --query SQL) --to URL
                 [--to-table NAME] [--create] [--truncate]
                 [--mode insert|insert-new|upsert|update|delete [--keys A,B] [--update C,D]]
                 [--incremental COLUMN --state FILE [--incremental-key A,B]
                  [--lookback 30m] [--full]] [--json]

Reads from --from and writes to --to in one transaction (all rows or none),
with the same type conversion, bulk loading (COPY on PostgreSQL) and load
history as a pipeline's db-output step. The URLs may also come from the
HOPPIN_DB_FROM_URL and HOPPIN_DB_TO_URL environment variables, which keep
passwords out of your shell history.

  --to-table NAME   target table (default: the --table name)
  --create          create the target table when it does not exist, with
                    types mapped for the target database (NUMERIC(14,2)
                    stays exact, VARCHAR(20) keeps its length; --keys
                    become the primary key)
  --truncate        delete the target's rows first (same transaction)
  --mode, --keys    upsert / update / delete by key, or insert-new (add only
                    keys not there yet); without --keys: the target's
                    primary key (see docs/pipelines.md)
  --incremental COL read only rows after the last row of the last run, by
                    COL; the checkpoint is kept in --state FILE and saved
                    only after the copy committed (--full: read everything)
  --incremental-key A,B
                    tells rows with the same COL apart, so rows added later
                    with the same time are not missed (default: the
                    --table's primary key)
  --lookback 30m    read this much before the last value again on every
                    run (s, m, h, d; a number for a number column), for
                    rows written late; needs --mode upsert or insert-new

Examples:
  hoppin db copy --from mysql://etl@shop/shop --table orders \\
                 --to postgres://etl@dwh/dwh --to-table raw.orders --create
  hoppin db copy --from \"$SHOP\" --table orders --to \"$DWH\" --mode upsert \\
                 --keys order_id --incremental updated_at --state orders.state.json
";

#[derive(Default)]
struct Args {
    from: Option<String>,
    to: Option<String>,
    table: Option<String>,
    query: Option<String>,
    to_table: Option<String>,
    create: bool,
    truncate: bool,
    mode: Option<String>,
    keys: Vec<String>,
    update: Vec<String>,
    incremental: Option<String>,
    incremental_key: Vec<String>,
    lookback: Option<String>,
    state: Option<PathBuf>,
    full: bool,
    json: bool,
}

fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn run(raw: &[String]) -> Result<u8, String> {
    let mut a = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--from" => a.from = Some(val(arg)?),
            "--to" => a.to = Some(val(arg)?),
            "--table" => a.table = Some(val(arg)?),
            "--query" => a.query = Some(val(arg)?),
            "--to-table" => a.to_table = Some(val(arg)?),
            "--create" => a.create = true,
            "--truncate" => a.truncate = true,
            "--mode" => a.mode = Some(val(arg)?),
            "--keys" => a.keys = list(&val(arg)?),
            "--update" => a.update = list(&val(arg)?),
            "--incremental" => a.incremental = Some(val(arg)?),
            "--incremental-key" => a.incremental_key = list(&val(arg)?),
            "--lookback" => a.lookback = Some(val(arg)?),
            "--state" => a.state = Some(PathBuf::from(val(arg)?)),
            "--full" => a.full = true,
            "--json" => a.json = true,
            s => {
                const ALL: [&str; 16] = [
                    "--from",
                    "--to",
                    "--table",
                    "--query",
                    "--to-table",
                    "--create",
                    "--truncate",
                    "--mode",
                    "--keys",
                    "--update",
                    "--incremental",
                    "--incremental-key",
                    "--lookback",
                    "--state",
                    "--full",
                    "--json",
                ];
                let hint = hoppin_engine::suggest::closest(s, ALL.iter().copied())
                    .map(|c| format!(" (did you mean {c}?)"))
                    .unwrap_or_default();
                return Err(format!(
                    "unknown argument {s}{hint}; see `hoppin db copy --help`"
                ));
            }
        }
    }
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let from = a
        .from
        .clone()
        .or_else(|| env("HOPPIN_DB_FROM_URL"))
        .ok_or("give --from URL (or set HOPPIN_DB_FROM_URL)")?;
    let to =
        a.to.clone()
            .or_else(|| env("HOPPIN_DB_TO_URL"))
            .ok_or("give --to URL (or set HOPPIN_DB_TO_URL)")?;
    if a.table.is_some() == a.query.is_some() {
        return Err("give --table NAME or --query SQL (one of them)".into());
    }
    let to_table = a
        .to_table
        .clone()
        .or_else(|| a.table.clone())
        .ok_or("with --query, give --to-table NAME")?;
    if a.incremental.is_some() && a.state.is_none() {
        return Err(
            "--incremental keeps its checkpoint in a file: add --state FILE, for example \
             --state orders.state.json"
                .into(),
        );
    }
    if a.create {
        create_if_missing(&a, &from, &to, &to_table)?;
    }

    // The copy is a two-step pipeline, checked like a definition file.
    let mut toml = String::from("[[steps]]\nname = \"source\"\ntype = \"db-input\"\n");
    // A JSON string is a valid TOML basic string.
    let q = |s: &str| serde_json::to_string(s).expect("a string");
    let l = |v: &[String]| {
        format!(
            "[{}]",
            v.iter().map(|x| q(x)).collect::<Vec<_>>().join(", ")
        )
    };
    toml += &format!("url = {}\n", q(&from));
    match (&a.table, &a.query) {
        (Some(t), _) => toml += &format!("table = {}\n", q(t)),
        (_, Some(s)) => toml += &format!("query = {}\n", q(s)),
        _ => unreachable!("checked"),
    }
    if let Some(c) = &a.incremental {
        toml += &format!("incremental = {}\n", q(c));
        if !a.incremental_key.is_empty() {
            toml += &format!("incremental-key = {}\n", l(&a.incremental_key));
        }
        if let Some(lb) = &a.lookback {
            toml += &format!("lookback = {}\n", q(lb));
        }
    } else if !a.incremental_key.is_empty() || a.lookback.is_some() {
        return Err("--incremental-key and --lookback go with --incremental COLUMN".into());
    }
    toml += &format!(
        "[[steps]]\nname = \"target\"\ntype = \"db-output\"\nurl = {}\ntable = {}\n",
        q(&to),
        q(&to_table)
    );
    if a.truncate {
        toml += "truncate = true\n";
    }
    if let Some(m) = &a.mode {
        toml += &format!("mode = {}\n", q(m));
    }
    if !a.keys.is_empty() && (a.mode.is_some() || !a.create) {
        toml += &format!("keys = {}\n", l(&a.keys));
    }
    if !a.update.is_empty() {
        toml += &format!("update = {}\n", l(&a.update));
    }
    let def: PipelineDef = hoppin_engine::definition::parse(&toml).map_err(|e| {
        // The step names are internal: point at the options instead.
        e.replace("step `target`", "--to")
            .replace("step `source`", "--from")
    })?;
    let opts = RunOptions {
        base_dir: PathBuf::from("."),
        state_file: a.state.clone(),
        full: a.full,
        ..RunOptions::default()
    };
    let r = runner::run(&def, &opts).map_err(|e| {
        e.replace("step `target`", "target")
            .replace("step `source`", "source")
    })?;
    let rep = &r.report;
    if a.json {
        let out = serde_json::json!({
            "ok": true,
            "from": redact_url(&from),
            "to": redact_url(&to),
            "table": to_table,
            "rows_read": rep.read,
            "rows_written": rep.written,
            "seconds": rep.elapsed.as_secs_f64(),
            "checkpoints": r.checkpoints.iter().map(|(_, m)| m.to_json()).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).expect("JSON"));
        return Ok(0);
    }
    let n = hoppin_csv::inspect::thousands;
    println!(
        "{} -> {} at {}: {} rows read, {} written ({:.2} s)",
        r.inputs[0].1.display(),
        to_table,
        redact_url(&to),
        n(rep.read),
        n(rep.written),
        rep.elapsed.as_secs_f64()
    );
    for (_, m) in &r.checkpoints {
        println!("  checkpoint: {m}");
    }
    Ok(0)
}

/// `--create`: makes the target table like the source when it is missing.
fn create_if_missing(a: &Args, from: &str, to: &str, to_table: &str) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let connect = |url: String| async move {
            Db::connect(&url)
                .await
                .map_err(|e| format!("cannot connect to {}: {e}", redact_url(&url)))
        };
        let mut target = connect(to.to_string()).await?;
        if !target
            .column_types(to_table)
            .await
            .map_err(|e| e.to_string())?
            .is_empty()
        {
            return Ok(());
        }
        let mut source = connect(from.to_string()).await?;
        let columns = match (&a.table, &a.query) {
            (Some(t), _) => {
                let defs = source.column_defs(t).await.map_err(|e| e.to_string())?;
                if defs.is_empty() {
                    return Err(format!("table {t} not found at {}", redact_url(from)));
                }
                defs
            }
            (_, Some(q)) => {
                ColumnDef::from_schema(&source.describe(q).await.map_err(|e| e.to_string())?)
            }
            _ => unreachable!("checked"),
        };
        for k in &a.keys {
            if !columns.iter().any(|c| c.name == *k) {
                let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
                let hint = hoppin_engine::suggest::closest(k, names.iter().copied())
                    .map(|c| format!(" (did you mean {c}?)"))
                    .unwrap_or_default();
                return Err(format!("key column {k} is not in the source{hint}"));
            }
        }
        let sql = create_table(target.dialect(), to_table, &columns, &a.keys);
        target
            .execute(&sql)
            .await
            .map_err(|e| format!("cannot create {to_table}: {e}\n{sql}"))?;
        println!("created {to_table} at {}", redact_url(to));
        Ok(())
    })
}
