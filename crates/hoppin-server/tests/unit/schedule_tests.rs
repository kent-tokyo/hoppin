use super::*;
use chrono::{FixedOffset, Utc};

fn tokyo(s: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(s).unwrap()
}

fn next(w: &When, after: &str) -> String {
    w.next_after(&tokyo(after)).unwrap().to_rfc3339()
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_missed_while_stopped_are_caught_up_once_or_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    let p = crate::pipeline::parse_text(
            "name = \"毎時\"\n[[steps]]\nname = \"行\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
             [[hops]]\nfrom = \"行\"\nto = \"出力\"\n",
        )
        .pipeline
        .unwrap();
    let now = 1_800_000_000_000u64;
    let hour = 3_600_000u64;
    let spec = serde_json::to_string(&When::Minutes { minutes: 60 }).unwrap();
    for (name, next_at, catch_up) in [
        ("取り戻す", now - 3 * hour - 60_000, "once"),
        ("飛ばす", now - 3 * hour - 60_000, "skip"),
        ("定刻", now - 10_000, "skip"),
    ] {
        sqlx::query(
            "INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at, catch_up) \
                 VALUES (?, 1, ?, ?, ?, 0, ?)",
        )
        .bind(name)
        .bind(&spec)
        .bind(serde_json::to_string(&p).unwrap())
        .bind(next_at as i64)
        .bind(catch_up)
        .execute(&st.pool)
        .await
        .unwrap();
    }
    let started = tick_in(&st, now, dir.path()).await.unwrap();
    assert_eq!(started.len(), 2, "catch-up and on time; skip waits");
    let all = all(&st).await.unwrap();
    let by = |n: &str| all.iter().find(|(s, _)| s.name == n).unwrap().0.clone();
    let caught = by("取り戻す");
    let m = caught.missed.unwrap();
    assert_eq!((m.count, m.first_at), (4, now - 3 * hour - 60_000));
    assert_eq!(m.last_at, now - 60_000);
    assert_eq!(m.run, Some(started[0]));
    assert_eq!(caught.next_at, Some(now + hour));
    let skipped = by("飛ばす");
    assert_eq!(
        skipped.missed.as_ref().map(|m| (m.count, m.run)),
        Some((4, None))
    );
    assert_eq!(skipped.last_run, None);
    let on_time = by("定刻");
    assert_eq!(on_time.missed, None);
    assert_eq!(on_time.last_run, Some(started[1]));
}

fn csv_pipeline() -> Pipeline {
    crate::pipeline::parse_text(
            "name = \"一回\"\n[[steps]]\nname = \"行\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
             [[hops]]\nfrom = \"行\"\nto = \"出力\"\n",
        )
        .pipeline
        .unwrap()
}

async fn due_schedule(st: &Store, next_at: u64) {
    sqlx::query("INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at, catch_up) VALUES ('s', 1, ?, ?, ?, 0, 'once')")
            .bind(serde_json::to_string(&When::Minutes { minutes: 60 }).unwrap())
            .bind(serde_json::to_string(&csv_pipeline()).unwrap())
            .bind(next_at as i64)
            .execute(&st.pool)
            .await
            .unwrap();
}

/// A turn that cannot be saved as taken is not started: it would start
/// again at every tick.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_cannot_be_saved_does_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    let now = 1_800_000_000_000u64;
    due_schedule(&st, now).await;
    sqlx::query("CREATE TRIGGER full BEFORE UPDATE ON schedules BEGIN SELECT RAISE(ABORT, 'disk full'); END")
            .execute(&st.pool)
            .await
            .unwrap();
    assert!(tick_in(&st, now, dir.path()).await.is_err());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!dir.path().join("out.csv").exists());
}

