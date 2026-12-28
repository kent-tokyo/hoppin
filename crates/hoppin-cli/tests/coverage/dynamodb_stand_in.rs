//! `hoppin run` against a small local server that answers as DynamoDB does.
//! The keys come from the environment, so each run is its own process.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The operation (`X-Amz-Target`) and body of each request.
type Log = Arc<Mutex<Vec<(String, String)>>>;

/// Serves `answer(operation, body, requests so far) -> (status, body)`.
fn serve(answer: impl Fn(&str, &str, usize) -> (u16, String) + Send + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("dynamodb+http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut operation, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    } else if name.eq_ignore_ascii_case("x-amz-target") {
                        operation = value.trim().rsplit('.').next().unwrap().to_string();
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let so_far = seen.lock().unwrap().len();
            seen.lock().unwrap().push((operation.clone(), body.clone()));
            let (status, text) = answer(&operation, &body, so_far);
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, log)
}

/// Runs a pipeline of two steps over `csv`; gives the output file or the
/// error text.
fn run(csv: &str, from: &str, to: &str) -> Result<String, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hoppin-dynamo-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    std::fs::write(
        dir.join("p.toml"),
        format!(
            "name = \"p\"\n[[steps]]\nname = \"in\"\n{from}\n[[steps]]\nname = \"out\"\n{to}\n[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["run", "p.toml"])
        .current_dir(&dir)
        .env("AWS_ACCESS_KEY_ID", "id")
        .env("AWS_SECRET_ACCESS_KEY", "secret")
        .env("AWS_SESSION_TOKEN", "token")
        .env_remove("AWS_REGION")
        .output()
        .unwrap();
    let result = if out.status.success() {
        Ok(std::fs::read_to_string(dir.join("out.csv"))
            .unwrap_or_default()
            .replace('\r', ""))
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let _ = std::fs::remove_dir_all(dir);
    result
}

const DESCRIBE: &str = r#"{"Table":{"KeySchema":[{"AttributeName":"id"},{"AttributeName":"bin"}],
"AttributeDefinitions":[{"AttributeName":"id","AttributeType":"N"},{"AttributeName":"bin","AttributeType":"B"}]}}"#;

fn read(url: &str) -> Result<String, String> {
    run(
        "",
        &format!("type = \"dynamodb-input\"\nurl = \"{url}\"\ntable = \"t\""),
        "type = \"csv-output\"\nfile = \"out.csv\"",
    )
}

#[test]
fn reads_every_page_and_kind_of_attribute() {
    let (url, _) = serve(|operation, body, _| {
        let answer = match operation {
            "DescribeTable" => DESCRIBE.to_string(),
            _ if body.contains("ExclusiveStartKey") => {
                r#"{"Items":[{"id":{"N":"2"},"bin":{"B":"AQI="},"flag":{"S":"x"}}]}"#.to_string()
            }
            _ => r#"{"Items":[{"id":{"N":"1"},"bin":{"B":"AQI="},"flag":{"BOOL":true},"none":{"NULL":true},
                "big":{"N":"123456789012345678901"},"ss":{"SS":["a"]},"ns":{"NS":["1"]},"bs":{"BS":["AQI="]},
                "list":{"L":[{"N":"1"}]},"map":{"M":{"k":{"S":"v"}}}}],"LastEvaluatedKey":{"id":{"N":"1"}}}"#
                .to_string(),
        };
        (200, answer)
    });
    let csv = read(&url).unwrap();
    assert!(csv.starts_with("id,bin,"), "{csv}");
    assert!(csv.contains("0102"), "{csv}");
    assert!(csv.contains("123456789012345678901"), "{csv}");
    assert_eq!(csv.lines().count(), 3, "{csv}");
}

#[test]
fn reports_what_the_service_refuses() {
    for (status, body, part) in [
        (
            400,
            "ResourceNotFoundException",
            "DescribeTable failed (400)",
        ),
        (200, "not json", "not readable"),
        (200, "{}", "did not describe the table"),
    ] {
        let (url, _) = serve(move |_, _, _| (status, body.to_string()));
        let e = read(&url).unwrap_err();
        assert!(e.contains(part), "{e}");
    }
    for (scan, part) in [
        ("{}", "without items"),
        (r#"{"Items":[1]}"#, "not a map"),
        (r#"{"Items":[{"a":{"Q":1}}]}"#, "cannot read"),
        (r#"{"Items":[{"a":{"B":"***"}}]}"#, "not base64"),
    ] {
        let (url, _) = serve(move |operation, _, _| {
            let answer = if operation == "DescribeTable" {
                DESCRIBE
            } else {
                scan
            };
            (200, answer.to_string())
        });
        let e = read(&url).unwrap_err();
        assert!(e.contains(part), "{e}");
    }
}

#[test]
fn writes_in_batches_and_sends_again_what_was_left() {
    let (url, log) = serve(|operation, _, so_far| match operation {
        "DescribeTable" => (200, DESCRIBE.to_string()),
        // Busy once, then one item left unprocessed once.
        _ if so_far == 1 => (400, "ThrottlingException".to_string()),
        _ if so_far == 2 => (
            200,
            r#"{"UnprocessedItems":{"t":[{"PutRequest":{"Item":{}}}]}}"#.to_string(),
        ),
        _ => (200, "{}".to_string()),
    });
    let csv = "id,bin,name,empty\n1,0a,a,\n1,0a,b,\n2,0b,c,\n";
    let to = format!("type = \"dynamodb-output\"\nurl = \"{url}\"\ntable = \"t\"");
    let from = "type = \"csv-input\"\nfile = \"in.csv\"";
    run(csv, from, &to).unwrap();
    // The lock is released at once: the server takes it for every request.
    let sent = log.lock().unwrap().clone();
    assert!(
        sent.iter()
            .any(|(o, b)| o == "BatchWriteItem" && b.contains(r#""B":"Cg==""#))
    );

    for (csv, part) in [
        ("id,bin\n,0a\n", "the key has no value"),
        ("id,bin\nx,0a\n", "is not a number"),
        ("id,bin\n1,zz\n", "is not hexadecimal"),
        ("id\n1\n", "no column `bin`"),
    ] {
        let e = run(csv, from, &to).unwrap_err();
        assert!(e.contains(part), "{e}");
    }
}

#[test]
fn says_how_far_a_refused_write_got() {
    let (url, _) = serve(|operation, _, _| match operation {
        "DescribeTable" => (200, DESCRIBE.to_string()),
        _ => (400, "ValidationException".to_string()),
    });
    let e = run(
        "id,bin\n1,0a\n",
        "type = \"csv-input\"\nfile = \"in.csv\"",
        &format!("type = \"dynamodb-output\"\nurl = \"{url}\"\ntable = \"t\""),
    )
    .unwrap_err();
    assert!(e.contains("At least 0 of 1 rows"), "{e}");
}
