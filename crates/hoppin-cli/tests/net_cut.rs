//! Loads whose connection to the database is cut part way: the run fails,
//! nothing of it stays, and running it again loads every row once.
//!
//! It needs a server: `HOPPIN_TEST_{POSTGRES,MYSQL,SQLSERVER,ORACLE}_URL`
//! (the Databases workflow sets them). Without one it does nothing. The
//! `db-query` transaction is PostgreSQL's and MySQL's only here.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

mod common;
use common::hoppin;

fn sql(url: &str, statement: &str) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            db.execute(statement).await.unwrap();
        });
}

fn count(url: &str, table: &str) -> String {
    let query = format!("SELECT COUNT(*) AS n FROM {table}");
    let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", &query]);
    assert_eq!(code, Some(0), "{out}{err}");
    out.lines().nth(1).unwrap_or_default().to_string()
}

struct Proxy {
    /// The URL to use instead of the server's.
    url: String,
    /// Bytes the clients sent.
    sent: Arc<AtomicUsize>,
    /// Set to pass everything on again.
    mended: Arc<AtomicBool>,
}

/// Passes bytes on until the client has sent `limit` of them, then closes
/// every connection, and every later one until mended.
fn cut_after(url: &str, limit: usize) -> Proxy {
    let at = url.find('@').expect("a URL with a user") + 1;
    let end = url[at..].find(['/', '?']).map_or(url.len(), |i| at + i);
    let mut server = url[at..end].to_string();
    if !server.contains(':') {
        let port = if url.starts_with("postgres") {
            5432
        } else {
            3306
        };
        server = format!("{server}:{port}");
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = listener.local_addr().unwrap();
    let sent = Arc::new(AtomicUsize::new(0));
    let mended = Arc::new(AtomicBool::new(false));
    let (total, whole) = (sent.clone(), mended.clone());
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            if total.load(Ordering::SeqCst) >= limit && !whole.load(Ordering::SeqCst) {
                continue; // dropped: the network stays down
            }
            let upstream = TcpStream::connect(&server).unwrap();
            let (mut from, mut to) = (upstream.try_clone().unwrap(), client.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(Shutdown::Both);
            });
            let (mut from, mut to, total, whole) = (client, upstream, total.clone(), whole.clone());
            std::thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(n @ 1..) = from.read(&mut buffer) {
                    let cut = total.fetch_add(n, Ordering::SeqCst) + n >= limit
                        && !whole.load(Ordering::SeqCst);
                    if cut || to.write_all(&buffer[..n]).is_err() {
                        break;
                    }
                }
                let _ = from.shutdown(Shutdown::Both);
                let _ = to.shutdown(Shutdown::Both);
            });
        }
    });
    Proxy {
        url: format!("{}{here}{}", &url[..at], &url[end..]),
        sent,
        mended,
    }
}

const TRANSACTIONS: [&str; 2] = ["POSTGRES", "MYSQL"];
const LOADS: [&str; 4] = ["POSTGRES", "MYSQL", "SQLSERVER", "ORACLE"];

fn servers(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter_map(|name| std::env::var(format!("HOPPIN_TEST_{name}_URL")).ok())
        .filter(|url| !url.is_empty())
        .collect()
}