/// A turn that was taken is in the history before anything starts, so a
/// stop right after cannot lose it without a trace.
#[tokio::test(flavor = "multi_thread")]
async fn a_taken_turn_is_in_history_and_shows_a_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.sqlite");
    let st = Store::open(&path, 30).await.unwrap();
    let now = 1_800_000_000_000u64;
    due_schedule(&st, now).await;
    // The run row cannot be written: the turn stays due.
    sqlx::query(
        "CREATE TRIGGER full BEFORE INSERT ON runs BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .execute(&st.pool)
    .await
    .unwrap();
    assert!(tick_in(&st, now, dir.path()).await.is_err());
    let sch = all(&st).await.unwrap()[0].0.clone();
    assert_eq!((sch.next_at, sch.last_run), (Some(now), None));
    sqlx::query("DROP TRIGGER full")
        .execute(&st.pool)
        .await
        .unwrap();
    // This store is not the installed history, so the run's end is not
    // saved: as when the process stops.
    let started = tick_in(&st, now, dir.path()).await.unwrap();
    assert_eq!(all(&st).await.unwrap()[0].0.last_run, Some(started[0]));
    st.pool.close().await;
    let st = Store::open(&path, 30).await.unwrap();
    assert_eq!(st.interrupted, [(started[0], "s".to_string())]);
    let answer = st.answer(started[0]).await.unwrap().unwrap();
    assert_eq!(answer.problem.unwrap().message, crate::history::STOPPED);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_turn_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    let now = 1_800_000_000_000u64;
    due_schedule(&st, now).await;
    let p = csv_pipeline();
    let sch = all(&st).await.unwrap()[0].0.clone();
    let turn = tick::Turn {
        at: now,
        next: Some(now + 3_600_000),
        now,
        late: false,
        run: false,
        skip: true,
    };
    assert_eq!(tick::take(&st, &sch, &p, &turn).await.unwrap(), Some(None));
    let sch = all(&st).await.unwrap()[0].0.clone();
    assert_eq!(
        sch.skipped,
        Some(Skipped {
            count: 1,
            last_at: now
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_taker_gets_a_turn() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    due_schedule(&st, 1000).await;
    let id = all(&st).await.unwrap()[0].0.id;
    assert!(claim(&st.pool, id, 1000, Some(2000)).await.unwrap());
    assert!(!claim(&st.pool, id, 1000, Some(2000)).await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_schedule_sends_webhook_after_real_run() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut data = Vec::new();
        let mut buf = [0; 2048];
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0);
            data.extend_from_slice(&buf[..n]);
            if data.windows(7).any(|w| w == b"failure") {
                break;
            }
        }
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        let _ = tx.send(String::from_utf8(data).unwrap());
    });
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("history.sqlite"), 30)
        .await
        .unwrap();
    let pipeline = crate::pipeline::parse_text(
            "name = \"fails\"\n[[steps]]\nname = \"read\"\ntype = \"csv-input\"\nfile = \"missing.csv\"\n"
        ).pipeline.unwrap();
    let spec = serde_json::to_string(&When::Minutes { minutes: 60 }).unwrap();
    sqlx::query("INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at, catch_up) VALUES (?, 1, ?, ?, ?, 0, 'skip')")
            .bind("daily").bind(spec).bind(serde_json::to_string(&pipeline).unwrap()).bind(1000i64)
            .execute(&st.pool).await.unwrap();
    let started = tick_with_webhook(
        &st,
        1000,
        dir.path(),
        Some(format!("http://{address}/secret")),
    )
    .await
    .unwrap();
    assert_eq!(started.len(), 1);
    let request = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .unwrap()
        .unwrap();
    assert!(request.contains("\"status\":\"failure\""));
    assert!(request.contains(&format!("\"load_id\":\"{}\"", started[0])));
    assert!(!request.contains("missing.csv"));
}

#[test]
fn next_starts() {
    let day = When::Day {
        at: At::Time {
            time: "07:30".into(),
        },
    };
    assert_eq!(
        next(&day, "2026-12-17T06:00:00+09:00"),
        "2026-12-17T07:30:00+09:00"
    );
    assert_eq!(
        next(&day, "2026-12-17T07:30:00+09:00"),
        "2026-12-18T07:30:00+09:00"
    );
    // Thursday 17 December 2026: next Monday or Wednesday at 09:00.
    let week = When::Week {
        days: vec![1, 3],
        at: At::Time {
            time: "09:00".into(),
        },
    };
    assert_eq!(
        next(&week, "2026-12-17T10:00:00+09:00"),
        "2026-12-21T09:00:00+09:00"
    );
    assert_eq!(
        next(&week, "2026-12-21T09:00:00+09:00"),
        "2026-12-23T09:00:00+09:00"
    );
    // Day 31 in February: its last day.
    let month = When::Month {
        on: MonthOn::Day { day: 31 },
        months: vec![],
        at: At::Time {
            time: "06:00".into(),
        },
    };
    assert_eq!(
        next(&month, "2027-01-31T07:00:00+09:00"),
        "2027-02-28T06:00:00+09:00"
    );
    assert_eq!(
        next(&month, "2027-02-28T06:00:00+09:00"),
        "2027-03-31T06:00:00+09:00"
    );
    let every = When::Minutes { minutes: 30 };
    assert_eq!(
        next(&every, "2026-12-17T23:45:00+09:00"),
        "2026-12-18T00:15:00+09:00"
    );
    assert!(
        When::Day {
            at: At::Time {
                time: "7:30".into()
            },
        }
        .next_after(&Utc::now())
        .is_some()
    );
}

