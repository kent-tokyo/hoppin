use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn payload_includes_failures_but_not_success_or_problem_text() {
    assert!(payload("daily", 42, Some(&RunAnswer::default())).is_none());
    let partial = RunAnswer {
        state: Some(RunState::Partial),
        millis: 123,
        ..Default::default()
    };
    let body = payload("daily", 42, Some(&partial)).unwrap();
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["hoppin"]["status"], "failure");
    assert_eq!(json["hoppin"]["load_id"], "42");
    assert_eq!(json["hoppin"]["duration_ms"], 123);
    assert!(json["hoppin"].get("error").is_none());
    assert!(payload("daily", 42, None).is_some());
    for state in [RunState::RolledBack, RunState::Partial, RunState::Cancelled] {
        assert!(failed(&RunAnswer {
            state: Some(state),
            ..Default::default()
        }));
    }
}

#[test]
fn sends_real_json_request_to_webhook() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut data = Vec::new();
        let mut buf = [0; 1024];
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0);
            data.extend_from_slice(&buf[..n]);
            if data.windows(4).any(|w| w == b"\r\n\r\n") && data.windows(7).any(|w| w == b"failure")
            {
                break;
            }
        }
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        String::from_utf8(data).unwrap()
    });
    let body = payload("daily", 42, None).unwrap();
    deliver(&format!("http://{address}/secret"), &body).unwrap();
    let request = server.join().unwrap();
    assert!(request.starts_with("POST /secret HTTP/1.1\r\n"));
    assert!(request.contains("\"load_id\":\"42\""));
    assert!(deliver("file:///tmp/not-a-webhook", "{}").is_err());
}
