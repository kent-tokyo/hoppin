//! File inputs that read `file = "https://..."` from a small local HTTP server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .env("API_TOKEN", "t0ken")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-web-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A request: target (path and query), headers (lower-case names), body.
type Request = (String, Vec<(String, String)>, String);
/// A response: status, extra headers, body.
type Response = (u16, Vec<(&'static str, String)>, String);

/// Serves on 127.0.0.1 until the test ends; returns the base URL and the
/// requests seen.
fn serve(
    answer: impl Fn(&Request, usize) -> Response + Send + 'static,
) -> (String, Arc<Mutex<Vec<Request>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let base2 = base.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let mut headers = Vec::new();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim().to_string();
                if k == "content-length" {
                    len = v.parse().unwrap();
                }
                headers.push((k, v));
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let req = (target, headers, String::from_utf8(body).unwrap());
            let n = {
                let mut l = log.lock().unwrap();
                l.push(req.clone());
                l.len()
            };
            let (status, extra, body) = answer(&req, n);
            let mut out = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in extra {
                out.push_str(&format!("{k}: {}\r\n", v.replace("{base}", &base2)));
            }
            out.push_str("\r\n");
            out.push_str(&body);
            let _ = stream.write_all(out.as_bytes());
        }
    });
    (base, seen)
}

fn header<'a>(r: &'a Request, k: &str) -> Option<&'a str> {
    r.1.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
}

#[test]
fn csv_and_xml_from_web_addresses() {
    let (base, seen) = serve(|req, n| {
        if req.0.starts_with("/busy") && n == 1 {
            return (503, vec![("Retry-After", "0".into())], "busy".into());
        }
        if header(req, "authorization") != Some("Bearer t0ken") {
            return (401, vec![], "no token".into());
        }
        if req.0.starts_with("/busy") || req.0.starts_with("/export/sales.csv") {
            (200, vec![], "id,名前\n1,東京\n2,서울\n".into())
        } else {
            (
                200,
                vec![],
                "<orders><order id=\"3\"><name>上海</name></order></orders>".into(),
            )
        }
    });
    let dir = temp("csv-xml");
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = "sales"
type = "csv-input"
file = "{base}/busy?key=secret"
headers = {{ Authorization = "Bearer ${{API_TOKEN}}" }}
[[steps]]
name = "orders"
type = "xml-input"
file = "{base}/orders.xml?key=secret"
headers = {{ Authorization = "Bearer ${{API_TOKEN}}" }}
loop = "/orders/order"
fields = {{ id = "@id", "名前" = "name" }}
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "sales"
to = "out"
[[hops]]
from = "orders"
to = "out"
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        !out.contains("secret") && !err.contains("secret") && !err.contains("t0ken"),
        "{out}{err}"
    );
    // Two inputs into one output: their rows may interleave in any order.
    let text = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    lines[1..].sort_unstable();
    assert_eq!(lines, ["id,名前", "1,東京", "2,서울", "3,上海"], "{text}");
    assert_eq!(seen.lock().unwrap().len(), 3, "one retry");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn friendly_errors() {
    let (base, _) = serve(|_, _| (404, vec![], "not here".into()));
    let dir = temp("errors");
    for (name, steps, want) in [
        (
            "missing",
            format!("type = \"csv-input\"\nfile = \"{base}/gone.csv?key=secret\"\n"),
            "answered HTTP 404 (check the URL)",
        ),
        (
            "local-headers",
            "type = \"csv-input\"\nfile = \"a.csv\"\nheaders = { X = \"1\" }\n".to_string(),
            "`headers` are sent only when `file` is a web address",
        ),
    ] {
        let def = dir.join(format!("{name}.hoppin.toml"));
        std::fs::write(
            &def,
            format!(
                "[[steps]]\nname = \"in\"\n{steps}[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
        assert_ne!(code, Some(0), "{name}");
        assert!(err.contains(want), "{name}: {out}{err}");
        assert!(!err.contains("secret"), "{name}: {err}");
    }
    let def = dir.join("write.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"{base}/up.csv\"\n"
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_ne!(code, Some(0));
    assert!(
        err.contains("writing to a web address is not supported"),
        "{out}{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
