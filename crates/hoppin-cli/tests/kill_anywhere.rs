//! Loads killed at arbitrary moments and started again, until one finishes:
//! no row is lost, and none is written twice. The fault-injection tests stop
//! a run at chosen points; this one stops it wherever it happens to be.
//!
//! It uses SQLite, and also PostgreSQL and MySQL when
//! `HOPPIN_TEST_POSTGRES_URL` / `HOPPIN_TEST_MYSQL_URL` name a server (the
//! Databases workflow does, weekly with more scenarios).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::hoppin;

fn sql(url: &str, statements: &[String]) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            for s in statements {
                db.execute(s).await.unwrap();
            }
        });
}

fn export(url: &str, query: &str) -> String {
    let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", query]);
    assert_eq!(code, Some(0), "{out}{err}");
    out.replace("\r\n", "\n")
}

/// Starts `args` and kills it after a while, again and again, until one run
/// ends by itself. Returns how many were killed.
fn run_through_kills(args: &[&str], seed: u64) -> u32 {
    let mut state = seed * 2654435761 + 1;
    // How long an undisturbed run of this size takes is not known: the wait
    // grows until a run gets through.
    let mut longest = Duration::from_millis(20);
    // Under cargo llvm-cov, a process killed while it writes its profile
    // leaves a truncated file that stops the whole report: keep them apart.
    let profiles = tempfile::tempdir().unwrap();
    for killed in 0..200 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let wait = longest.mul_f64((state % 1000) as f64 / 1000.0);
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env("LLVM_PROFILE_FILE", profiles.path().join("%p.profraw"))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {
                let out = child.wait_with_output().unwrap();
                let error = String::from_utf8_lossy(&out.stderr);
                assert!(out.status.success(), "a restarted run failed: {error}");
                return killed;
            }
            if started.elapsed() >= wait {
                child.kill().unwrap();
                child.wait().unwrap();
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        longest = longest.mul_f64(1.05).min(Duration::from_secs(60));
    }
    panic!("no run finished");
}

/// A database for one scenario, with its own source and target tables.
struct Load {
    url: String,
    source: String,
    target: String,
    /// Unique, so that nothing an earlier scenario kept applies to this one.
    job: String,
    file: String,
}

/// The databases to run against: SQLite (`None`) and the servers configured.
fn servers() -> Vec<Option<String>> {
    let configured = ["HOPPIN_TEST_POSTGRES_URL", "HOPPIN_TEST_MYSQL_URL"]
        .iter()
        .filter_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
    std::iter::once(None).chain(configured.map(Some)).collect()
}

fn setup(d: &Path, server: Option<&str>, job: &str, extra: &str) -> Load {
    let _ = std::fs::remove_dir_all(d);
    std::fs::create_dir_all(d).unwrap();
    let url = match server {
        Some(url) => url.to_string(),
        None => format!("sqlite://{}?mode=rwc", d.join("db.sqlite").display()),
    };
    let (source, target) = (format!("src_{job}"), format!("out_{job}"));
    let mut statements = Vec::new();
    for table in [&source, &target] {
        statements.push(format!("DROP TABLE IF EXISTS {table}"));
        statements.push(format!(
            "CREATE TABLE {table} (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL)"
        ));
    }
    // Three rows to a stamp, so that batches end inside a group of ties.
    let rows: Vec<String> = (0..60).map(|i| format!("({i}, {})", i / 3)).collect();
    statements.push(format!("INSERT INTO {source} VALUES {}", rows.join(", ")));
    sql(&url, &statements);
    let file = d.join("load.toml");
    std::fs::write(
        &file,
        format!(
            "name = \"{job}\"\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
             table = \"{source}\"\nincremental = \"stamp\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"{target}\"\n\
             {extra}[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
    .unwrap();
    Load {
        url,
        source,
        target,
        job: job.to_string(),
        file: file.to_str().unwrap().to_string(),
    }
}

fn scenarios() -> u64 {
    std::env::var("HOPPIN_KILL_SCENARIOS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3)
}

fn check(load: &Load, seed: u64, killed: u32) {
    let query = |t: &str| format!("SELECT id, stamp FROM {t} ORDER BY id");
    assert_eq!(
        export(&load.url, &query(&load.target)),
        export(&load.url, &query(&load.source)),
        "seed {seed} after {killed} kills of {}",
        load.job
    );
    sql(
        &load.url,
        &[&load.source, &load.target].map(|t| format!("DROP TABLE {t}")),
    );
}

/// Runs every scenario against every database.
fn scenarios_of(kind: &str, extra: &str, args: impl Fn(&Load) -> Vec<String>) {
    let d = std::env::temp_dir().join(format!("hoppin-kill-{kind}-{}", std::process::id()));
    for (n, server) in servers().iter().enumerate() {
        let mut total = 0;
        for seed in 0..scenarios() {
            let job = format!("kill_{kind}_{}_{n}_{seed}", std::process::id());
            let load = setup(&d, server.as_deref(), &job, extra);
            let args = args(&load);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let killed = run_through_kills(&args, seed);
            check(&load, seed, killed);
            total += killed;
        }
        // Without a kill the test would show nothing.
        assert!(total > 0, "no run was killed (database {n})");
        println!("database {n}: {total} runs killed");
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn atomic_incremental_writes_each_row_once_however_often_it_is_killed() {
    scenarios_of("atomic", "", |load| {
        [
            "run",
            "--atomic-incremental",
            &load.job,
            "--batch-size",
            "4",
            &load.file,
        ]
        .map(str::to_string)
        .to_vec()
    });
}

#[test]
fn an_upsert_with_a_checkpoint_ends_complete_however_often_it_is_killed() {
    scenarios_of("upsert", "mode = \"upsert\"\nkeys = [\"id\"]\n", |load| {
        ["run", &load.file].map(str::to_string).to_vec()
    });
}
