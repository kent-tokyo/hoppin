use super::*;

fn utc(text: &str) -> String {
    moment_of(text, Zone::parse("+09:00").unwrap())
        .map_or_else(|| "-".into(), |t| t.format("%F %T").to_string())
}

#[test]
fn reads_the_times_databases_write() {
    for (text, want) in [
        ("2026-12-26 09:00:00", "2026-12-26 00:00:00"),
        ("2026-12-26T09:00:00.123", "2026-12-26 00:00:00"),
        ("2026-12-26 09:00:00+09", "2026-12-26 00:00:00"),
        ("2026-12-26 00:00:00Z", "2026-12-26 00:00:00"),
        ("2026-12-26T09:00:00+09:00", "2026-12-26 00:00:00"),
        ("2026-12-25 19:00:00.0000000 -05:00", "2026-12-26 00:00:00"),
        ("2026-12-26 05:30:00 +0530", "2026-12-26 00:00:00"),
        // A date counts to the end of its day.
        ("2026-12-26", "2026-12-26 15:00:00"),
        ("20261226", "2026-12-26 15:00:00"),
    ] {
        assert_eq!(utc(text), want, "{text}");
    }
    for bad in [
        "",
        "yesterday",
        "1766700000",
        "09:00",
        "2026-12-26 09:00 JST",
    ] {
        assert_eq!(utc(bad), "-", "{bad}");
    }
}

#[test]
fn zones() {
    let at = |zone: &str| {
        moment_of("2026-07-01 12:00:00", Zone::parse(zone).unwrap())
            .unwrap()
            .format("%T")
            .to_string()
    };
    assert_eq!(at("UTC"), "12:00:00");
    assert_eq!(at("Asia/Tokyo"), "03:00:00");
    assert_eq!(at("Europe/London"), "11:00:00");
    assert_eq!(at("-5"), "17:00:00");
    for bad in ["JST+9", "Tokyo", "+25:00", "+9:99"] {
        assert!(Zone::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn rows_are_judged_against_limits_and_the_run_before() {
    let limits = Limits {
        min: Some(100),
        max: Some(2000),
        decrease: Some(30.0),
        increase: Some(50.0),
    };
    let judge = |rows, previous| judge_rows(&limits, rows, previous);
    assert!(judge(700, Some(1000)).0.is_empty());
    assert_eq!(
        judge(699, Some(1000)),
        (
            vec!["fell by more than max-decrease 30%".into()],
            "699 rows (1,000 the run before, -30.1%)".into()
        )
    );
    assert!(judge(1501, Some(1000)).0[0].contains("max-increase 50%"));
    assert!(judge(1500, Some(1000)).0.is_empty());
    assert_eq!(judge(0, None).0, ["fewer than min-rows 100"]);
    assert!(judge(2001, None).0[0].contains("max-rows 2,000"));
    assert!(judge(500, Some(0)).0.is_empty());
    assert!(judge(500, None).1.contains("no earlier count"));
}

#[test]
fn the_count_of_the_run_before() {
    let d = std::env::temp_dir().join(format!("hoppin-check-table-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(remember(&d, "k", 10, "run1").unwrap(), None);
    // Another try of the same run has the same run before.
    assert_eq!(remember(&d, "k", 11, "run1").unwrap(), None);
    assert_eq!(remember(&d, "k", 5, "run2").unwrap(), Some(11));
    assert_eq!(remember(&d, "k", 6, "run2").unwrap(), Some(11));
    assert_eq!(remember(&d, "other", 1, "run3").unwrap(), None);
    assert_eq!(remember(&d, "k", 7, "run3").unwrap(), Some(6));
    std::fs::write(d.join(".hoppin").join(STATE_FILE), "not json").unwrap();
    let e = remember(&d, "k", 1, "run4").unwrap_err();
    assert!(e.contains("delete the file"), "{e}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_query_is_wrapped_safely() {
    assert_eq!(
        count_sql(&subquery("SELECT 1 -- one ;"), None, None),
        "SELECT COUNT(*) FROM (SELECT 1 -- one\n) hoppin_check"
    );
    assert_eq!(
        count_sql("\"t\"", Some("\"at\""), None),
        "SELECT COUNT(*), MAX(\"at\") FROM \"t\""
    );
    assert_eq!(
        count_sql("t", None, Some("a = 1 OR b = 2 -- both;")),
        "SELECT COUNT(*) FROM t WHERE (a = 1 OR b = 2 -- both\n)"
    );
}
