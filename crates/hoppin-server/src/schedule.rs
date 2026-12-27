//! Scheduled runs: `hoppin serve` runs a saved copy of a pipeline or
//! workflow every N minutes, every day, on chosen weekdays or on a day of
//! the month, by this computer's clock: at one or more times of that day, or
//! every N minutes between two times; or when a cron expression says (see
//! [`crate::cron`]).
//!
//! Schedules are kept in the history file, so they need one (not
//! `--no-history`), and they run only while `hoppin serve` runs. A
//! scheduled run has no one to type passwords: `${NAME_PASSWORD}` and the
//! other parameters come from environment variables or the defaults in the
//! pipeline. A schedule whose previous run is still going skips its turn.
//!
//! Starts missed while `hoppin serve` was stopped (or the computer slept)
//! are caught up with one run when it is back, or skipped, as the schedule
//! says; either way the schedule remembers how many starts it missed. A
//! schedule with an end time never starts a catch-up run outside its hours.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::cron::{Cron, Problem};
use crate::history::{self, Store, now_millis};
use crate::pipeline::Pipeline;
use crate::run;

mod sla;
mod tick;
mod timing;
pub use sla::{Forecast, Limit, Overdue};
pub use tick::{CatchUp, Missed, spawn, tick, tick_in};

#[cfg(test)]
use tick::claim;
#[cfg(test)]
use tick::tick_with_webhook;
pub use timing::{At, MonthOn, When, preview};
use timing::{next_millis, open_at_millis};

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
    pub catch_up: CatchUp,
    /// The starts it missed the last time `hoppin serve` was not running.
    pub missed: Option<Missed>,
    /// Turns skipped because the previous run was still going.
    pub skipped: Option<Skipped>,
    /// Its last run was cut off by a stop of `hoppin serve`.
    pub stopped: bool,
    /// When its runs must have finished.
    #[serde(flatten)]
    pub limit: Limit,
    /// The last run that did not finish in time.
    pub overdue: Option<Overdue>,
    /// How the next or the current run is expected to meet its limit.
    pub forecast: Option<Forecast>,
    /// Name and kind of what it runs.
    pub pipeline: String,
    pub kind: String,
    /// Parameters that look like passwords and have no default: they must
    /// be set as environment variables for `hoppin serve`.
    pub needs_env: Vec<String>,
    /// Problems with its timing (see [`crate::design::schedules`]).
    pub findings: Vec<hoppin_engine::design::Finding>,
}

/// Turns skipped since the schedule was last saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub count: u32,
    /// Milliseconds since 1970 of the last one.
    pub last_at: u64,
}

/// Body of `POST /api/schedules`: a new schedule (no `id`) or a change.
#[derive(Debug, Deserialize)]
pub struct ScheduleRequest {
    pub id: Option<u64>,
    pub name: String,
    pub enabled: bool,
    pub when: When,
    #[serde(default)]
    pub catch_up: CatchUp,
    #[serde(flatten)]
    pub limit: Limit,
    /// What to run; left out when changing only the timing.
    pub pipeline: Option<Pipeline>,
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
            limit: Limit {
                finish_by: r.get("finish_by"),
                max_minutes: r.get::<Option<i64>, _>("max_minutes").map(|x| x as u32),
            },
            forecast: None,
            overdue: r.get::<Option<i64>, _>("overdue_run").map(|run| Overdue {
                run: run as u64,
                due_at: r.get::<Option<i64>, _>("overdue_due").unwrap_or(0) as u64,
            }),
            catch_up: match r.get::<Option<String>, _>("catch_up").as_deref() {
                Some("skip") => CatchUp::Skip,
                _ => CatchUp::Once,
            },
            missed: r
                .get::<Option<i64>, _>("missed")
                .filter(|&n| n > 0)
                .map(|n| Missed {
                    count: n as u32,
                    first_at: r.get::<Option<i64>, _>("missed_first").unwrap_or(0) as u64,
                    last_at: r.get::<Option<i64>, _>("missed_last").unwrap_or(0) as u64,
                    run: r.get::<Option<i64>, _>("caught_up_run").map(|x| x as u64),
                }),
            skipped: r
                .get::<Option<i64>, _>("skipped")
                .filter(|&n| n > 0)
                .map(|n| Skipped {
                    count: n as u32,
                    last_at: r.get::<Option<i64>, _>("skipped_last").unwrap_or(0) as u64,
                }),
            stopped: false,
            pipeline: p.name.clone(),
            kind: if p.is_workflow() {
                "workflow"
            } else {
                "pipeline"
            }
            .into(),
            needs_env: Vec::new(),
            findings: Vec::new(),
        },
        p,
    ))
}

