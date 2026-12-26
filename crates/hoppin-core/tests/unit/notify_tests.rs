use super::*;

#[test]
fn payload_has_text_and_report() {
    let mut r = JobReport::new("売上明細 月次取込", JobStatus::Success);
    r.target = Some("SALES.PUBLIC.売上明細".into());
    r.periods = Some("202611".into());
    r.skipped_periods = vec!["202612".into()];
    r.rows = Some(1234);
    let p = r.to_payload();
    let text = p["text"].as_str().unwrap();
    assert!(text.starts_with("✅ Hoppin: 売上明細 月次取込 succeeded"));
    assert!(text.contains("skipped 202612"));
    assert!(text.contains("1234 rows"));
    assert_eq!(p["hoppin"]["status"], "success");
    assert_eq!(p["hoppin"]["skipped_periods"][0], "202612");
    assert!(p["hoppin"].get("error").is_none());
}

#[test]
fn failure_payload() {
    let mut r = JobReport::new("job", JobStatus::Failure);
    r.error = Some("stage has rows outside the selected months".into());
    let p = r.to_payload();
    assert!(
        p["text"]
            .as_str()
            .unwrap()
            .contains("failed | error: stage has rows")
    );
    assert_eq!(p["hoppin"]["status"], "failure");
}

#[test]
fn config_and_redaction() {
    let c = NotifyConfig {
        on_success: vec!["https://a".into()],
        on_failure: vec![],
    };
    assert_eq!(c.urls(JobStatus::Success).len(), 1);
    assert!(c.urls(JobStatus::Failure).is_empty());
    assert!(NotifyConfig::validate_url("https://hooks.slack.com/x").is_ok());
    assert!(NotifyConfig::validate_url("ftp://x").is_err());
    assert_eq!(
        redact_url("https://hooks.slack.com/services/T000/B000/SECRET"),
        "https://hooks.slack.com/…"
    );
    assert_eq!(
        redact_url("https://user:pw@example.com/x"),
        "https://example.com/…"
    );
    assert_eq!(JobStatus::parse("FAILED"), Some(JobStatus::Failure));
}

#[test]
fn unchanged_runs_say_so() {
    let mut r = JobReport::new("daily", JobStatus::Success);
    assert!(r.to_payload()["hoppin"].get("unchanged").is_none());
    r.unchanged = true;
    r.rows = Some(0);
    assert!(r.summary().contains("unchanged since the last load"));
    assert!(!r.summary().contains("0 rows"));
    assert_eq!(r.to_payload()["hoppin"]["unchanged"], true);
}
