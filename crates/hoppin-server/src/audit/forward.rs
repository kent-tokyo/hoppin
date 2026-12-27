//! Sends each audit entry outside: appended to a file of JSON lines
//! (`HOPPIN_AUDIT_JSONL`) and posted to a webhook (`HOPPIN_AUDIT_WEBHOOK`).
//! Sending that fails is told on stderr and never stops what was done.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use hoppin_core::notify::{NotifyConfig, redact_url};
use serde::Serialize;

const JSONL: &str = "HOPPIN_AUDIT_JSONL";
const WEBHOOK: &str = "HOPPIN_AUDIT_WEBHOOK";
/// Entries waiting for a slow webhook; more are dropped, and said so.
const WAITING: usize = 1000;
const TRIES: u32 = 3;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Event {
    /// RFC 3339, UTC.
    time: String,
    user: Option<String>,
    method: String,
    route: String,
    target: String,
    status: u16,
    /// `web` or `cli`.
    source: &'static str,
}

pub(crate) fn event(
    source: &'static str,
    user: Option<&str>,
    method: &str,
    route: &str,
    target: &str,
    status: u16,
) -> Event {
    Event {
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        user: user.map(str::to_string),
        method: method.to_string(),
        route: route.to_string(),
        target: target.to_string(),
        status,
        source,
    }
}

fn set(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn file() -> Option<PathBuf> {
    set(JSONL).map(PathBuf::from)
}

fn webhook() -> Option<String> {
    set(WEBHOOK).filter(|url| NotifyConfig::validate_url(url).is_ok())
}

pub(crate) fn wanted() -> bool {
    file().is_some() || webhook().is_some()
}

/// Says where entries go, or what is wrong with the settings.
pub fn start() {
    if let Some(path) = file() {
        println!("Audit log also written to {}", path.display());
    }
    if let Some(url) = set(WEBHOOK) {
        match NotifyConfig::validate_url(&url) {
            Ok(()) => println!("Audit log also sent to {}", redact_url(&url)),
            Err(e) => eprintln!("warning: {WEBHOOK} is not used: {e}"),
        }
    }
}

/// One line, in one write, so that lines of two processes do not mix.
fn append(path: &Path, event: &Event) -> Result<(), String> {
    let mut line = serde_json::to_string(event).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    // A new file is for its owner only; an existing one keeps its mode.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn post(url: &str, event: &Event, tries: u32, timeout: Duration) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into();
    let body = serde_json::to_string(event).map_err(|e| e.to_string())?;
    let mut last = String::new();
    for n in 0..tries {
        if n > 0 {
            std::thread::sleep(Duration::from_secs(u64::from(n)));
        }
        match agent
            .post(url)
            .header("content-type", "application/json")
            .send(body.as_str())
        {
            Ok(_) => return Ok(()),
            // The error of ureq can hold the URL, and the URL a token.
            Err(ureq::Error::StatusCode(code)) => last = format!("HTTP {code}"),
            Err(_) => last = "could not connect".into(),
        }
    }
    Err(format!("{}: {last}", redact_url(url)))
}

fn write_file(event: &Event) {
    if let Some(path) = file()
        && let Err(e) = append(&path, event)
    {
        eprintln!("audit log: {e}");
    }
}

/// For `hoppin serve`: a request does not wait for the webhook.
pub(crate) fn send(event: &Event) {
    static QUEUE: OnceLock<Option<SyncSender<(String, Event)>>> = OnceLock::new();
    write_file(event);
    let Some(url) = webhook() else { return };
    let queue = QUEUE.get_or_init(|| {
        let (send, receive) = sync_channel::<(String, Event)>(WAITING);
        std::thread::Builder::new()
            .name("audit-webhook".into())
            .spawn(move || {
                for (url, event) in receive {
                    if let Err(e) = post(&url, &event, TRIES, Duration::from_secs(10)) {
                        eprintln!("audit log: not sent: {e}");
                    }
                }
            })
            .ok()
            .map(|_| send)
    });
    if queue
        .as_ref()
        .is_none_or(|q| q.try_send((url, event.clone())).is_err())
    {
        eprintln!("audit log: not sent: too many entries are waiting for the webhook");
    }
}

/// For a command that ends right after: waits for the webhook, briefly.
pub(crate) fn send_now(event: &Event) {
    write_file(event);
    if let Some(url) = webhook()
        && let Err(e) = post(&url, event, 2, Duration::from_secs(5))
    {
        eprintln!("audit log: not sent: {e}");
    }
}

#[cfg(test)]
mod tests {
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
}
