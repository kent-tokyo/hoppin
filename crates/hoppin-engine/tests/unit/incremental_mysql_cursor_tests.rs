use super::{
    CommittedBatch, CommittedWindow, Kind, Mark, Saved, mysql_cursor_kind, sqlite_timestamp,
    validate_batch,
};

#[test]
fn sqlite_timestamp_requires_lexically_ordered_representation() {
    for value in [
        "2026-12-21 00:00:00",
        "2026-12-21 00:00:00.0",
        "2026-12-21 00:00:00.123456789",
    ] {
        assert!(sqlite_timestamp(value), "{value}");
    }
    for value in [
        "2026-12-21T00:00:00",
        "2026-12-21 00:00:00Z",
        "2026-02-30 00:00:00",
        "2026-12-21 00:00:00.1234567890",
        "2026-12-21",
    ] {
        assert!(!sqlite_timestamp(value), "{value}");
    }
}

#[test]
fn old_checkpoints_remain_readable_and_unknown_windows_fail_closed() {
    let mark = Mark {
        column: "stamp".into(),
        value: "2026-12-21 12:00:00".into(),
        kind: Kind::Text,
        key: vec![Saved {
            column: "id".into(),
            value: Some("1".into()),
            kind: Kind::Number,
        }],
    };
    let old = CommittedBatch {
        definition: "pipeline".into(),
        mark: mark.clone(),
        window: None,
    };
    let json = serde_json::to_string(&old).unwrap();
    assert!(!json.contains("window"));
    let mut decoded: CommittedBatch = serde_json::from_str(&json).unwrap();
    assert!(validate_batch(&decoded).is_ok());
    decoded.window = Some(CommittedWindow {
        version: 2,
        previous: None,
        upper: mark.clone(),
        start_only: true,
    });
    assert!(validate_batch(&decoded).is_err());
    let window = decoded.window.as_mut().unwrap();
    window.version = 1;
    window.upper.key[0].column = "different".into();
    assert!(validate_batch(&decoded).is_err());
}

#[test]
fn only_losslessly_representable_cursor_types_are_allowed() {
    for name in ["bigint unsigned", "int", "tinyint(1)"] {
        assert_eq!(mysql_cursor_kind(name), Some(Kind::Number), "{name}");
    }
    for name in ["varchar(64)", "TEXT", "datetime(6)", "timestamp"] {
        assert_eq!(mysql_cursor_kind(name), Some(Kind::Text), "{name}");
    }
    for name in [
        "decimal(30,4)",
        "double",
        "varbinary(64)",
        "blob",
        "json",
        "enum('a','b')",
        "",
    ] {
        assert_eq!(mysql_cursor_kind(name), None, "{name}");
    }
}