/// Loads `rows` rows with the step `write`, cut after `limit` bytes.
fn check(
    names: &[&str],
    kind: &str,
    rows: usize,
    limit: usize,
    write: impl Fn(&str, &str) -> String,
) {
    let dir = tempfile::tempdir().unwrap();
    let data: String = (0..rows).map(|i| format!("{i},名前{i}\n")).collect();
    std::fs::write(dir.path().join("in.csv"), format!("id,name\n{data}")).unwrap();
    for (n, url) in servers(names).iter().enumerate() {
        let mut table = format!("cut_{kind}_{}_{n}", std::process::id());
        // Oracle keeps unquoted names in upper case.
        if url.starts_with("oracle") {
            table.make_ascii_uppercase();
        }
        let text = if url.starts_with("sqlserver") {
            "NVARCHAR(100)"
        } else {
            "VARCHAR(100)"
        };
        sql(url, &format!("DROP TABLE IF EXISTS {table}"));
        sql(
            url,
            &format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, name {text})"),
        );
        let file = dir.path().join("load.toml");
        let load = |target: &str| {
            std::fs::write(
                &file,
                format!(
                    "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                     [[steps]]\nname = \"out\"\n{}",
                    write(target, &table)
                ),
            )
            .unwrap();
            hoppin(&["run", file.to_str().unwrap()])
        };
        let proxy = cut_after(url, limit);
        let (code, out, err) = load(&proxy.url);
        assert_ne!(code, Some(0), "{out}{err}");
        assert!(
            proxy.sent.load(Ordering::SeqCst) >= limit,
            "not cut: {out}{err}"
        );
        assert_eq!(count(url, &table), "0", "after the cut: {err}");
        let (code, out, err) = load(url);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(count(url, &table), rows.to_string());
        sql(url, &format!("DROP TABLE {table}"));
    }
}

#[test]
fn a_cut_db_output_leaves_no_row() {
    check(&LOADS, "output", 200_000, 1_000_000, |url, table| {
        format!("type = \"db-output\"\nurl = '{url}'\ntable = \"{table}\"\n")
    });
}

#[test]
fn a_cut_db_query_transaction_leaves_no_row() {
    check(&TRANSACTIONS, "query", 3_000, 100_000, |url, table| {
        format!(
            "type = \"db-query\"\nurl = '{url}'\nexecute = true\ntransaction = true\n\
             params = [\"id\", \"name\"]\nquery = \"INSERT INTO {table} VALUES (?, ?)\"\n"
        )
    });
}

/// Failures one after another on a recoverable run: the connection is cut
/// while it writes, stays down for the first resume, and the next resumes are
/// killed. Every row arrives once.
#[test]
fn a_recoverable_run_survives_a_cut_and_kills() {
    const ROWS: usize = 200_000;
    let dir = tempfile::tempdir().unwrap();
    let data: String = (0..ROWS).map(|i| format!("{i},名前{i}\n")).collect();
    std::fs::write(dir.path().join("in.csv"), format!("id,name\n{data}")).unwrap();
    for (n, url) in servers(&TRANSACTIONS).iter().enumerate() {
        let table = format!("cut_resume_{}_{n}", std::process::id());
        sql(url, &format!("DROP TABLE IF EXISTS {table}"));
        sql(
            url,
            &format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, name VARCHAR(100))"),
        );
        let proxy = cut_after(url, 1_000_000);
        let file = dir.path().join("load.toml");
        std::fs::write(
            &file,
            format!(
                "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{}'\n\
                 table = \"{table}\"\n",
                proxy.url
            ),
        )
        .unwrap();
        let saved = dir.path().join(format!("saved{n}"));
        let saved = saved.to_str().unwrap();
        let file = file.to_str().unwrap();
        let connection = format!("out={}", proxy.url);
        let resume = ["run", "--resume", saved, "--connection", &connection];

        let (code, out, err) = hoppin(&["run", "--recoverable", saved, file]);
        assert_ne!(code, Some(0), "{out}{err}");
        assert!(
            proxy.sent.load(Ordering::SeqCst) >= 1_000_000,
            "not cut: {out}{err}"
        );
        let (code, out, err) = hoppin(&resume);
        assert_ne!(code, Some(0), "{out}{err}");
        assert_eq!(count(url, &table), "0", "after the cut: {err}");

        proxy.mended.store(true, Ordering::SeqCst);
        for wait in [20, 100, 400] {
            let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
                .args(resume)
                // A killed process must not leave half a coverage profile.
                .env("LLVM_PROFILE_FILE", "/dev/null")
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(wait));
            let _ = child.kill();
            child.wait().unwrap();
        }
        for _ in 0..2 {
            let (code, out, err) = hoppin(&resume);
            assert_eq!(code, Some(0), "{out}{err}");
            assert_eq!(count(url, &table), ROWS.to_string());
        }
        sql(url, &format!("DROP TABLE {table}"));
    }
}
