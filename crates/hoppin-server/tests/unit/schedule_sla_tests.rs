use super::*;
use chrono::FixedOffset;

fn millis(s: &str) -> u64 {
    DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis() as u64
}

#[test]
fn finish_by_is_the_first_such_time_after_the_scheduled_start() {
    let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
    let at = millis("2026-12-25T23:30:00+09:00");
    for (time, want) in [
        ("23:45", "2026-12-25T23:45:00+09:00"),
        ("06:00", "2026-12-26T06:00:00+09:00"),
        ("23:30", "2026-12-26T23:30:00+09:00"),
    ] {
        let got = next_time(&tokyo, at, time_of_day(time).unwrap());
        assert_eq!(got, Some(millis(want)), "{time}");
    }
}

#[test]
fn the_earlier_limit_counts_and_bad_ones_are_refused() {
    let within = Limit {
        finish_by: Some(" ".into()),
        max_minutes: Some(10),
    }
    .checked()
    .unwrap();
    assert_eq!(within.finish_by, None);
    assert_eq!(within.due(0, 1_000), Some(601_000));
    assert_eq!(Limit::default().due(0, 0), None);
    for bad in [
        (Some("25:00"), None),
        (None, Some(0)),
        (None, Some(MAX_MINUTES + 1)),
    ] {
        let limit = Limit {
            finish_by: bad.0.map(String::from),
            max_minutes: bad.1,
        };
        assert!(limit.checked().is_err(), "{bad:?}");
    }
}

#[test]
fn the_past_runs_say_whether_the_next_one_will_be_late() {
    let schedule = |minutes| super::super::Schedule {
        limit: Limit {
            finish_by: None,
            max_minutes: minutes,
        },
        enabled: true,
        next_at: Some(1_000_000),
        ..blank()
    };
    let times = [50_000, 61_000, 62_000];
    let f = forecast(&schedule(Some(1)), &times, None, 0).unwrap();
    assert_eq!((f.takes, f.ends_at, f.late), (61_000, 1_061_000, true));
    assert!(!forecast(&schedule(Some(2)), &times, None, 0).unwrap().late);
    // A run going longer than usual ends no earlier than now.
    let f = forecast(&schedule(Some(2)), &times, Some(0), 500_000).unwrap();
    assert_eq!((f.ends_at, f.late), (500_000, true));
    assert!(forecast(&schedule(None), &times, None, 0).is_none());
    assert!(forecast(&schedule(Some(1)), &times[..2], None, 0).is_none());
    let slowing = [90, 90, 90, 90, 90, 40, 40, 40].map(|s| s * 1000);
    assert!(
        forecast(&schedule(Some(5)), &slowing, None, 0)
            .unwrap()
            .slower
    );
}

fn blank() -> super::super::Schedule {
    super::super::Schedule {
        id: 1,
        name: "s".into(),
        enabled: false,
        when: super::super::When::Minutes { minutes: 60 },
        next_at: None,
        last_run: None,
        catch_up: super::super::CatchUp::Once,
        missed: None,
        skipped: None,
        stopped: false,
        limit: Limit::default(),
        overdue: None,
        forecast: None,
        pipeline: String::new(),
        kind: "pipeline".into(),
        needs_env: Vec::new(),
        findings: Vec::new(),
    }
}