fn day_between(from: &str, to: &str, minutes: u32) -> When {
    When::Day {
        at: At::Between {
            from: from.into(),
            to: to.into(),
            minutes,
        },
    }
}

#[test]
fn several_times_a_day() {
    let w = When::Day {
        at: At::Times {
            times: vec!["17:00".into(), "09:00".into(), "13:00".into()],
        },
    };
    for (after, expected) in [
        ("2026-12-17T08:00:00+09:00", "2026-12-17T09:00:00+09:00"),
        ("2026-12-17T09:00:00+09:00", "2026-12-17T13:00:00+09:00"),
        ("2026-12-17T13:00:00+09:00", "2026-12-17T17:00:00+09:00"),
        ("2026-12-17T17:00:00+09:00", "2026-12-18T09:00:00+09:00"),
    ] {
        assert_eq!(next(&w, after), expected);
    }
}

#[test]
fn repeats_between_two_times() {
    let w = day_between("09:00", "18:00", 120);
    for (after, expected) in [
        ("2026-12-17T03:00:00+09:00", "2026-12-17T09:00:00+09:00"),
        ("2026-12-17T09:00:10+09:00", "2026-12-17T11:00:00+09:00"),
        // 19:00 is after the end time.
        ("2026-12-17T17:00:00+09:00", "2026-12-18T09:00:00+09:00"),
    ] {
        assert_eq!(next(&w, after), expected);
    }
    // The end time itself is a start when the interval reaches it.
    assert_eq!(
        next(
            &day_between("09:00", "18:00", 60),
            "2026-12-17T17:30:00+09:00"
        ),
        "2026-12-17T18:00:00+09:00"
    );
}

#[test]
fn hours_past_midnight_belong_to_the_day_they_start_on() {
    let between = At::Between {
        from: "22:00".into(),
        to: "02:00".into(),
        minutes: 120,
    };
    // Friday 18 December 2026 only: Saturday 00:00 and 02:00 are its.
    let week = When::Week {
        days: vec![5],
        at: between.clone(),
    };
    for (after, expected) in [
        ("2026-12-18T01:00:00+09:00", "2026-12-18T22:00:00+09:00"),
        ("2026-12-18T22:00:00+09:00", "2026-12-19T00:00:00+09:00"),
        ("2026-12-19T00:00:00+09:00", "2026-12-19T02:00:00+09:00"),
        ("2026-12-19T02:00:00+09:00", "2026-12-25T22:00:00+09:00"),
    ] {
        assert_eq!(next(&week, after), expected);
    }
    let month = When::Month {
        on: MonthOn::Day { day: 31 },
        months: vec![],
        at: between,
    };
    assert_eq!(
        next(&month, "2026-12-31T23:00:00+09:00"),
        "2027-01-01T00:00:00+09:00"
    );
    assert_eq!(
        next(&month, "2027-01-01T02:00:00+09:00"),
        "2027-01-31T22:00:00+09:00"
    );
}

fn monthly(on: MonthOn, months: &[u8]) -> When {
    When::Month {
        on,
        months: months.to_vec(),
        at: At::Time {
            time: "06:00".into(),
        },
    }
}

#[test]
fn days_of_the_month() {
    let after = "2027-01-10T00:00:00+09:00";
    for (w, expected) in [
        (
            monthly(MonthOn::Days { days: vec![25, 5] }, &[]),
            "2027-01-25",
        ),
        (
            monthly(MonthOn::Days { days: vec![5] }, &[4, 10]),
            "2027-04-05",
        ),
        (
            monthly(MonthOn::Days { days: vec![30, 31] }, &[2]),
            "2027-02-28",
        ),
        (
            monthly(
                MonthOn::Weekday {
                    week: 2,
                    weekday: 1,
                },
                &[],
            ),
            "2027-01-11",
        ),
        (
            monthly(
                MonthOn::Weekday {
                    week: -1,
                    weekday: 5,
                },
                &[],
            ),
            "2027-01-29",
        ),
        // A fifth Monday in February: 2044.
        (
            monthly(
                MonthOn::Weekday {
                    week: 5,
                    weekday: 1,
                },
                &[2],
            ),
            "2044-02-29",
        ),
    ] {
        assert_eq!(
            next(&w, after),
            format!("{expected}T06:00:00+09:00"),
            "{w:?}"
        );
    }
    assert!(
        monthly(MonthOn::Days { days: vec![] }, &[])
            .check()
            .is_err()
    );
    assert!(monthly(MonthOn::Day { day: 1 }, &[13]).check().is_err());
    assert!(
        monthly(
            MonthOn::Weekday {
                week: 0,
                weekday: 1
            },
            &[]
        )
        .check()
        .is_err()
    );
}

