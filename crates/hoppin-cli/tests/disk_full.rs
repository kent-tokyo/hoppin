//! Runs that run out of room for a file: the run fails, what was there
//! before stays, no temporary file is left, and the same run works once there
//! is room. A limit on the size of a file (`ulimit -f`, `SIGXFSZ` ignored)
//! makes the write fail as a full disk does.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

mod common;
use common::hoppin;
#[allow(dead_code)]
#[path = "common/rows.rs"]
mod rows;
use rows::assert_loaded;

/// `hoppin` with its files held to `kib` KiB, or not at all. Through bash,
/// whose unit is 1024 bytes everywhere; that of `sh` differs between systems.
fn command(dir: &Path, kib: Option<u32>, args: &[&str]) -> Command {
    let limit = kib.map_or_else(String::new, |n| format!("trap '' XFSZ; ulimit -f {n}; "));
    let mut command = Command::new("bash");
    command
        .arg("-c")
        .arg(format!("{limit}exec \"$0\" \"$@\""))
        .arg(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .current_dir(dir)
        .env("TMPDIR", dir.join("tmp"));
    // Under cargo llvm-cov, a profile cut short by the limit stops the whole
    // report.
    if kib.is_some() {
        command.env("LLVM_PROFILE_FILE", "/dev/null");
    }
    command
}

fn run(dir: &Path, kib: Option<u32>, args: &[&str]) -> (Option<i32>, String) {
    let out = command(dir, kib, args).output().unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.code(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

/// Every file under `dir`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut left = vec![dir.to_path_buf()];
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap();
                found.push(name.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

const ROWS: usize = 100_000;

/// A folder with the input and a pipeline that reads it, then does `steps`.
fn folder(steps: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("tmp")).unwrap();
    let rows: String = (0..ROWS)
        .map(|i| format!("{i},名前{},{}\n", i % 977, i % 1000))
        .collect();
    std::fs::write(dir.path().join("in.csv"), format!("id,name,amount\n{rows}")).unwrap();
    let pipeline = format!(
        "format = 1\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n{steps}"
    );
    std::fs::write(dir.path().join("p.toml"), pipeline).unwrap();
    dir
}

#[test]
fn a_full_disk_leaves_the_old_output() {
    for (kind, file) in [
        ("csv-output", "out.csv"),
        ("json-output", "out.json"),
        ("excel-output", "out.xlsx"),
        ("parquet-output", "out.parquet"),
    ] {
        let dir = folder(&format!(
            "[[steps]]\nname = \"out\"\ntype = \"{kind}\"\nfile = \"{file}\"\n"
        ));
        std::fs::write(dir.path().join(file), "old").unwrap();
        let before = files(dir.path());
        let (code, text) = run(dir.path(), Some(256), &["run", "p.toml"]);
        assert_eq!(code, Some(1), "{kind}: {text}");
        assert_eq!(files(dir.path()), before, "{kind}: {text}");
        let left = std::fs::read(dir.path().join(file)).unwrap();
        assert_eq!(left, b"old", "{kind}");
        let (code, text) = run(dir.path(), None, &["run", "p.toml"]);
        assert_eq!(code, Some(0), "{kind}: {text}");
    }
}

#[test]
fn a_full_disk_while_sorting_leaves_nothing() {
    let dir = folder(
        "[[steps]]\nname = \"order\"\ntype = \"sort\"\ncolumns = [\"name\"]\nmemory = \"1MB\"\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    );
    let before = files(dir.path());
    let (code, text) = run(dir.path(), Some(256), &["run", "p.toml"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("hoppin-sort"), "{text}");
    assert_eq!(files(dir.path()), before, "{text}");
}

/// The table `t` of `out.db` beside `padding` bytes, so that the database
/// reaches a size limit long before the other files of a run do.
fn database(dir: &Path, padding: usize) -> String {
    let url = format!("sqlite://{}", dir.join("out.db").display());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(&format!("{url}?mode=rwc"))
                .await
                .unwrap();
            for sql in [
                "CREATE TABLE t (id INTEGER, name TEXT, amount INTEGER)".to_string(),
                "CREATE TABLE padding (b BLOB)".to_string(),
                format!("INSERT INTO padding VALUES (zeroblob({padding}))"),
            ] {
                db.execute(&sql).await.unwrap();
            }
        });
    url
}

fn count(url: &str) -> String {
    let query = "SELECT COUNT(*) AS n FROM t";
    let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", query]);
    assert_eq!(code, Some(0), "{out}{err}");
    out.lines().nth(1).unwrap_or_default().to_string()
}

const APPEND: &str = "[[steps]]\nname = \"out\"\ntype = \"db-output\"\n\
                      url = \"${DB}\"\ntable = \"t\"\n";

/// 20 MB of padding, and room for 1 MB more.
const PADDING: usize = 20_000_000;
const LIMIT: u32 = 20_500;

#[test]
fn a_full_disk_loads_no_row_of_a_database_output() {
    let dir = folder(APPEND);
    let url = database(dir.path(), PADDING);
    let param = format!("DB={url}");
    let args = ["run", "--param", &param, "p.toml"];
    let (code, text) = run(dir.path(), Some(LIMIT), &args);
    assert_eq!(code, Some(1), "{text}");
    assert!(!text.contains("ROLLBACK failed"), "{text}");
    assert_eq!(count(&url), "0", "{text}");
    let data = std::fs::read_to_string(dir.path().join("in.csv")).unwrap();
    let (code, text) = run(dir.path(), None, &args);
    assert_eq!(code, Some(0), "{text}");
    assert_loaded(&url, "t", &data);
}

/// Failures one after another: the disk is full while the run writes, full
/// again while it resumes, and the resume is killed several times. The rows
/// arrive once.
#[test]
fn a_recoverable_run_survives_a_full_disk_and_kills() {
    let dir = folder(APPEND);
    let url = database(dir.path(), PADDING);
    let param = format!("DB={url}");
    let start = ["run", "--param", &param, "--recoverable", "saved", "p.toml"];
    let (code, text) = run(dir.path(), Some(LIMIT), &start);
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(count(&url), "0", "{text}");

    // The captured rows are enough: the input is not read again.
    let data = std::fs::read_to_string(dir.path().join("in.csv")).unwrap();
    std::fs::remove_file(dir.path().join("in.csv")).unwrap();
    let connection = format!("out={url}");
    let resume = ["run", "--resume", "saved", "--connection", &connection];
    let (code, text) = run(dir.path(), Some(LIMIT), &resume);
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(count(&url), "0", "{text}");
    for wait in [5, 20, 60, 150] {
        let mut child = command(dir.path(), None, &resume)
            // Nor may a killed process leave half a profile.
            .env("LLVM_PROFILE_FILE", "/dev/null")
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(wait));
        let _ = child.kill();
        child.wait().unwrap();
        let rows = count(&url);
        assert!(rows == "0" || rows == ROWS.to_string(), "{rows} rows");
    }
    for _ in 0..2 {
        let (code, text) = run(dir.path(), None, &resume);
        assert_eq!(code, Some(0), "{text}");
        assert_eq!(count(&url), ROWS.to_string(), "{text}");
    }
    assert_loaded(&url, "t", &data);
}

/// A run that stopped before its rows were saved says so.
#[test]
fn a_full_disk_while_capturing_names_what_to_do() {
    let dir = folder(APPEND);
    let url = database(dir.path(), 0);
    let param = format!("DB={url}");
    let start = ["run", "--param", &param, "--recoverable", "saved", "p.toml"];
    let (code, text) = run(dir.path(), Some(256), &start);
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(count(&url), "0", "{text}");
    let connection = format!("out={url}");
    let resume = ["run", "--resume", "saved", "--connection", &connection];
    let (code, text) = run(dir.path(), None, &resume);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("nothing was written"), "{text}");
}
