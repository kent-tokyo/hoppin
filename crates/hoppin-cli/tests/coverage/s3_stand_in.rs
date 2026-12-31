//! `s3://` inputs, outputs and `publish-s3` against a small stand-in that
//! speaks just enough of the S3 protocol.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{Arc, Mutex};

type Objects = Arc<Mutex<HashMap<String, Vec<u8>>>>;

fn respond(stream: &mut TcpStream, status: &str, body: &[u8], length: usize) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nETag: \"e\"\r\n\
         Last-Modified: Thu, 01 Jan 2026 00:00:00 GMT\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn serve(mut stream: TcpStream, objects: &Objects) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut length = 0;
    let mut only_new = false;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.to_ascii_lowercase();
        if line.trim().is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("content-length:") {
            length = v.trim().parse().unwrap();
        }
        only_new |= line.starts_with("if-none-match:");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let key = target.split('?').next().unwrap_or_default().to_string();
    let mut objects = objects.lock().unwrap();
    if key.contains("/denied") {
        return respond(&mut stream, "403 Forbidden", b"", 0);
    }
    match method {
        "PUT" if only_new && objects.contains_key(&key) => {
            respond(&mut stream, "412 Precondition Failed", b"", 0)
        }
        "PUT" => {
            objects.insert(key, body);
            respond(&mut stream, "200 OK", b"", 0)
        }
        "GET" | "HEAD" => match objects.get(&key) {
            Some(found) => {
                let sent: &[u8] = if method == "GET" { found } else { b"" };
                respond(&mut stream, "200 OK", sent, found.len())
            }
            None => respond(&mut stream, "404 Not Found", b"", 0),
        },
        _ => respond(&mut stream, "204 No Content", b"", 0),
    }
}

pub(crate) fn stand_in() -> (String, Objects) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let objects = Objects::default();
    let shared = objects.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let objects = shared.clone();
            std::thread::spawn(move || serve(stream, &objects));
        }
    });
    (url, objects)
}

#[test]
fn read_write_and_publish() {
    let (url, objects) = stand_in();
    objects
        .lock()
        .unwrap()
        .insert("/bucket/in.csv".into(), b"a,b\n1,2\n".to_vec());
    let dir = std::env::temp_dir().join(format!("hoppin-s3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("local.csv"), "a\n1\n").unwrap();
    let hoppin = |name: &str, text: String| {
        std::fs::write(dir.join(name), text).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["run", name])
            .current_dir(&dir)
            .env("AWS_ENDPOINT_URL", &url)
            .env("AWS_ACCESS_KEY_ID", "k")
            .env("AWS_SECRET_ACCESS_KEY", "s")
            .env("AWS_REGION", "us-east-1")
            .env("NO_PROXY", "127.0.0.1")
            .env_remove("HTTP_PROXY")
            .env_remove("http_proxy")
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let pipeline = |from: &str, to: &str| {
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"{from}\"\n\
             [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"{to}\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        )
    };
    let (ok, text) = hoppin(
        "p.toml",
        pipeline("s3://bucket/in.csv", "s3://bucket/out.csv"),
    );
    assert!(ok, "{text}");
    assert!(
        objects.lock().unwrap().contains_key("/bucket/out.csv"),
        "{text}"
    );

    for (from, want) in [
        ("s3://bucket/none.csv", "does not exist"),
        ("s3://bucket/denied.csv", "access denied"),
    ] {
        let (ok, text) = hoppin("bad.toml", pipeline(from, "x.csv"));
        assert!(!ok && text.contains(want), "{from}: {text}");
    }

    let publish = |file: &str| {
        format!(
            "[[actions]]\nname = \"p\"\ntype = \"publish-s3\"\nfile = \"{file}\"\n\
             to = \"s3://bucket/published.csv\"\nresult-variable = \"URI\"\n"
        )
    };
    let (ok, text) = hoppin("w.toml", publish("local.csv"));
    assert!(ok, "{text}");
    // The second publication does not replace the first.
    let (ok, text) = hoppin("w.toml", publish("local.csv"));
    assert!(!ok, "{text}");
    std::fs::write(dir.join("empty.csv"), "").unwrap();
    let (ok, text) = hoppin("w.toml", publish("empty.csv"));
    assert!(!ok && text.contains("is empty"), "{text}");
}