/// The schedules with what each runs; none when there is no history file.
pub(crate) async fn saved() -> Vec<(Schedule, Pipeline)> {
    match history::store() {
        Some(s) => all(s).await.unwrap_or_default(),
        None => Vec::new(),
    }
}

async fn all(s: &Store) -> Result<Vec<(Schedule, Pipeline)>, String> {
    let rows = sqlx::query("SELECT * FROM schedules ORDER BY id")
        .fetch_all(&s.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let read = row_to_schedule(r);
            // A schedule this release cannot read would otherwise just
            // stop running without a word.
            if read.is_none() {
                eprintln!(
                    "warning: schedule `{}` cannot be read and does not run",
                    r.get::<String, _>("name")
                );
            }
            read
        })
        .collect())
}

/// Every schedule.
pub async fn list() -> Result<Vec<Schedule>, String> {
    let store = store()?;
    let mut all = all(store).await?;
    for (s, _) in &mut all {
        if let Some(id) = s.last_run {
            s.stopped = store
                .answer(id)
                .await?
                .and_then(|a| a.problem)
                .is_some_and(|p| p.message == history::STOPPED);
        }
    }
    let past = crate::design::past_times(store).await;
    let took = crate::design::usual_times(&past);
    let now = now_millis();
    for (s, _) in &mut all {
        let running = s.last_run.filter(|&id| run::is_running(id));
        let started = match running {
            Some(id) => store.started_at(id).await?,
            None => None,
        };
        s.forecast = past
            .get(&s.name)
            .and_then(|times| sla::forecast(s, times, started, now));
    }
    let base_dir = crate::base_dir();
    tokio::task::spawn_blocking(move || {
        let mut found = crate::design::schedules(&all, &took, &base_dir, now_millis());
        all.into_iter()
            .map(|(mut s, p)| {
                s.needs_env = needs_env(&p);
                s.findings = found.remove(&s.id).unwrap_or_default();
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
    let limit = req.limit.clone().checked()?;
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
                "INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at, catch_up, finish_by, max_minutes) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(serde_json::to_string(&p).map_err(|e| e.to_string())?)
            .bind(next.map(|x| x as i64))
            .bind(now_millis() as i64)
            .bind(req.catch_up.as_str())
            .bind(&limit.finish_by)
            .bind(limit.max_minutes.map(i64::from))
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?
            .last_insert_rowid() as u64
        }
        Some(id) => {
            let done = sqlx::query(
                "UPDATE schedules SET name = ?, enabled = ?, spec = ?, next_at = ?, catch_up = ?, skipped = NULL, \
                 finish_by = ?, max_minutes = ?, overdue_run = NULL, overdue_due = NULL, \
                 due_at = CASE WHEN ? THEN due_at END WHERE id = ?",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(next.map(|x| x as i64))
            .bind(req.catch_up.as_str())
            .bind(&limit.finish_by)
            .bind(limit.max_minutes.map(i64::from))
            .bind(limit != Limit::default())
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

#[cfg(test)]
#[path = "../tests/unit/schedule_tests.rs"]
mod tests;
