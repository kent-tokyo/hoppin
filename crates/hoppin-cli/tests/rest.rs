//! `rest-input` against a small local HTTP server.

mod common;

use common::hoppin_with_token as hoppin;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-rest-{name}-{}", std::process::id()));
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
fn cursor_pages_with_retry_and_token() {
    let (base, seen) = serve(|req, n| {
        if n == 1 {
            return (429, vec![("Retry-After", "0".into())], "slow down".into());
        }
        if header(req, "authorization") != Some("Bearer t0ken") {
            return (401, vec![], "{\"error\":\"no token\"}".into());
        }
        if req.0.contains("cursor=c2") {
            (
                200,
                vec![],
                r#"{"data":{"items":[{"id":3,"名前":"上海","金額":"30.50"}]},"meta":{"next":null}}"#
                    .into(),
            )
        } else {
            (
                200,
                vec![],
                r#"{"data":{"items":[{"id":1,"名前":"東京","金額":"10.00"},{"id":2,"名前":"서울","金額":"20.25"}]},"meta":{"next":"c2"}}"#
                    .into(),
            )
        }
    });
    let dir = temp("cursor");
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = "api"
type = "rest-input"
url = "{base}/v1/orders?key=secret"
headers = {{ Authorization = "Bearer ${{API_TOKEN}}" }}
path = "data.items"
next = "meta.next"
cursor-param = "cursor"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        !out.contains("secret") && !err.contains("secret"),
        "{out}{err}"
    );
    let text = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert_eq!(
        text,
        "id,名前,金額\n1,東京,10.00\n2,서울,20.25\n3,上海,30.50\n"
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2].0, "/v1/orders?key=secret&cursor=c2");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn link_header_and_page_numbers() {
    let (base, _) = serve(|req, _| {
        if req.0.starts_with("/link") {
            if req.0.contains("page=2") {
                (200, vec![], r#"[{"a":2}]"#.into())
            } else {
                (
                    200,
                    vec![(
                        "Link",
                        "<{base}/link?page=2>; rel=\"next\", <{base}/link?page=2>; rel=\"last\""
                            .into(),
                    )],
                    r#"[{"a":1}]"#.into(),
                )
            }
        } else {
            let page: u32 = req.0.rsplit('=').next().unwrap().parse().unwrap();
            let body = if page <= 2 {
                format!(r#"{{"rows":[{{"p":{page}}}]}}"#)
            } else {
                r#"{"rows":[]}"#.into()
            };
            (200, vec![], body)
        }
    });
    let dir = temp("pages");
    for (name, steps) in [
        (
            "a",
            format!("type = \"rest-input\"\nurl = \"{base}/link\"\n"),
        ),
        (
            "b",
            format!(
                "type = \"rest-input\"\nurl = \"{base}/numbers\"\npath = \"rows\"\npage-param = \"page\"\npage-start = 0\n"
            ),
        ),
    ] {
        let def = dir.join(format!("{name}.hoppin.toml"));
        std::fs::write(
            &def,
            format!(
                "[[steps]]\nname = \"api\"\n{steps}[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"{name}.csv\"\n"
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
        assert_eq!(code, Some(0), "{out}{err}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("a.csv")).unwrap(),
        "a\n1\n2\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("b.csv")).unwrap(),
        "p\n0\n1\n2\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn friendly_errors() {
    let (base, _) = serve(|_, _| (401, vec![], r#"{"error":"bad token"}"#.into()));
    let dir = temp("err");
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = "api"
type = "rest-input"
url = "{base}/v1/orders?key=secret"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_ne!(code, Some(0));
    assert!(err.contains("HTTP 401"), "{err}");
    assert!(err.contains("Authorization"), "{err}");
    assert!(
        !err.contains("secret") && !out.contains("secret"),
        "{out}{err}"
    );

    std::fs::write(
        &def,
        r#"
[[steps]]
name = "api"
type = "rest-input"
url = "https://api.example.com/x"
cursor-param = "cursor"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let (code, _, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_ne!(code, Some(0));
    assert!(err.contains("needs `next`"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_step_per_row() {
    let busy = std::sync::atomic::AtomicBool::new(true);
    let (base, seen) = serve(move |req, _| {
        if req.0.starts_with("/flaky") && busy.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return (503, vec![("Retry-After", "0".into())], "busy".into());
        }
        if req.0.starts_with("/flaky") {
            return (201, vec![("X-Id", "42".into())], format!("got {}", req.2));
        }
        let id = req.0.rsplit('=').next().unwrap().to_string();
        let status = if id == "404" { 404 } else { 200 };
        (status, vec![], format!(r#"{{"id":"{id}"}}"#))
    });
    let dir = temp("http");
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = "ids"
type = "data-grid"
columns = ["id", "token", "url"]
rows = [["1", "a", "{base}/flaky"], ["404", "", "http://127.0.0.1:1/nothing"]]

[[steps]]
name = "get"
type = "http"
url = "{base}/items?lang=ja"
params = {{ id = "id" }}
header-columns = {{ X-Token = "token" }}
headers = {{ Authorization = "Bearer ${{API_TOKEN}}" }}
result = "本文"
status = "code"

[[steps]]
name = "post"
type = "http"
url-column = "url"
method = "POST"
body-column = "本文"
content-type = "text/plain"
result = "answer"
status = "post_code"
response-headers = "headers"

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"

[[steps]]
name = "bad"
type = "csv-output"
file = "bad.csv"

[[hops]]
from = "ids"
to = "get"
[[hops]]
from = "get"
to = "post"
[[hops]]
from = "post"
to = "out"
[[hops]]
from = "post"
to = "bad"
when = "error"
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next().unwrap(),
        "id,token,url,本文,code,answer,post_code,headers"
    );
    let row = lines.next().unwrap();
    assert!(
        row.starts_with(&format!(
            "1,a,{base}/flaky,\"{{\"\"id\"\":\"\"1\"\"}}\",200,\"got {{\"\"id\"\":\"\"1\"\"}}\",201,"
        )) && row.contains("x-id"),
        "{text}"
    );
    assert!(lines.next().is_none(), "{text}");
    // The unreachable URL goes to the error route, with the 404 kept.
    let bad = std::fs::read_to_string(dir.join("bad.csv")).unwrap();
    assert!(
        bad.contains("404,,http://127.0.0.1:1/nothing") && bad.contains("could not be reached"),
        "{bad}"
    );
    let seen = seen.lock().unwrap();
    let find = |path: &str| seen.iter().find(|r| r.0 == path).unwrap();
    let first = find("/items?lang=ja&id=1");
    assert_eq!(header(first, "x-token"), Some("a"));
    assert_eq!(header(first, "authorization"), Some("Bearer t0ken"));
    assert_eq!(header(find("/items?lang=ja&id=404"), "x-token"), None);
    assert_eq!(header(find("/flaky"), "content-type"), Some("text/plain"));
    assert_eq!(seen.len(), 4, "the 503 is tried again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_sends_form_columns_as_an_encoded_body() {
    let (base, seen) = serve(|_, _| (200, vec![], "ok".into()));
    let dir = temp("form");
    let job = dir.join("job.hoppin.toml");
    std::fs::write(
        &job,
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"q\", \"empty\"]\nrows = [[\"a b&c\", \"\"]]\n\n[[steps]]\nname = \"post\"\ntype = \"http\"\nurl = \"{base}/p\"\nmethod = \"POST\"\nform-columns = {{ \"商品\" = \"q\" }}\n"
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", job.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].2, "%E5%95%86%E5%93%81=a%20b%26c");
    assert_eq!(
        header(&seen[0], "content-type"),
        Some("application/x-www-form-urlencoded; charset=utf-8")
    );
}
