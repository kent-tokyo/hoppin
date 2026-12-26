//! Best-effort failure notifications for scheduled runs.

use std::time::Duration;

use hoppin_core::notify::{JobReport, JobStatus};
use tokio::sync::oneshot;

use crate::run::{RunAnswer, RunState};

/// The webhook is read from the server environment, not saved with schedules.
pub(crate) const ENV_NAME: &str = "HOPPIN_SCHEDULE_FAILURE_WEBHOOK";

fn failed(answer: &RunAnswer) -> bool {
    answer.problem.is_some()
        || answer.cancelled
        || matches!(
            answer.state,
            Some(RunState::RolledBack | RunState::Partial | RunState::Cancelled)
        )
}

fn payload(name: &str, id: u64, answer: Option<&RunAnswer>) -> Option<String> {
    if answer.is_some_and(|a| !failed(a)) {
        return None;
    }
    let mut report = JobReport::new(name, JobStatus::Failure);
    report.load_id = Some(id.to_string());
    report.duration_ms = answer.map(|a| a.millis);
    // Do not send the problem text: it may contain parameters or credentials.
    Some(report.to_payload().to_string())
}

fn deliver(url: &str, body: &str) -> Result<(), &'static str> {
    let uri: ureq::http::Uri = url.parse().map_err(|_| "invalid webhook URL")?;
    if !matches!(uri.scheme_str(), Some("http" | "https")) || uri.host().is_none() {
        return Err("invalid webhook URL");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(true)
        .build()
        .into();
    for attempt in 0..3 {
        match agent
            .post(url)
            .header("Content-Type", "application/json; charset=utf-8")
            .send(body)
        {
            Ok(_) => return Ok(()),
            Err(ureq::Error::StatusCode(code)) if (400..500).contains(&code) && code != 429 => {
                return Err("webhook rejected the request");
            }
            Err(_) if attempt == 2 => return Err("webhook delivery failed"),
            Err(_) => std::thread::sleep(Duration::from_secs(attempt + 1)),
        }
    }
    Err("webhook delivery failed")
}

/// Tells of scheduled runs that a stop of `hoppin serve` cut off, when it
/// is started again.
pub(crate) fn interrupted(runs: &[(u64, String)]) {
    let Some(url) = std::env::var(ENV_NAME)
        .ok()
        .filter(|url| !url.trim().is_empty())
    else {
        return;
    };
    for (id, name) in runs {
        let (id, url, Some(body)) = (*id, url.clone(), payload(name, *id, None)) else {
            continue;
        };
        tokio::spawn(async move {
            let delivered = tokio::task::spawn_blocking(move || deliver(&url, &body)).await;
            if !matches!(delivered, Ok(Ok(()))) {
                eprintln!("scheduled run {id}: failure notification could not be delivered");
            }
        });
    }
}

/// What is told of a run that did not finish in time.
fn overdue_payload(name: &str, id: u64, millis: u64) -> String {
    let mut report = JobReport::new(name, JobStatus::Failure);
    report.load_id = Some(id.to_string());
    report.duration_ms = Some(millis);
    report.error = Some("did not finish within the time limit of the schedule".into());
    report.to_payload().to_string()
}

/// Tells once of a run that passed the time limit of its schedule.
pub(crate) fn overdue(name: String, id: u64, millis: u64, url: String) {
    send(url, overdue_payload(&name, id, millis), id);
}

/// Tells at its start of a run that usually takes longer than its limit
/// allows.
pub(crate) fn expected_late(name: String, id: u64, takes: u64, url: String) {
    let mut report = JobReport::new(name, JobStatus::Failure);
    report.load_id = Some(id.to_string());
    report.duration_ms = Some(takes);
    report.error = Some(
        "started, but runs usually take longer than the time limit of the schedule allows".into(),
    );
    send(url, report.to_payload().to_string(), id);
}

fn send(url: String, body: String, id: u64) {
    tokio::spawn(async move {
        let delivered = tokio::task::spawn_blocking(move || deliver(&url, &body)).await;
        if !matches!(delivered, Ok(Ok(()))) {
            // Never log the URL, request body, or the underlying transport error.
            eprintln!("scheduled run {id}: notification could not be delivered");
        }
    });
}

pub(crate) fn watch(name: String, id: u64, url: String, completion: oneshot::Receiver<RunAnswer>) {
    tokio::spawn(async move {
        let result = completion.await.ok();
        if let Some(body) = payload(&name, id, result.as_ref()) {
            let delivered = tokio::task::spawn_blocking(move || deliver(&url, &body)).await;
            if !matches!(delivered, Ok(Ok(()))) {
                // Never log the URL, request body, or the underlying transport error.
                eprintln!("scheduled run {id}: failure notification could not be delivered");
            }
        }
    });
}

#[cfg(test)]
mod tests {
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
                if data.windows(4).any(|w| w == b"\r\n\r\n")
                    && data.windows(7).any(|w| w == b"failure")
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
}
