use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

/// Minimal one-shot HTTP server returning `status`; yields the request body.
fn serve_once(status: u16) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = s.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(i) = text.find("\r\n\r\n") {
                let len: usize = text[..i]
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                if buf.len() >= i + 4 + len {
                    let body = String::from_utf8_lossy(&buf[i + 4..i + 4 + len]).to_string();
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    s.write_all(resp.as_bytes()).unwrap();
                    return body;
                }
            }
            if n == 0 {
                return String::new();
            }
        }
    });
    (url, h)
}

#[test]
fn posts_payload_to_status_url_only() {
    let (url, h) = serve_once(200);
    let config = NotifyConfig {
        on_success: vec![],
        on_failure: vec![url],
    };
    let mut r = JobReport::new("月次取込", JobStatus::Failure);
    r.error = Some("boom".into());
    let d = send(&config, &r);
    assert_eq!(d.len(), 1);
    assert!(d[0].ok, "{:?}", d[0]);
    let body = h.join().unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["hoppin"]["status"], "failure");
    assert_eq!(v["hoppin"]["job"], "月次取込");

    // Success has no URL configured: nothing is sent.
    assert!(send(&config, &JobReport::new("x", JobStatus::Success)).is_empty());
}

#[test]
fn client_error_is_reported_without_retry() {
    let (url, h) = serve_once(404);
    let config = NotifyConfig {
        on_success: vec![url],
        on_failure: vec![],
    };
    let d = send(&config, &JobReport::new("x", JobStatus::Success));
    h.join().unwrap();
    assert!(!d[0].ok);
    assert_eq!(d[0].detail, "HTTP 404");
    assert!(!d[0].url.contains("hook"));
}

#[test]
fn flags() {
    let mut c = NotifyConfig::default();
    let v = |s: &str| {
        let s = s.to_string();
        move || Ok(s)
    };
    assert!(parse_flag(&mut c, "--notify", v("https://a")).unwrap());
    assert!(parse_flag(&mut c, "--notify-failure", v("https://b")).unwrap());
    assert!(!parse_flag(&mut c, "--other", v("x")).unwrap());
    assert!(parse_flag(&mut c, "--notify", v("file:///x")).is_err());
    assert_eq!(c.on_success, ["https://a"]);
    assert_eq!(c.on_failure, ["https://a", "https://b"]);
    assert!(notify_test(&["--status".into(), "failure".into()]).is_err());
}
