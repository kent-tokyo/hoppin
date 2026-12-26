//! Job result notifications (webhooks).
//!
//! A finished job produces a [`JobReport`]. Its JSON payload carries the
//! structured result plus a `text` field, so the same webhook works for
//! Slack / Microsoft Teams incoming webhooks and for custom receivers.
//!
//! Payloads never contain connection settings or credentials.

use serde::Serialize;

/// Outcome of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Success,
    Failure,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Success => "success",
            JobStatus::Failure => "failure",
        }
    }

    /// Parse `success` / `failure`.
    pub fn parse(s: &str) -> Option<JobStatus> {
        match s.trim().to_ascii_lowercase().as_str() {
            "success" | "ok" => Some(JobStatus::Success),
            "failure" | "failed" | "error" => Some(JobStatus::Failure),
            _ => None,
        }
    }
}

/// Result of one job run, sent to webhooks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobReport {
    /// Job name (for example `売上明細 月次取込`).
    pub job: String,
    pub status: JobStatus,
    /// Load id (same as in the load history table), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_id: Option<String>,
    /// Target table, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Loaded periods, e.g. `202611-202612`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub periods: Option<String>,
    /// Periods skipped because no file covered them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_periods: Vec<String>,
    /// Source files used.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Rows written, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// Error message on failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Run time in milliseconds, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// The run found nothing to do (`--skip-unchanged`: same files as the
    /// last successful load) and changed nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
}

impl JobReport {
    pub fn new(job: impl Into<String>, status: JobStatus) -> JobReport {
        JobReport {
            job: job.into(),
            status,
            load_id: None,
            target: None,
            periods: None,
            skipped_periods: Vec::new(),
            files: Vec::new(),
            rows: None,
            error: None,
            duration_ms: None,
            unchanged: false,
        }
    }

    /// One-line human summary, used as the `text` field.
    pub fn summary(&self) -> String {
        let mut s = match self.status {
            JobStatus::Success => format!("✅ Hoppin: {} succeeded", self.job),
            JobStatus::Failure => format!("❌ Hoppin: {} failed", self.job),
        };
        if let Some(t) = &self.target {
            s.push_str(&format!(" | target {t}"));
        }
        if let Some(p) = &self.periods {
            s.push_str(&format!(" | periods {p}"));
        }
        if !self.skipped_periods.is_empty() {
            s.push_str(&format!(" | skipped {}", self.skipped_periods.join(",")));
        }
        if self.unchanged {
            s.push_str(" | unchanged since the last load, nothing done");
        } else if let Some(r) = self.rows {
            s.push_str(&format!(" | {r} rows"));
        }
        if let Some(e) = &self.error {
            s.push_str(&format!(" | error: {e}"));
        }
        s
    }

    /// JSON payload: `{"text": ..., "hoppin": {...report...}}`.
    pub fn to_payload(&self) -> serde_json::Value {
        serde_json::json!({
            "text": self.summary(),
            "hoppin": self,
        })
    }
}

/// Where to send notifications.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotifyConfig {
    pub on_success: Vec<String>,
    pub on_failure: Vec<String>,
}

impl NotifyConfig {
    /// URLs to notify for a given status.
    pub fn urls(&self, status: JobStatus) -> &[String] {
        match status {
            JobStatus::Success => &self.on_success,
            JobStatus::Failure => &self.on_failure,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.on_success.is_empty() && self.on_failure.is_empty()
    }

    /// Check that a webhook URL is http(s). Returns an error message if not.
    pub fn validate_url(url: &str) -> Result<(), String> {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            Ok(())
        } else {
            Err(format!(
                "webhook URL must start with https:// or http://: {url}"
            ))
        }
    }
}

/// Mask a webhook URL for logs: keep scheme and host, hide the path/token.
pub fn redact_url(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}://{host}/…")
        }
        None => "…".to_string(),
    }
}

#[cfg(test)]
#[path = "../tests/unit/notify_tests.rs"]
mod tests;
