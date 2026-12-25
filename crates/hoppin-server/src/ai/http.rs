//! Calls to the AI services: no redirects (the key stays with the host it
//! was meant for), and server-sent events read line by line.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use serde_json::Value;

use super::{Events, Failure};

fn agent(url: &str) -> ureq::Agent {
    let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
    let mut config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(600)))
        .max_redirects(0)
        .http_status_as_error(false);
    if local {
        config = config.proxy(None);
    }
    config.build().into()
}

/// The failure an error status stands for, with the service's own message.
fn refused(status: u16, body: &str, key: &str) -> Failure {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_default();
    let code = match status {
        401 | 403 => "ai_auth",
        404 => "ai_model",
        429 => "ai_rate",
        500.. => "ai_down",
        _ => "ai_api",
    };
    let message: String = message.replace(key, "***").chars().take(500).collect();
    Failure::new(code, format!("HTTP {status}: {message}"))
}

fn unreachable(e: &ureq::Error) -> Failure {
    Failure::new("ai_network", format!("cannot reach the AI service: {e}"))
}

pub(super) fn get(url: &str, key: &str, headers: &[(&str, &str)]) -> Result<Value, Failure> {
    let mut req = agent(url).get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut res = req.call().map_err(|e| unreachable(&e))?;
    let status = res.status().as_u16();
    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| unreachable(&e))?;
    if status != 200 {
        return Err(refused(status, &body, key));
    }
    serde_json::from_str(&body)
        .map_err(|_| Failure::new("ai_api", "the AI service did not answer with JSON"))
}

/// Posts `body` and calls `each` with every `data:` event until the stream
/// ends or the browser goes away.
pub(super) fn stream(
    url: &str,
    key: &str,
    headers: &[(&str, &str)],
    body: &Value,
    events: &Events,
    mut each: impl FnMut(Value) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut req = agent(url)
        .post(url)
        .header("content-type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut res = req.send(body.to_string()).map_err(|e| unreachable(&e))?;
    let status = res.status().as_u16();
    if status != 200 {
        let text = res.body_mut().read_to_string().unwrap_or_default();
        return Err(refused(status, &text, key));
    }
    let reader = BufReader::new(res.into_body().into_reader());
    for line in reader.lines() {
        if events.gone() {
            return Err(Failure::new("ai_cancelled", "cancelled"));
        }
        let line =
            line.map_err(|e| Failure::new("ai_network", format!("the answer was cut off: {e}")))?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        if let Ok(v) = serde_json::from_str::<Value>(data.trim()) {
            each(v)?;
        }
    }
    Ok(())
}