#[test]
fn cron_in_the_hour_that_repeats() {
    let ny: hoppin_engine::zones::Tz = "America/New_York".parse().unwrap();
    let starts = |expr: &str| {
        let w = When::Cron { expr: expr.into() };
        let mut at = DateTime::parse_from_rfc3339("2026-11-01T00:00:00-04:00")
            .unwrap()
            .with_timezone(&ny);
        (0..5)
            .map(|_| {
                at = w.next_after(&at).unwrap();
                at.format("%H:%M%:z").to_string()
            })
            .collect::<Vec<_>>()
    };
    // Every hour: 01:30 happens twice.
    assert_eq!(
        starts("30 * * * *"),
        [
            "00:30-04:00",
            "01:30-04:00",
            "01:30-05:00",
            "02:30-05:00",
            "03:30-05:00"
        ]
    );
    assert_eq!(
        starts("0,30 * * * *")[1..],
        ["01:00-04:00", "01:30-04:00", "01:00-05:00", "01:30-05:00"]
    );
    // A named hour: once a day, so the next start is on the next day.
    assert_eq!(starts("30 1 * * *")[..2], ["01:30-04:00", "01:30-05:00"]);
}

#[test]
fn cron_starts() {
    let w = When::Cron {
        expr: "30 9,17 * * MON-FRI".into(),
    };
    for (after, expected) in [
        // Friday 18 December 2026.
        ("2026-12-18T09:30:00+09:00", "2026-12-18T17:30:00+09:00"),
        ("2026-12-18T17:30:00+09:00", "2026-12-21T09:30:00+09:00"),
    ] {
        assert_eq!(next(&w, after), expected);
    }
    let every = When::Cron {
        expr: "* * * * *".into(),
    };
    assert_eq!(
        next(&every, "2026-12-31T23:59:30+09:00"),
        "2027-01-01T00:00:00+09:00"
    );
    assert_eq!(preview(&w, 1_800_000_000_000, 5).unwrap().len(), 5);
    let bad = When::Cron {
        expr: "0 25 * * *".into(),
    };
    assert_eq!(preview(&bad, 0, 5).unwrap_err().code, "cron_value");
}

#[test]
fn late_starts_run_only_within_the_hours() {
    let w = day_between("09:00", "18:00", 60);
    assert!(w.open_at(&tokyo("2026-12-17T12:34:00+09:00")));
    assert!(!w.open_at(&tokyo("2026-12-17T18:05:00+09:00")));
    assert!(!w.open_at(&tokyo("2026-12-17T08:59:00+09:00")));
    let night = day_between("22:00", "05:00", 60);
    assert!(night.open_at(&tokyo("2026-12-17T04:00:00+09:00")));
    assert!(!night.open_at(&tokyo("2026-12-17T12:00:00+09:00")));
    // No end time: any time.
    let day = When::Day {
        at: At::Time {
            time: "07:00".into(),
        },
    };
    assert!(day.open_at(&tokyo("2026-12-17T23:00:00+09:00")));
}

#[test]
fn saved_schedules_keep_their_format() {
    for text in [
        r#"{"every":"minutes","minutes":30}"#,
        r#"{"every":"day","time":"07:30"}"#,
        r#"{"every":"week","days":[1,3],"time":"09:00"}"#,
        r#"{"every":"month","day":31,"time":"06:00"}"#,
        r#"{"every":"month","days":[1,15],"months":[4,10],"time":"06:00"}"#,
        r#"{"every":"month","week":-1,"weekday":5,"times":["06:00","18:00"]}"#,
        r#"{"every":"cron","expr":"0 9 * * 1-5"}"#,
        r#"{"every":"day","times":["09:00","13:00"]}"#,
        r#"{"every":"week","days":[1],"from":"09:00","to":"18:00","minutes":60}"#,
    ] {
        let w: When = serde_json::from_str(text).unwrap();
        w.check().unwrap();
        assert_eq!(serde_json::to_string(&w).unwrap(), text);
    }
}

