//! A reviewed load over MCP: prepare, approve in a terminal, execute once,
//! read the result. SQLite stands in for the warehouse.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Server {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    id: u64,
}

impl Server {
    fn start(data: &Path, review: &Path, url: &str, allow_execute: bool) -> Server {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hoppin"));
        cmd.args(["mcp", "--root"])
            .arg(data)
            .arg("--review-dir")
            .arg(review);
        if allow_execute {
            cmd.arg("--allow-execute");
        }
        let mut child = cmd
            .env("HOPPIN_DB_URL", url)
            .current_dir(data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            stdin,
            out,
            id: 0,
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> (bool, Value) {
        self.id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
            "params": {"name": tool, "arguments": args}});
        writeln!(self.stdin, "{msg}").unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap();
        let result = &r["result"];
        let failed = result["isError"].as_bool().unwrap_or(true);
        let value = match &result["structuredContent"] {
            Value::Null => r.clone(),
            v => v.clone(),
        };
        (failed, value)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs `hoppin mcp review` on a pseudo-terminal and types `reply`.
fn review(review_dir: &Path, id: &str, reply: &str) -> String {
    let command = format!(
        "'{}' mcp review '{}' {id}",
        env!("CARGO_BIN_EXE_hoppin"),
        review_dir.display()
    );
    let mut child = Command::new("script")
        .args(["-qec", &command, "/dev/null"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{reply}").unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn folders(tag: &str) -> (PathBuf, PathBuf, String) {
    let d = std::env::temp_dir().join(format!("hoppin-mcpload-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let data = d.join("data");
    let reviews = d.join("reviews");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&reviews).unwrap();
    std::fs::set_permissions(&reviews, std::fs::Permissions::from_mode(0o700)).unwrap();
    let data = data.canonicalize().unwrap();
    let db = d.join("t.db");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut db = hoppin_db::Db::connect(&format!("sqlite://{}?mode=rwc", db.display()))
            .await
            .unwrap();
        db.execute("CREATE TABLE sales (month TEXT, amount INTEGER)")
            .await
            .unwrap();
    });
    std::fs::write(data.join("a.csv"), "month,amount\n202611,5\n202611,7\n").unwrap();
    (data, reviews, format!("sqlite:{}", db.display()))
}

fn prepare_args() -> Value {
    json!({"kind": "database", "arguments": {"files": ["a.csv"], "table": "sales",
        "columns": ["month", "amount"], "mode": "append"}})
}

#[test]
fn approve_execute_and_read_the_result() {
    let (data, reviews, url) = folders("ok");
    let mut server = Server::start(&data, &reviews, &url, true);
    let (failed, plan) = server.call("load_prepare", prepare_args());
    assert!(!failed, "{plan}");
    let id = plan["plan_id"].as_str().unwrap().to_owned();

    // Not approved yet.
    let (failed, r) = server.call("load_execute", json!({"plan_id": id}));
    assert!(failed, "{r}");
    let text = review(&reviews, &id, "nope");
    assert!(text.contains("cancelled"), "{text}");
    let text = review(&reviews, &id, &id);
    assert!(text.contains(&format!("Approved {id}")), "{text}");

    let (failed, r) = server.call("load_execute", json!({"plan_id": id}));
    assert!(!failed, "{r}");
    let mut status = Value::Null;
    for _ in 0..200 {
        status = server.call("load_run_status", json!({"run_id": id})).1;
        if status["status"] != "running" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(status["rows_loaded"], 2, "{status}");
    // An approval is used once.
    let (failed, r) = server.call("load_execute", json!({"plan_id": id}));
    assert!(failed, "{r}");
    let (failed, history) = server.call("load_run_history", json!({}));
    assert!(!failed && history.to_string().contains(&id), "{history}");
}

#[test]
fn refusals() {
    let (data, reviews, url) = folders("no");
    let mut server = Server::start(&data, &reviews, &url, true);
    for (tool, args) in [
        ("load_prepare", json!({"kind": "x", "arguments": {}})),
        ("load_prepare", json!({"kind": "database", "arguments": 1})),
        ("load_execute", json!({"plan_id": "../x"})),
        ("load_execute", json!({"plan_id": "load-0000000000000000"})),
        ("load_run_status", json!({"run_id": "nope"})),
    ] {
        let (failed, r) = server.call(tool, args.clone());
        assert!(failed, "{tool} {args}: {r}");
    }

    // A file changed after approval stops the worker before it loads.
    let (failed, plan) = server.call("load_prepare", prepare_args());
    assert!(!failed, "{plan}");
    let id = plan["plan_id"].as_str().unwrap().to_owned();
    review(&reviews, &id, &id);
    std::fs::write(data.join("a.csv"), "month,amount\n202611,9\n").unwrap();
    let (_, r) = server.call("load_execute", json!({"plan_id": id}));
    let mut status = r;
    for _ in 0..200 {
        status = server.call("load_run_status", json!({"run_id": id})).1;
        if status["status"] != "running" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(status["status"], "failed", "{status}");
}
