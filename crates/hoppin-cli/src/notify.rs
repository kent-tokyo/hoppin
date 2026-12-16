//! Webhook delivery for job notifications.
//!
//! Delivery failures are reported on stderr but never change the job's
//! own result or exit code.

use std::time::Duration;

use hoppin_core::notify::{JobReport, JobStatus, NotifyConfig, redact_url};

const ATTEMPTS: u32 = 3;
const TIMEOUT: Duration = Duration::from_secs(10);

/// Outcome of sending to one URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub url: String,
    pub ok: bool,
    pub detail: String,
}

/// Send `report` to every URL configured for its status.
pub fn send(config: &NotifyConfig, report: &JobReport) -> Vec<Delivery> {
    let urls = config.urls(report.status);
    if urls.is_empty() {
        return Vec::new();
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(true)
        .build()
        .into();
    let body = report.to_payload().to_string();
    urls.iter()
        .map(|url| {
            let shown = redact_url(url);
            match post_with_retry(&agent, url, &body) {
                Ok(code) => Delivery {
                    url: shown,
                    ok: true,
                    detail: format!("HTTP {code}"),
                },
                Err(e) => Delivery {
                    url: shown,
                    ok: false,
                    detail: e,
                },
            }
        })
        .collect()
}

fn post_with_retry(agent: &ureq::Agent, url: &str, body: &str) -> Result<u16, String> {
    let mut last = String::new();
    for attempt in 1..=ATTEMPTS {
        match agent
            .post(url)
            .header("Content-Type", "application/json; charset=utf-8")
            .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
            .send(body)
        {
            Ok(resp) => return Ok(resp.status().as_u16()),
            Err(ureq::Error::StatusCode(code)) => {
                last = format!("HTTP {code}");
                // Client errors other than rate limiting will not fix themselves.
                if (400..500).contains(&code) && code != 429 {
                    break;
                }
            }
            // Keep the message free of the URL (it may contain a token).
            Err(e) => last = error_kind(&e),
        }
        if attempt < ATTEMPTS {
            std::thread::sleep(Duration::from_secs(u64::from(attempt)));
        }
    }
    Err(last)
}

fn error_kind(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "timeout".into(),
        ureq::Error::HostNotFound => "host not found".into(),
        ureq::Error::ConnectionFailed => "connection failed".into(),
        ureq::Error::Io(io) => format!("I/O error: {}", io.kind()),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "TLS error".into(),
        _ => "request failed".into(),
    }
}

/// Print delivery results to stderr.
pub fn report_deliveries(deliveries: &[Delivery]) {
    for d in deliveries {
        if d.ok {
            eprintln!("notify: sent to {} ({})", d.url, d.detail);
        } else {
            eprintln!("notify: FAILED to send to {} ({})", d.url, d.detail);
        }
    }
}

pub const HELP: &str = "\
hoppin notify-test: send a sample job notification to check webhook settings

Usage:
  hoppin notify-test [--notify URL] [--notify-success URL] [--notify-failure URL]
                     [--status success|failure] [--job NAME]

  --notify URL           send on both success and failure
  --notify-success URL   send only on success (repeatable)
  --notify-failure URL   send only on failure (repeatable)

The JSON body has a `text` field (works with Slack / Teams incoming webhooks)
and a `hoppin` object with the structured result.
";

/// Parse a notification flag; returns `true` if `flag` was one.
pub fn parse_flag(
    config: &mut NotifyConfig,
    flag: &str,
    value: impl FnOnce() -> Result<String, String>,
) -> Result<bool, String> {
    let targets: &[bool; 2] = match flag {
        "--notify" => &[true, true],
        "--notify-success" => &[true, false],
        "--notify-failure" => &[false, true],
        _ => return Ok(false),
    };
    let url = value()?;
    NotifyConfig::validate_url(&url)?;
    if targets[0] {
        config.on_success.push(url.clone());
    }
    if targets[1] {
        config.on_failure.push(url);
    }
    Ok(true)
}

/// `hoppin notify-test`. Returns whether every delivery succeeded.
pub fn notify_test(raw: &[String]) -> Result<bool, String> {
    let mut config = NotifyConfig::default();
    let mut status = JobStatus::Success;
    let mut job = "notify-test".to_string();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        if parse_flag(&mut config, arg, &mut val)? {
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(true);
            }
            "--status" => {
                let v = val()?;
                status = JobStatus::parse(&v).ok_or(format!("unknown status {v}"))?;
            }
            "--job" => job = val()?,
            s => return Err(format!("unknown option {s}")),
        }
    }
    if config.urls(status).is_empty() {
        return Err(format!("no webhook URL configured for {}", status.as_str()));
    }
    let mut report = JobReport::new(job, status);
    report.periods = Some("202611".into());
    report.rows = Some(0);
    if status == JobStatus::Failure {
        report.error = Some("test failure notification".into());
    }
    let deliveries = send(&config, &report);
    report_deliveries(&deliveries);
    Ok(deliveries.iter().all(|d| d.ok))
}

#[cfg(test)]
mod tests {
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
}
