use super::*;

#[test]
fn reject_log_reports_unwritable_destination() {
    let mut log = RejectLog {
        path: std::env::temp_dir(),
        out: None,
        journal_path: None,
        journal: None,
        next_id: 0,
        failed: false,
    };
    log.write(
        "validation",
        &Rejected {
            location: Default::default(),
            reason: "invalid value".into(),
            raw: vec!["bad".into()],
        },
        None,
    );
    assert!(log.finish().is_err());
}
