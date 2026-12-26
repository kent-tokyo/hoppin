//! Time limits of a schedule: a run that has not finished by then is told
//! of once, while it is still going or when it ends late. A start that
//! never happened is not this: see the missed starts in [`super::tick`].

use chrono::{DateTime, Days, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::history::Store;

/// The longest "within N minutes" (a week).
const MAX_MINUTES: u32 = 7 * 24 * 60;

/// When a schedule's runs must have finished.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    /// By this time of day (`HH:MM`), the first one after the scheduled start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_by: Option<String>,
    /// Within this many minutes of starting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_minutes: Option<u32>,
}

/// Fewer past runs than this say nothing about the next one.
const ENOUGH: usize = 3;
/// How many of the newest runs show what it takes lately.
const LATELY: usize = 5;

/// How a run is expected to end, from how long the past ones took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Forecast {
    /// What a run usually takes, in milliseconds: the middle of the past
    /// ones, or of the newest when those take longer.
    pub takes: u64,
    /// Milliseconds since 1970 when the current or the next run should end.
    pub ends_at: u64,
    /// It ends after its limit.
    pub late: bool,
    /// The newest runs take half as long again as those before them.
    pub slower: bool,
}

/// `times` are those of the past runs, newest first. `started` is when the
/// run that is going started.
pub(super) fn forecast(
    s: &super::Schedule,
    times: &[u64],
    started: Option<u64>,
    now: u64,
) -> Option<Forecast> {
    if times.len() < ENOUGH || s.limit == Limit::default() {
        return None;
    }
    let lately = &times[..times.len().min(LATELY)];
    let earlier = &times[lately.len()..];
    let slower = earlier.len() >= ENOUGH
        && crate::design::median(lately) > crate::design::median(earlier) * 3 / 2;
    let takes = crate::design::median(times).max(crate::design::median(lately));
    let (at, start) = match started {
        Some(t) => (t, t),
        None if s.enabled => (s.next_at?, s.next_at?),
        None => return None,
    };
    let due = s.limit.due(at, start)?;
    let ends_at = start.saturating_add(takes).max(now);
    Some(Forecast {
        takes,
        ends_at,
        late: ends_at > due,
        slower,
    })
}

/// The last run that did not finish in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overdue {
    pub run: u64,
    /// Milliseconds since 1970 when it had to be finished.
    pub due_at: u64,
}

fn time_of_day(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

impl Limit {
    /// Reads the form's values; empty ones mean no limit.
    pub(super) fn checked(mut self) -> Result<Limit, String> {
        self.finish_by = self
            .finish_by
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        if self
            .finish_by
            .as_deref()
            .is_some_and(|t| time_of_day(t).is_none())
        {
            return Err("the time to finish by must be HH:MM".into());
        }
        if self.max_minutes.is_some_and(|m| m == 0 || m > MAX_MINUTES) {
            return Err(format!(
                "the minutes to finish within must be 1 to {MAX_MINUTES}"
            ));
        }
        Ok(self)
    }

    /// When a run started at `started` for the start scheduled at `at` has
    /// to be finished.
    pub(super) fn due(&self, at: u64, started: u64) -> Option<u64> {
        let by = self
            .finish_by
            .as_deref()
            .and_then(time_of_day)
            .and_then(|t| next_time(&Local, at, t));
        let within = self
            .max_minutes
            .map(|m| started.saturating_add(u64::from(m) * 60_000));
        by.into_iter().chain(within).min()
    }
}

/// The first `time` of day after `after`, in `zone`. A time the clock skips
/// that day counts an hour later.
fn next_time<Z: TimeZone>(zone: &Z, after: u64, time: NaiveTime) -> Option<u64> {
    let after = i64::try_from(after).ok()?;
    let day = DateTime::from_timestamp_millis(after)?
        .with_timezone(zone)
        .date_naive();
    (0..3).find_map(|n| {
        let local = day.checked_add_days(Days::new(n))?.and_time(time);
        let at = zone
            .from_local_datetime(&local)
            .earliest()
            .or_else(|| {
                zone.from_local_datetime(&(local + chrono::Duration::hours(1)))
                    .earliest()
            })?
            .timestamp_millis();
        u64::try_from(at).ok().filter(|_| at > after)
    })
}

/// A run found past its limit.
pub(super) struct Late {
    pub name: String,
    pub run: u64,
    /// How long it has run, or ran.
    pub millis: u64,
}

/// Looks at the runs whose limit has passed at `now`. Each one that did not
/// finish in time is noted on its schedule and returned once, also when two
/// servers share the history.
pub(super) async fn check(s: &Store, now: u64) -> Result<Vec<Late>, String> {
    let err = |e: sqlx::Error| e.to_string();
    let rows = sqlx::query(
        "SELECT s.id, s.name, s.due_at, s.last_run, r.started_at FROM schedules s \
         JOIN runs r ON r.id = s.last_run WHERE s.due_at <= ?",
    )
    .bind(now as i64)
    .fetch_all(&s.pool)
    .await
    .map_err(err)?;
    let mut late = Vec::new();
    for r in rows {
        let id: i64 = r.get("id");
        let run = r.get::<i64, _>("last_run") as u64;
        let due = r.get::<i64, _>("due_at") as u64;
        let started = r.get::<i64, _>("started_at") as u64;
        let answer = s.answer(run).await?;
        let ended = answer.map(|a| started.saturating_add(a.millis));
        let on_time = ended.is_some_and(|end| end <= due);
        // A run in time also ends the warning about an earlier one.
        let sql = if on_time {
            "UPDATE schedules SET due_at = NULL, overdue_run = NULL, overdue_due = NULL \
             WHERE id = ? AND due_at = ? AND last_run = ?"
        } else {
            "UPDATE schedules SET due_at = NULL, overdue_run = last_run, overdue_due = due_at \
             WHERE id = ? AND due_at = ? AND last_run = ?"
        };
        let done = sqlx::query(sql)
            .bind(id)
            .bind(due as i64)
            .bind(run as i64)
            .execute(&s.pool)
            .await
            .map_err(err)?;
        if !on_time && done.rows_affected() == 1 {
            late.push(Late {
                name: r.get("name"),
                run,
                millis: ended.unwrap_or(now).saturating_sub(started),
            });
        }
    }
    Ok(late)
}

#[cfg(test)]
mod tests {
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
}
