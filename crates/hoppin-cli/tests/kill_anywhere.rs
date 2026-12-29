//! Loads killed at arbitrary moments and started again, until one finishes:
//! no row is lost, and none is written twice. The fault-injection tests stop
//! a run at chosen points; this one stops it wherever it happens to be.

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

fn setup(d: &Path, extra: &str) -> (String, String) {
    let _ = std::fs::remove_dir_all(d);
    std::fs::create_dir_all(d).unwrap();
    let url = format!("sqlite://{}?mode=rwc", d.join("db.sqlite").display());
    let mut statements = vec![
        "CREATE TABLE src (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL)".to_string(),
        "CREATE TABLE out (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL)".to_string(),
    ];
    // Three rows to a stamp, so that batches end inside a group of ties.
    let rows: Vec<String> = (0..60).map(|i| format!("({i}, {})", i / 3)).collect();
    statements.push(format!("INSERT INTO src VALUES {}", rows.join(", ")));
    sql(&url, &statements);
    let file = d.join("load.toml");
    std::fs::write(
        &file,
        format!(
            "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
             table = \"src\"\nincremental = \"stamp\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"out\"\n\
             {extra}[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
    .unwrap();
    (url, file.to_str().unwrap().to_string())
}

fn scenarios() -> u64 {
    std::env::var("HOPPIN_KILL_SCENARIOS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3)
}

fn check(url: &str, seed: u64, killed: u32) {
    let query = |t: &str| format!("SELECT id, stamp FROM {t} ORDER BY id");
    assert_eq!(
        export(url, &query("out")),
        export(url, &query("src")),
        "seed {seed} after {killed} kills"
    );
}

#[test]
fn atomic_incremental_writes_each_row_once_however_often_it_is_killed() {
    let d = std::env::temp_dir().join(format!("hoppin-kill-atomic-{}", std::process::id()));
    let mut total = 0;
    for seed in 0..scenarios() {
        let (url, file) = setup(&d, "");
        let args = [
            "run",
            "--atomic-incremental",
            "job",
            "--batch-size",
            "4",
            &file,
        ];
        let killed = run_through_kills(&args, seed);
        check(&url, seed, killed);
        total += killed;
    }
    // Without a kill the test would show nothing.
    assert!(total > 0, "no run was killed");
    println!("{total} runs killed");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_upsert_with_a_checkpoint_ends_complete_however_often_it_is_killed() {
    let d = std::env::temp_dir().join(format!("hoppin-kill-upsert-{}", std::process::id()));
    let mut total = 0;
    for seed in 0..scenarios() {
        let (url, file) = setup(&d, "mode = \"upsert\"\nkeys = [\"id\"]\n");
        let killed = run_through_kills(&["run", &file], seed);
        check(&url, seed, killed);
        total += killed;
    }
    // Without a kill the test would show nothing.
    assert!(total > 0, "no run was killed");
    println!("{total} runs killed");
    std::fs::remove_dir_all(d).unwrap();
}
