//! Scheduled runs: `hoppin serve` runs a saved copy of a pipeline or
//! workflow every N minutes, every day, on chosen weekdays or on a day of
//! the month, at a time of this computer's clock.
//!
//! Schedules are kept in the history file, so they need one (not
//! `--no-history`), and they run only while `hoppin serve` runs. A
//! scheduled run has no one to type passwords: `${NAME_PASSWORD}` and the
//! other parameters come from environment variables or the defaults in the
//! pipeline. A schedule whose previous run is still going skips its turn.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::history::{self, Store, now_millis};
use crate::pipeline::Pipeline;
use crate::run;

/// When a schedule runs. Times are `HH:MM` on this computer's clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "kebab-case")]
pub enum When {
    /// Every `minutes` minutes (5 to 1440), counted from the last start.
    Minutes { minutes: u32 },
    /// Every day at `time`.
    Day { time: String },
    /// On `days` (1 Monday … 7 Sunday) at `time`.
    Week { days: Vec<u8>, time: String },
    /// On `day` of each month (1–31; a shorter month: its last day) at
    /// `time`.
    Month { day: u8, time: String },
}

/// A schedule as listed (`GET /api/schedules`).
#[derive(Debug, Clone, Serialize)]
pub struct Schedule {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub when: When,
    /// Milliseconds since 1970 of the next start (none when off).
    pub next_at: Option<u64>,
    /// The run it started last.
    pub last_run: Option<u64>,
    /// Name and kind of what it runs.
    pub pipeline: String,
    pub kind: String,
    /// Parameters that look like passwords and have no default: they must
    /// be set as environment variables for `hoppin serve`.
    pub needs_env: Vec<String>,
}

/// Body of `POST /api/schedules`: a new schedule (no `id`) or a change.
#[derive(Debug, Deserialize)]
pub struct ScheduleRequest {
    pub id: Option<u64>,
    pub name: String,
    pub enabled: bool,
    pub when: When,
    /// What to run; left out when changing only the timing.
    pub pipeline: Option<Pipeline>,
}

fn time_of(s: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| format!("invalid time `{s}`: use HH:MM, like 07:30"))
}

impl When {
    /// Checks the values; the message says which one is wrong.
    pub fn check(&self) -> Result<(), String> {
        match self {
            When::Minutes { minutes } if !(5..=1440).contains(minutes) => {
                Err(format!("every {minutes} minutes: use 5 to 1440"))
            }
            When::Minutes { .. } => Ok(()),
            When::Day { time } => time_of(time).map(|_| ()),
            When::Week { days, time } => {
                if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                    return Err("choose at least one day of the week".into());
                }
                time_of(time).map(|_| ())
            }
            When::Month { day, time } => {
                if !(1..=31).contains(day) {
                    return Err(format!("day {day} of the month: use 1 to 31"));
                }
                time_of(time).map(|_| ())
            }
        }
    }

    /// The first start after `after`.
    pub fn next_after<Tz: TimeZone>(&self, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        let tz = after.timezone();
        // `date` at `time`, or the first valid minute after it (a clock
        // change can skip a local time).
        let at = |date: chrono::NaiveDate, time: NaiveTime| -> Option<DateTime<Tz>> {
            let mut dt = date.and_time(time);
            for _ in 0..180 {
                if let Some(x) = tz.from_local_datetime(&dt).earliest() {
                    return Some(x);
                }
                dt += chrono::Duration::minutes(1);
            }
            None
        };
        let today = after.date_naive();
        match self {
            When::Minutes { minutes } => {
                Some(after.clone() + chrono::Duration::minutes(i64::from(*minutes)))
            }
            When::Day { time } => {
                let t = time_of(time).ok()?;
                (0..3u64)
                    .filter_map(|d| at(today.checked_add_days(Days::new(d))?, t))
                    .find(|x| x > after)
            }
            When::Week { days, time } => {
                let t = time_of(time).ok()?;
                (0..9u64)
                    .filter_map(|d| today.checked_add_days(Days::new(d)))
                    .filter(|date| days.contains(&(date.weekday().number_from_monday() as u8)))
                    .filter_map(|date| at(date, t))
                    .find(|x| x > after)
            }
            When::Month { day, time } => {
                let t = time_of(time).ok()?;
                let first = today.with_day(1)?;
                (0..14u32)
                    .filter_map(|m| first.checked_add_months(Months::new(m)))
                    .filter_map(|month| {
                        // The day, or the month's last day.
                        let last = month.checked_add_months(Months::new(1))?.pred_opt()?.day();
                        month.with_day(u32::from(*day).min(last))
                    })
                    .filter_map(|date| at(date, t))
                    .find(|x| x > after)
            }
        }
    }
}

fn next_millis(when: &When, after_ms: u64) -> Option<u64> {
    let after = Local.timestamp_millis_opt(after_ms as i64).single()?;
    when.next_after(&after).map(|x| x.timestamp_millis() as u64)
}

/// Passwords a scheduled run cannot get: password-like names given
/// neither as environment variables nor in the credential store. May block.
fn needs_env(p: &Pipeline) -> Vec<String> {
    let have = crate::secret::fill(p, &[]);
    crate::secret::wanted(p)
        .into_iter()
        .filter(|k| std::env::var_os(k).is_none() && !have.iter().any(|(n, _)| n == k))
        .collect()
}

fn store() -> Result<&'static Store, String> {
    history::store().ok_or_else(|| {
        "schedules are kept in the run history file; start hoppin serve without --no-history"
            .to_string()
    })
}