#[test]
fn checks_times_and_hours() {
    let times = |times: Vec<String>| When::Day {
        at: At::Times { times },
    };
    assert!(times(vec![]).check().is_err());
    assert!(times(vec!["09:00".into(); 49]).check().is_err());
    assert!(
        times(vec!["09:00".into(), "9".into()])
            .check()
            .unwrap_err()
            .contains("`9`")
    );
    let message = |w: When| w.check().unwrap_err();
    assert!(message(day_between("09:00", "18:00", 1)).contains("5 to 1440"));
    assert!(message(day_between("09:00", "09:00", 60)).contains("different times"));
    assert!(message(day_between("09:00", "24:30", 60)).contains("24:30"));
}

#[test]
fn checks_name_the_wrong_value() {
    assert!(
        When::Minutes { minutes: 1 }
            .check()
            .unwrap_err()
            .contains("5 to 1440")
    );
    assert!(
        When::Day {
            at: At::Time {
                time: "25:00".into()
            },
        }
        .check()
        .unwrap_err()
        .contains("HH:MM")
    );
    assert!(
        When::Week {
            days: vec![],
            at: At::Time {
                time: "09:00".into()
            },
        }
        .check()
        .is_err()
    );
    assert!(
        When::Week {
            days: vec![8],
            at: At::Time {
                time: "09:00".into()
            },
        }
        .check()
        .is_err()
    );
    assert!(
        When::Month {
            on: MonthOn::Day { day: 0 },
            months: vec![],
            at: At::Time {
                time: "09:00".into()
            },
        }
        .check()
        .is_err()
    );
    assert!(
        When::Month {
            on: MonthOn::Day { day: 31 },
            months: vec![],
            at: At::Time {
                time: "09:00".into()
            },
        }
        .check()
        .is_ok()
    );
}

#[test]
fn password_parameters_without_a_value_are_named() {
    let p = Pipeline {
        parameters: vec![
            ("DB_URL".into(), "postgres://app:${DB_PASSWORD}@db/x".into()),
            ("DB_PASSWORD".into(), String::new()),
            ("YM".into(), String::new()),
        ],
        ..Pipeline::default()
    };
    assert_eq!(needs_env(&p), ["DB_PASSWORD"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_past_its_limit_is_told_of_once_and_cleared_by_one_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    sqlx::query(
            "INSERT INTO schedules (name, enabled, spec, pipeline, created_at) VALUES ('s', 0, ?, '{}', 0)",
        )
        .bind(serde_json::to_string(&When::Minutes { minutes: 60 }).unwrap())
        .execute(&st.pool)
        .await
        .unwrap();
    // Run 1 is still going; its limit was at 2000.
    let watch = async |run: i64, answer: Option<&str>, due: i64| {
        sqlx::query(
            "INSERT INTO runs (id, name, kind, started_at, steps, version, pipeline, answer) \
                 VALUES (?, 'p', 'pipeline', 1000, 1, 'v', '{}', ?)",
        )
        .bind(run)
        .bind(answer)
        .execute(&st.pool)
        .await
        .unwrap();
        sqlx::query("UPDATE schedules SET last_run = ?, due_at = ?")
            .bind(run)
            .bind(due)
            .execute(&st.pool)
            .await
            .unwrap();
    };
    let row = async || {
        sqlx::query("SELECT due_at, overdue_run FROM schedules")
            .fetch_one(&st.pool)
            .await
            .map(|r| {
                (
                    r.get::<Option<i64>, _>("due_at"),
                    r.get::<Option<i64>, _>("overdue_run"),
                )
            })
            .unwrap()
    };
    watch(1, None, 2000).await;
    assert!(sla::check(&st, 1999).await.unwrap().is_empty());
    let late = sla::check(&st, 5000).await.unwrap();
    assert_eq!((late.len(), late[0].run, late[0].millis), (1, 1, 4000));
    assert_eq!(row().await, (None, Some(1)));
    assert!(sla::check(&st, 9000).await.unwrap().is_empty(), "once");
    let done = serde_json::to_string(&crate::run::RunAnswer {
        millis: 500,
        ..Default::default()
    })
    .unwrap();
    watch(2, Some(&done), 2000).await;
    assert!(sla::check(&st, 5000).await.unwrap().is_empty());
    assert_eq!(row().await, (None, None));
}
