//! `hoppin mcp` over standard input / output, as an AI client starts it.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/cjk")
        .join(name)
        .canonicalize()
        .unwrap()
}

#[test]
fn inspect_over_stdio() {
    let root = fixture("ja.csv").parent().unwrap().to_path_buf();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["mcp", "--root"])
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |msg: Value| -> Option<Value> {
        writeln!(stdin, "{msg}").unwrap();
        msg.get("id")?;
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        Some(serde_json::from_str(&line).unwrap())
    };
    let init = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test", "version": "0"}}}))
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let list = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| t["name"] != "replace_execute"));

    let r = ask(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "inspect", "arguments": {"files": ["ja.csv"]}}}))
    .unwrap();
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    let report: Value = serde_json::from_str(text).unwrap();
    assert!(report.is_array(), "{text}");

    // Outside --root.
    let r = ask(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {"name": "inspect", "arguments": {"files": ["/etc/hostname"]}}}))
    .unwrap();
    assert_eq!(r["result"]["isError"], true);

    // convert refuses to overwrite.
    let r = ask(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {"name": "convert", "arguments": {"input": "ja.csv", "output": "ko.csv"}}}))
    .unwrap();
    assert_eq!(r["result"]["isError"], true);
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("exists")
    );

    let r = ask(json!({"jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"pipeline_steps","arguments":{}}}))
    .unwrap();
    assert!(
        r["result"]["structuredContent"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step["type"] == "csv-input"
                && step["keys"].as_array().unwrap().contains(&json!("file")))
    );
    let r = ask(json!({"jsonrpc":"2.0","id":7,"method":"tools/call",
    "params":{"name":"pipeline_validate","arguments":{"pipeline":{"steps":[
        {"type":"csv-input","name":"明細","fields":[{"key":"file","value":"["}]}
    ]}}}}))
    .unwrap();
    assert_eq!(r["result"]["isError"], true);
    let problem = &r["result"]["structuredContent"]["diagnostics"][0]["problem"];
    assert_eq!(
        (problem["step"].as_str(), problem["key"].as_str()),
        (Some("明細"), Some("file"))
    );

    let source = r#"
format = 1
[[steps]]
name = "入力"
type = "data-grid"
columns = ["amount"]
rows = [["-1"], ["4"]]

[[steps]]
name = "検査"
type = "validate"
rules = [{ column = "amount", type = "decimal", min = "0" }]
"#;
    let r = ask(json!({"jsonrpc":"2.0","id":8,"method":"tools/call",
        "params":{"name":"pipeline_validate","arguments":{"source":source,"step":"検査"}}}))
    .unwrap();
    let check = &r["result"]["structuredContent"];
    assert_eq!(check["valid"], true, "{r}");
    assert_eq!(check["diagnostics"][0]["step"], "検査");
    assert_eq!(check["diagnostics"][0]["rejected_rows"], 1);

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn preview_over_stdio_leaves_destinations_untouched() {
    let dir = std::env::temp_dir().join(format!("hoppin-mcp-preview-{}", std::process::id()));
    let root = dir.join("project");
    std::fs::create_dir_all(&root).unwrap();
    let mut csv = String::from("品名,数量\n");
    for _ in 0..102 {
        csv.push_str("りんご,12\n");
    }
    csv.push_str("みかん,3\n");
    std::fs::write(root.join("sales.csv"), &csv).unwrap();
    std::fs::write(dir.join("outside.csv"), &csv).unwrap();
    std::fs::write(root.join("large.csv"), "keep this file\n").unwrap();
    std::fs::write(
        root.join("sales.hoppin.toml"),
        r#"
format = 1

[parameters]
INPUT = "sales.csv"

[[steps]]
name = "明細"
type = "csv-input"
file = "${INPUT}"

[[steps]]
name = "分類"
type = "filter"
condition = "数量 >= 10"

[[steps]]
name = "大口"
type = "csv-output"
file = "large.csv"

[[steps]]
name = "小口"
type = "csv-output"
file = "small.csv"

[[hops]]
from = "明細"
to = "分類"

[[hops]]
from = "分類"
to = "大口"

[[hops]]
from = "分類"
to = "小口"
when = "false"
"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .arg("mcp")
        .arg("--root")
        .arg(&root)
        .env("INPUT", "ambient.csv")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id, step, params| {
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"pipeline_preview","arguments":{
            "definition":"sales.hoppin.toml","step":step,"params":params
        }}});
        writeln!(stdin, "{request}").unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        let result = &reply["result"];
        let preview: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        (result["isError"].as_bool().unwrap(), preview)
    };

    let (is_error, preview) = ask(1, "分類", Value::Null);
    assert!(!is_error, "{preview}");
    let routes = preview["routes"].as_array().unwrap();
    assert_eq!(routes[0]["to"], "大口");
    assert_eq!(routes[0]["columns"][1]["name"], "数量");
    assert_ne!(routes[0]["columns"][1]["type"], Value::Null);
    assert_eq!(routes[0]["total"], 102);
    assert_eq!(routes[0]["rows"].as_array().unwrap().len(), 100);
    assert_eq!(routes[0]["rows"][0], json!(["りんご", "12"]));
    assert_eq!(routes[1]["when"], "false");
    assert_eq!(routes[1]["rows"], json!([["みかん", "3"]]));

    let (is_error, preview) = ask(2, "大口", Value::Null);
    assert!(!is_error, "{preview}");
    assert_eq!(preview["routes"][0]["total"], 102);
    assert_eq!(
        std::fs::read_to_string(root.join("large.csv")).unwrap(),
        "keep this file\n"
    );
    assert!(!root.join("small.csv").exists());

    let (is_error, preview) = ask(3, "分類", json!({"INPUT": "../outside.csv"}));
    assert!(is_error, "{preview}");
    assert_eq!(preview["problem"]["step"], "明細");
    assert!(
        preview["problem"]["message"]
            .as_str()
            .unwrap()
            .contains("outside the allowed folders")
    );
    let (is_error, preview) = ask(
        4,
        "分類",
        json!({"INPUT": "https://example.invalid/sales.csv"}),
    );
    assert!(is_error, "{preview}");
    assert!(
        preview["problem"]["message"]
            .as_str()
            .unwrap()
            .contains("local input files")
    );

    drop(stdin);
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(dir).unwrap();
}