fn row_to_schedule(r: &sqlx::sqlite::SqliteRow) -> Option<(Schedule, Pipeline)> {
    let when: When = serde_json::from_str(&r.get::<String, _>("spec")).ok()?;
    let p: Pipeline = serde_json::from_str(&r.get::<String, _>("pipeline")).ok()?;
    Some((
        Schedule {
            id: r.get::<i64, _>("id") as u64,
            name: r.get("name"),
            enabled: r.get::<i64, _>("enabled") != 0,
            when,
            next_at: r.get::<Option<i64>, _>("next_at").map(|x| x as u64),
            last_run: r.get::<Option<i64>, _>("last_run").map(|x| x as u64),
            pipeline: p.name.clone(),
            kind: if p.is_workflow() {
                "workflow"
            } else {
                "pipeline"
            }
            .into(),
            needs_env: Vec::new(),
        },
        p,
    ))
}

async fn all(s: &Store) -> Result<Vec<(Schedule, Pipeline)>, String> {
    let rows = sqlx::query("SELECT * FROM schedules ORDER BY id")
        .fetch_all(&s.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.iter().filter_map(row_to_schedule).collect())
}

/// Every schedule.
pub async fn list() -> Result<Vec<Schedule>, String> {
    let all = all(store()?).await?;
    tokio::task::spawn_blocking(move || {
        all.into_iter()
            .map(|(mut s, p)| {
                s.needs_env = needs_env(&p);
                s
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// The pipeline schedule `id` runs.
pub async fn pipeline(id: u64) -> Result<Option<Pipeline>, String> {
    Ok(all(store()?)
        .await?
        .into_iter()
        .find(|(s, _)| s.id == id)
        .map(|(_, p)| p))
}

/// Adds or changes a schedule.
pub async fn save(req: ScheduleRequest) -> Result<Schedule, String> {
    let s = store()?;
    req.when.check()?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err("give the schedule a name".into());
    }
    let next = if req.enabled {
        next_millis(&req.when, now_millis())
    } else {
        None
    };
    let spec = serde_json::to_string(&req.when).map_err(|e| e.to_string())?;
    let kept = req.pipeline.as_ref().map(history::without_passwords);
    let id = match req.id {
        None => {
            let p = kept.ok_or("a new schedule needs the pipeline it runs")?;
            sqlx::query(
                "INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(serde_json::to_string(&p).map_err(|e| e.to_string())?)
            .bind(next.map(|x| x as i64))
            .bind(now_millis() as i64)
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?
            .last_insert_rowid() as u64
        }
        Some(id) => {
            let done = sqlx::query(
                "UPDATE schedules SET name = ?, enabled = ?, spec = ?, next_at = ? WHERE id = ?",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(next.map(|x| x as i64))
            .bind(id as i64)
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?;
            if done.rows_affected() == 0 {
                return Err(format!("no schedule {id}"));
            }
            if let Some(p) = kept {
                sqlx::query("UPDATE schedules SET pipeline = ? WHERE id = ?")
                    .bind(serde_json::to_string(&p).map_err(|e| e.to_string())?)
                    .bind(id as i64)
                    .execute(&s.pool)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            id
        }
    };
    list()
        .await?
        .into_iter()
        .find(|x| x.id == id)
        .ok_or_else(|| format!("no schedule {id}"))
}

/// Deletes schedule `id`; false if there was none.
pub async fn delete(id: u64) -> Result<bool, String> {
    let r = sqlx::query("DELETE FROM schedules WHERE id = ?")
        .bind(id as i64)
        .execute(&store()?.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.rows_affected() > 0)
}

/// Starts every schedule that is due at `now`; returns the runs started.
pub async fn tick(now: u64, base_dir: &std::path::Path) -> Result<Vec<u64>, String> {
    let s = store()?;
    let mut started = Vec::new();
    for (sch, p) in all(s).await? {
        let Some(at) = sch.next_at.filter(|&at| sch.enabled && at <= now) else {
            continue;
        };
        let busy = sch.last_run.is_some_and(run::is_running);
        let next = next_millis(&sch.when, now.max(at));
        let mut last = sch.last_run;
        if !busy {
            let id = run::start_triggered(p, base_dir.to_path_buf(), sch.name.clone()).await;
            started.push(id);
            last = Some(id);
        }
        sqlx::query("UPDATE schedules SET next_at = ?, last_run = ? WHERE id = ?")
            .bind(next.map(|x| x as i64))
            .bind(last.map(|x| x as i64))
            .bind(sch.id as i64)
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(started)
}

/// Checks the schedules every 15 seconds while `hoppin serve` runs.
pub fn spawn(base_dir: PathBuf) {
    tokio::spawn(async move {
        loop {
            if history::store().is_some() {
                let _ = tick(now_millis(), &base_dir).await;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};

    fn tokyo(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }

    fn next(w: &When, after: &str) -> String {
        w.next_after(&tokyo(after)).unwrap().to_rfc3339()
    }

    #[test]
    fn next_starts() {
        let day = When::Day {
            time: "07:30".into(),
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
            time: "09:00".into(),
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
            day: 31,
            time: "06:00".into(),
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
                time: "7:30".into()
            }
            .next_after(&Utc::now())
            .is_some()
        );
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
                time: "25:00".into()
            }
            .check()
            .unwrap_err()
            .contains("HH:MM")
        );
        assert!(
            When::Week {
                days: vec![],
                time: "09:00".into()
            }
            .check()
            .is_err()
        );
        assert!(
            When::Week {
                days: vec![8],
                time: "09:00".into()
            }
            .check()
            .is_err()
        );
        assert!(
            When::Month {
                day: 0,
                time: "09:00".into()
            }
            .check()
            .is_err()
        );
        assert!(
            When::Month {
                day: 31,
                time: "09:00".into()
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
}
