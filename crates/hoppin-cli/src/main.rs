//! `hoppin` command line interface.

// Pipeline steps run on their own threads and pass rows to each other: the
// system allocator then spends its time on locks when one thread frees what
// another allocated. mimalloc frees such memory without them. It is built
// without transparent huge pages (`no_thp`, Linux only): where the kernel
// enables them for every process, they tripled peak memory (about 28 MB
// instead of 12 MB for a 10M-row CSV) with no gain in speed.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod audit_cmd;
mod compare_csv;
mod compare_excel;
mod compare_runs;
mod csv_cmd;
mod db_cmd;
mod db_copy;
mod db_load;
mod doctor;
mod excel_cmd;
mod excel_convert;
mod format_opts;
mod git_cmd;
mod hop_audit;
mod hop_cmd;
mod hop_csv_manifest;
mod hop_diff;
mod hop_fallback;
mod hop_staged_policy;
mod hop_stamp;
mod hop_year_policy;
mod kettle_cmd;
mod knime_cmd;
mod lineage_cmd;
mod load_columns;
mod mcp;
mod mcp_load;
mod mcp_refs;
mod migrate_cmd;
mod notify;
mod profile_trend;
// The only foreign-code boundary; executed in a dedicated child process.
#[allow(unsafe_code)]
mod native_udf;
mod rejects_cmd;
mod replace_exec;
mod replace_plan;
mod run_cmd;
mod serve;
mod serve_replace;
mod service_cmd;
mod snowflake_check;
mod snowflake_copy;
mod snowflake_schema;
mod talend_cmd;
mod test_cmd;
mod tz;
mod users_cmd;
mod vars_cmd;
mod verify_migration;

use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  hoppin --version
  hoppin doctor                              version, OS, encodings, connectors
  hoppin inspect [options] <files...>        (see `hoppin inspect --help`)
  hoppin convert [options] <input> <output>  (see `hoppin convert --help`)
  hoppin map-columns <source> <target>       propose which column goes where (see --help)
  hoppin mutate <input> <output>             a copy with known faults, to test checks
  hoppin synth <input> <output>              made-up rows shaped like a file, for tests
  hoppin replace [options] <files...>        (see `hoppin replace-plan --help`)
  hoppin snowflake-copy [options]             load staged files (see --help)
  hoppin snowflake-schema [options]           inspect or update a table schema (see --help)
  hoppin snowflake-check [options]            check the Snowflake connection (see --help)
  hoppin replace-plan [options] <files...>   (see `hoppin replace-plan --help`)
  hoppin notify-test [options]               (see `hoppin notify-test --help`)
  hoppin serve [--port N] [--open]           web UI in a browser (see `hoppin serve --help`)
  hoppin users add|list|password|remove|off  who may sign in to hoppin serve (see `hoppin users --help`)
  hoppin service install|uninstall|status    start hoppin serve with the computer (see `hoppin service --help`)
  hoppin git status [--folder DIR] [--json]  Git changes to definition candidates
  hoppin lineage [--folder DIR] [--json|--mermaid]  what reads, writes and runs what
  hoppin mcp [--root DIR] [--allow-execute]  MCP server for AI clients (see `hoppin mcp --help`)
  hoppin mcp review DIR PLAN_ID             review and approve a saved load in a terminal
  hoppin db check|export|load [options]      PostgreSQL / MySQL / MariaDB / SQLite (see `hoppin db --help`)
  hoppin migrate [--json] <folder>           what converts from Hop, Pentaho, Talend and KNIME
  hoppin kettle analyze|import ...            Pentaho assets (see `hoppin kettle --help`)
  hoppin talend analyze|import ...            Talend jobs (see `hoppin talend --help`)
  hoppin knime analyze|import ...            KNIME workflows (see `hoppin knime --help`)
  hoppin hop analyze|import ...              Apache Hop projects: migration report, import (see `hoppin hop --help`)
  hoppin run [--param K=V] <file.toml>       run a pipeline or workflow definition (see `hoppin run --help`)
  hoppin vars [--param K=V] <file.toml>      values a definition would run with (see `hoppin vars --help`)
  hoppin compare-csv [options] BEFORE AFTER  compare CSV outputs by field
  hoppin profile-trend REPORT REPORT...      compare profile reports across runs
  hoppin compare-runs [--json] BEFORE AFTER compare saved execution reports
  hoppin verify-migration CHECKS.toml        one verdict from run reports and CSV outputs
  hoppin test <file.test.toml | folder>      run pipeline tests (see `hoppin test --help`)";

/// The name a draft is written to, beside where the definition would be.
fn draft_text(text: &str) -> String {
    text.replace(".hoppin.toml", ".draft.toml")
}

fn draft_name(path: &std::path::Path) -> std::path::PathBuf {
    path.with_file_name(draft_text(
        &path.file_name().unwrap_or_default().to_string_lossy(),
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["__udf-native-host"] {
        return if native_udf::run().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let note = audit_cmd::note(&args);
    let code = command(&args);
    if let Some(n) = note {
        let ok = code == ExitCode::SUCCESS;
        hoppin_server::audit_command(&n.folder, &n.command, &n.target, ok);
    }
    code
}

fn command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("hoppin {}", hoppin_core::VERSION);
            ExitCode::SUCCESS
        }
        Some("replace-plan") => match replace_plan::run(&args[1..]) {
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("replace") => ExitCode::from(replace_exec::run(&args[1..])),
        Some("snowflake-schema") => match snowflake_schema::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("snowflake-check") => match snowflake_check::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("snowflake-copy") => match snowflake_copy::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("doctor") => {
            print!("{}", doctor::report());
            ExitCode::SUCCESS
        }
        Some("map-columns") => match csv_cmd::run_map_columns(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("synth") => match csv_cmd::run_synth(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("mutate") => match csv_cmd::run_mutate(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some(cmd @ ("inspect" | "convert")) => {
            let result = if cmd == "inspect" && excel_cmd::wants(&args[1..]) {
                excel_cmd::run_inspect(&args[1..])
            } else if cmd == "inspect" {
                csv_cmd::run_inspect(&args[1..])
            } else if excel_cmd::wants_convert(&args[1..]) {
                if args[1..].iter().any(|a| a == "--help" || a == "-h") {
                    print!("{}", excel_convert::HELP);
                    Ok(0)
                } else {
                    excel_convert::run_convert(&args[1..])
                }
            } else {
                csv_cmd::run_convert(&args[1..])
            };
            match result {
                Ok(code) => ExitCode::from(code),
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("serve") => match serve::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("git") => match git_cmd::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("lineage") => match lineage_cmd::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::from(2)
            }
        },
        Some("users") => match users_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("service") => match service_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("mcp") => match mcp::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("db") => match db_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("run") => match run_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("rejects") => match rejects_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("compare-runs") => match compare_runs::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("compare-csv") => match compare_csv::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("profile-trend") => match profile_trend::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("verify-migration") => match verify_migration::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("test") => match test_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("vars") => match vars_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("kettle") => match kettle_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("talend") => match talend_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("migrate") => match migrate_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("knime") => match knime_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("hop") => match hop_cmd::run(&args[1..]) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Some("notify-test") => match notify::notify_test(&args[1..]) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            println!("hoppin {}", hoppin_core::VERSION);
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
    }
}
