use super::*;
use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[test]
fn urls() {
    assert_eq!(WebFile::parse("data/a.csv"), None);
    assert_eq!(WebFile::parse("s3://b/a.csv"), None);
    let f = WebFile::parse("https://user:pw@example.com/data/売上.csv?key=SECRET")
        .unwrap()
        .unwrap();
    assert_eq!(f.file_name(), "売上.csv");
    assert_eq!(f.to_string(), "https://example.com/data/売上.csv");
    let f = WebFile::parse("HTTP://example.com/export?id=3")
        .unwrap()
        .unwrap();
    assert_eq!(f.file_name(), "export");
    for (u, name) in [
        ("https://example.com", "download"),
        ("https://example.com/", "download"),
        ("https://example.com/a/", "download"),
        ("https://example.com/%2e%2e", "download"),
        ("https://example.com/..", "download"),
    ] {
        assert_eq!(WebFile::parse(u).unwrap().unwrap().file_name(), name, "{u}");
    }
    let e = WebFile::parse("https:///a.csv?token=SECRET")
        .unwrap()
        .unwrap_err();
    assert!(e.contains("no host") && !e.contains("SECRET"), "{e}");
}

/// A server that answers each connection with the next of `answers`
/// and records the request heads.
fn serve(answers: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    std::thread::spawn(move || {
        for a in answers {
            let (mut c, _) = l.accept().unwrap();
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            s.lock().unwrap().push(head);
            std::io::Write::write_all(&mut c, a.as_bytes()).unwrap();
            let _ = c.shutdown(std::net::Shutdown::Both);
            let mut rest = Vec::new();
            let _ = r.read_to_end(&mut rest);
        }
    });
    (format!("http://{addr}"), seen)
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn downloads_with_headers_and_retries() {
    let (base, seen) = serve(vec![
        "HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .into(),
        ok("id,名前\n1,あ\n"),
    ]);
    let dir = crate::remote::Staging::new().unwrap();
    let to = dir.path(
        1,
        &crate::remote::Remote::Web(WebFile::parse("https://h/a.csv").unwrap().unwrap()),
    );
    crate::remote::prepare_parent(&to).unwrap();
    let f = WebFile {
        url: format!("{base}/a.csv?key=x"),
        headers: vec![("Authorization".into(), "Bearer T0KEN".into())],
    };
    f.download(&to).unwrap();
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "id,名前\n1,あ\n");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen[1].starts_with("GET /a.csv?key=x "), "{}", seen[1]);
    assert!(
        seen[1]
            .to_ascii_lowercase()
            .contains("authorization: bearer t0ken"),
        "{}",
        seen[1]
    );
}

#[test]
fn friendly_errors() {
    let (base, _) = serve(vec![
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nbad token!!!"
            .into(),
    ]);
    let dir = std::env::temp_dir();
    let f = WebFile {
        url: format!("{base}/a.csv?key=SECRET"),
        headers: vec![("Authorization".into(), "Bearer HIDDEN".into())],
    };
    let e = f
        .download(&dir.join("hoppin-never-written.csv"))
        .unwrap_err();
    assert!(e.contains("HTTP 401") && e.contains("headers"), "{e}");
    assert!(!e.contains("SECRET") && !e.contains("HIDDEN"), "{e}");
}

#[test]
fn a_redirect_elsewhere_does_not_take_the_headers() {
    let (other, seen_other) = serve(vec![ok("id\n1\n")]);
    let (base, seen) = serve(vec![format!(
        "HTTP/1.1 302 Found\r\nLocation: {other}/b.csv\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )]);
    let dir = crate::remote::Staging::new().unwrap();
    let to = dir.path(
        1,
        &crate::remote::Remote::Web(WebFile::parse("https://h/a.csv").unwrap().unwrap()),
    );
    crate::remote::prepare_parent(&to).unwrap();
    let f = WebFile {
        url: format!("{base}/a.csv"),
        headers: vec![("X-API-Key".into(), "SECRET".into())],
    };
    f.download(&to).unwrap();
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "id\n1\n");
    assert!(
        seen.lock().unwrap()[0]
            .to_ascii_lowercase()
            .contains("x-api-key")
    );
    let elsewhere = seen_other.lock().unwrap()[0].to_ascii_lowercase();
    assert!(!elsewhere.contains("x-api-key"), "{elsewhere}");
}
