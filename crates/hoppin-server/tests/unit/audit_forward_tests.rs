use super::*;
use std::io::Read;

#[test]
fn entries_are_appended_as_json_lines_and_posted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.jsonl");
    let one = event("cli", Some("a"), "CLI", "hoppin run", "x.toml", 200);
    append(&path, &one).unwrap();
    append(&path, &one).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 2);
    let line: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(line["route"], "hoppin run");
    assert_eq!(line["source"], "cli");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/hook?token=s3cret",
        listener.local_addr().unwrap()
    );
    let got = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 1024];
        while !request.ends_with(b"}") {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
        }
        stream
            .write_all(b"HTTP/1.1 500 no\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .unwrap();
        String::from_utf8(request).unwrap()
    });
    let failed = post(&url, &one, 1, Duration::from_secs(5)).unwrap_err();
    assert!(
        failed.contains("HTTP 500") && !failed.contains("s3cret"),
        "{failed}"
    );
    assert!(got.join().unwrap().contains("\"target\":\"x.toml\""));
}
