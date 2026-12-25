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

/// When a schedule runs. Times are `HH:MM` on this computer's clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "kebab-case")]
pub enum When {
    /// Every `minutes` minutes (5 to 1440), counted from the last start.
    Minutes { minutes: u32 },
    /// Every day.
    Day {
        #[serde(flatten)]
        at: At,
    },
    /// On `days` (1 Monday … 7 Sunday).
    Week {
        days: Vec<u8>,
        #[serde(flatten)]
        at: At,
    },
    /// On days of each month, or of the months listed.
    Month {
        #[serde(flatten)]
        on: MonthOn,
        /// 1 to 12; empty: every month.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        months: Vec<u8>,
        #[serde(flatten)]
        at: At,
    },
    /// When the cron expression `expr` says.
    Cron { expr: String },
}

/// The days of a month a schedule runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MonthOn {
    /// The `week`th (1–5, or -1: the last) `weekday` (1 Monday … 7 Sunday).
    Weekday { week: i8, weekday: u8 },
    /// Each of `days` (1–31; a shorter month: its last day).
    Days { days: Vec<u8> },
    /// On `day` (1–31; a shorter month: its last day).
    Day { day: u8 },
}

impl MonthOn {
    fn check(&self) -> Result<(), String> {
        let day_ok = |d: u8| {
            if (1..=31).contains(&d) {
                Ok(())
            } else {
                Err(format!("day {d} of the month: use 1 to 31"))
            }
        };
        match self {
            MonthOn::Day { day } => day_ok(*day),
            MonthOn::Days { days } if days.is_empty() => {
                Err("choose at least one day of the month".into())
            }
            MonthOn::Days { days } => days.iter().try_for_each(|&d| day_ok(d)),
            MonthOn::Weekday { week, weekday } => {
                if !matches!(week, -1 | 1..=5) {
                    Err(format!("week {week}: use 1 to 5, or -1 for the last"))
                } else if !(1..=7).contains(weekday) {
                    Err(format!("weekday {weekday}: use 1 (Monday) to 7 (Sunday)"))
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The days it names in the month starting on `first`, in order.
    fn in_month(&self, first: NaiveDate) -> Vec<NaiveDate> {
        let Some(last) = first
            .checked_add_months(Months::new(1))
            .and_then(|d| d.pred_opt())
            .map(|d| d.day())
        else {
            return Vec::new();
        };
        let mut days: Vec<u32> = match self {
            MonthOn::Day { day } => vec![u32::from(*day).min(last)],
            MonthOn::Days { days } => days.iter().map(|&d| u32::from(d).min(last)).collect(),
            MonthOn::Weekday { week, weekday } => {
                let matching: Vec<u32> = (1..=last)
                    .filter(|&d| {
                        first.with_day(d).is_some_and(|x| {
                            x.weekday().number_from_monday() == u32::from(*weekday)
                        })
                    })
                    .collect();
                let found = if *week < 0 {
                    matching.last()
                } else {
                    matching.get((*week as usize).saturating_sub(1))
                };
                found.copied().into_iter().collect()
            }
        };
        days.sort_unstable();
        days.dedup();
        days.into_iter().filter_map(|d| first.with_day(d)).collect()
    }
}

/// The starts within a day a schedule runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum At {
    /// At `from`, then every `minutes` minutes (5 to 1440) up to and
    /// including `to`. A `to` earlier than `from` is on the next day.
    Between {
        from: String,
        to: String,
        minutes: u32,
    },
    /// At each of `times`.
    Times { times: Vec<String> },
    /// At `time`.
    Time { time: String },
}

/// The most times of day one schedule may list.
const MAX_TIMES: usize = 48;

impl At {
    fn check(&self) -> Result<(), String> {
        match self {
            At::Time { time } => time_of(time).map(|_| ()),
            At::Times { times } => {
                if times.is_empty() || times.len() > MAX_TIMES {
                    return Err(format!("give 1 to {MAX_TIMES} times of day, like 09:00"));
                }
                times.iter().try_for_each(|t| time_of(t).map(|_| ()))
            }
            At::Between { from, to, minutes } => {
                check_minutes(*minutes)?;
                if time_of(from)? == time_of(to)? {
                    return Err(format!(
                        "the start and end times are both {from}: use different times, like 09:00 to 18:00 (all day: 00:00 to 23:59)"
                    ));
                }
                Ok(())
            }
        }
    }

    /// The first and last minute of the hours it repeats in, counted from
    /// midnight of the day it starts on (past 1440: the next day).
    fn hours(&self) -> Option<(u32, u32)> {
        let At::Between { from, to, .. } = self else {
            return None;
        };
        let (from, to) = (minute_of(from)?, minute_of(to)?);
        Some((from, if to < from { to + DAY_MINUTES } else { to }))
    }

    /// The starts in order, as minutes from midnight of the day they belong
    /// to (past 1440: the next day). Empty when a value is invalid.
    fn starts(&self) -> Vec<u32> {
        match self {
            At::Time { time } => minute_of(time).into_iter().collect(),
            At::Times { times } => {
                let mut all: Vec<u32> = times.iter().filter_map(|t| minute_of(t)).collect();
                all.sort_unstable();
                all.dedup();
                all
            }
            At::Between { minutes, .. } => match self.hours() {
                Some((from, to)) if *minutes > 0 => {
                    (from..=to).step_by(*minutes as usize).collect()
                }
                _ => Vec::new(),
            },
        }
    }
}

const DAY_MINUTES: u32 = 24 * 60;

fn minute_of(time: &str) -> Option<u32> {
    let t = time_of(time).ok()?;
    Some(t.hour() * 60 + t.minute())
}

fn check_minutes(minutes: u32) -> Result<(), String> {
    if (5..=DAY_MINUTES).contains(&minutes) {
        Ok(())
    } else {
        Err(format!("every {minutes} minutes: use 5 to 1440"))
    }
}

/// `minute` minutes after midnight of `date`, or the first valid minute
/// after it (a clock change can skip a local time).
fn local<Tz: TimeZone>(tz: &Tz, date: NaiveDate, minute: u32) -> Option<DateTime<Tz>> {
    let date = date.checked_add_days(Days::new(u64::from(minute / DAY_MINUTES)))?;
    let minute = minute % DAY_MINUTES;
    let mut dt = date.and_hms_opt(minute / 60, minute % 60, 0)?;
    for _ in 0..180 {
        if let Some(x) = tz.from_local_datetime(&dt).earliest() {
            return Some(x);
        }
        dt += chrono::Duration::minutes(1);
    }
    None
}

/// What a schedule does about starts missed while `hoppin serve` was not
/// running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatchUp {
    /// Run once when `hoppin serve` is back, however many were missed
    /// (not after the end time of a schedule that has one).
    #[default]
    Once,
    /// Wait for the next start.
    Skip,
}

impl CatchUp {
    fn as_str(self) -> &'static str {
        match self {
            CatchUp::Once => "once",
            CatchUp::Skip => "skip",
        }
    }
}

/// Starts a schedule missed the last time it was late.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missed {
    pub count: u32,
    /// Milliseconds since 1970 of the first and the last start missed.
    pub first_at: u64,
    pub last_at: u64,
    /// The run that caught up (none: skipped, outside the schedule's hours,
    /// or the previous run was still going).
    pub run: Option<u64>,
}

/// A start counts as missed when it comes this late (the schedules are
/// checked every 15 seconds).
const GRACE_MS: u64 = 2 * 60 * 1000;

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
    /// Name and kind of what it runs.
    pub pipeline: String,
    pub kind: String,
    /// Parameters that look like passwords and have no default: they must
    /// be set as environment variables for `hoppin serve`.
    pub needs_env: Vec<String>,
    /// Problems with its timing (see [`crate::design::schedules`]).
    pub findings: Vec<hoppin_engine::design::Finding>,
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
    /// What to run; left out when changing only the timing.
    pub pipeline: Option<Pipeline>,
}

fn time_of(s: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| format!("invalid time `{s}`: use HH:MM, like 07:30"))
}

/// How far ahead a start is looked for, in days: a fifth Sunday in February
/// comes once in 28 years.
const HORIZON_DAYS: u32 = 29 * 366;

impl When {
    /// Checks the values; the message says which one is wrong.
    pub fn check(&self) -> Result<(), String> {
        match self {
            When::Minutes { minutes } => check_minutes(*minutes),
            When::Day { at } => at.check(),
            When::Week { days, at } => {
                if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                    return Err("choose at least one day of the week".into());
                }
                at.check()
            }
            When::Month { on, months, at } => {
                on.check()?;
                if months.iter().any(|m| !(1..=12).contains(m)) {
                    return Err("months are 1 to 12".into());
                }
                at.check()?;
                if self.next_after(&Local::now()).is_none() {
                    return Err("this never runs: the chosen months have no such day".into());
                }
                Ok(())
            }
            When::Cron { expr } => Cron::parse(expr).map(|_| ()).map_err(|p| p.message),
        }
    }

    fn at(&self) -> Option<&At> {
        match self {
            When::Minutes { .. } | When::Cron { .. } => None,
            When::Day { at } | When::Week { at, .. } | When::Month { at, .. } => Some(at),
        }
    }

    /// The days it runs on, in order, from the day before `today` (whose
    /// hours can go past midnight) on. Not for cron expressions.
    fn dates<'a>(&'a self, today: NaiveDate) -> Box<dyn Iterator<Item = NaiveDate> + 'a> {
        let Some(yesterday) = today.pred_opt() else {
            return Box::new(std::iter::empty());
        };
        let days = (0..HORIZON_DAYS)
            .filter_map(move |d| yesterday.checked_add_days(Days::new(u64::from(d))));
        match self {
            When::Minutes { .. } | When::Cron { .. } => Box::new(std::iter::empty()),
            When::Day { .. } => Box::new(days),
            When::Week { days: chosen, .. } => {
                Box::new(days.filter(move |date| {
                    chosen.contains(&(date.weekday().number_from_monday() as u8))
                }))
            }
            When::Month { on, months, .. } => Box::new(
                (0..HORIZON_DAYS / 30)
                    .filter_map(move |m| yesterday.with_day(1)?.checked_add_months(Months::new(m)))
                    .filter(move |first| {
                        months.is_empty() || months.contains(&(first.month() as u8))
                    })
                    .flat_map(move |first| on.in_month(first))
                    .filter(move |date| *date >= yesterday),
            ),
        }
    }

    /// The first start after `after`.
    pub fn next_after<Tz: TimeZone>(&self, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        let today = after.date_naive();
        match self {
            When::Minutes { minutes } => {
                Some(after.clone() + chrono::Duration::minutes(i64::from(*minutes)))
            }
            When::Cron { expr } => {
                let cron = Cron::parse(expr).ok()?;
                let dates = (0..HORIZON_DAYS)
                    .filter_map(|d| today.checked_add_days(Days::new(u64::from(d))))
                    .filter(|date| cron.matches(*date));
                first_start(dates, &cron.times, after)
            }
            _ => first_start(self.dates(today), &self.at()?.starts(), after),
        }
    }

    /// Whether a late start may still run at `now`: always, unless the
    /// schedule has hours and `now` is outside them.
    fn open_at<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> bool {
        let Some((from, to)) = self.at().and_then(At::hours) else {
            return true;
        };
        let tz = now.timezone();
        let today = now.date_naive();
        self.dates(today)
            .take_while(|date| *date <= today)
            .any(|date| {
                local(&tz, date, from).is_some_and(|x| x <= *now)
                    && local(&tz, date, to).is_some_and(|x| *now <= x)
            })
    }
}

/// The first of `times` (minutes of the day) on `dates` that is after
/// `after`.
fn first_start<Tz: TimeZone>(
    dates: impl Iterator<Item = NaiveDate>,
    times: &[u32],
    after: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    if times.is_empty() {
        return None;
    }
    let tz = after.timezone();
    // Local times well before `after` need no time zone lookup.
    let floor = after.naive_local() - chrono::Duration::hours(3);
    for date in dates {
        let midnight = date.and_time(NaiveTime::MIN);
        let skip = (floor - midnight).num_minutes();
        let from = times.partition_point(|&m| i64::from(m) < skip);
        let found = times[from..]
            .iter()
            .filter_map(|&m| local(&tz, date, m))
            .find(|x| x > after);
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The next `count` starts of `when` after `now`, in milliseconds since 1970.
pub fn preview(when: &When, now: u64, count: usize) -> Result<Vec<u64>, Problem> {
    if let When::Cron { expr } = when {
        Cron::parse(expr)?;
    }
    when.check()
        .map_err(|m| Problem::new("sch_invalid", &[("message", &m)], m.clone()))?;
    let mut starts = Vec::new();
    let mut at = now;
    while starts.len() < count {
        let Some(next) = next_millis(when, at).filter(|&n| n > at) else {
            break;
        };
        starts.push(next);
        at = next;
    }
    Ok(starts)
}

fn next_millis(when: &When, after_ms: u64) -> Option<u64> {
    let after = Local.timestamp_millis_opt(after_ms as i64).single()?;
    when.next_after(&after).map(|x| x.timestamp_millis() as u64)
}

fn open_at_millis(when: &When, now_ms: u64) -> bool {
    Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .is_none_or(|now| when.open_at(&now))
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

async fn all(s: &Store) -> Result<Vec<(Schedule, Pipeline)>, String> {
    let rows = sqlx::query("SELECT * FROM schedules ORDER BY id")
        .fetch_all(&s.pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.iter().filter_map(row_to_schedule).collect())
}

/// Every schedule.
pub async fn list() -> Result<Vec<Schedule>, String> {
    let store = store()?;
    let all = all(store).await?;
    let took = crate::design::run_times(store).await;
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
                "INSERT INTO schedules (name, enabled, spec, pipeline, next_at, created_at, catch_up) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(serde_json::to_string(&p).map_err(|e| e.to_string())?)
            .bind(next.map(|x| x as i64))
            .bind(now_millis() as i64)
            .bind(req.catch_up.as_str())
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?
            .last_insert_rowid() as u64
        }
        Some(id) => {
            let done = sqlx::query(
                "UPDATE schedules SET name = ?, enabled = ?, spec = ?, next_at = ?, catch_up = ? WHERE id = ?",
            )
            .bind(&name)
            .bind(i64::from(req.enabled))
            .bind(&spec)
            .bind(next.map(|x| x as i64))
            .bind(req.catch_up.as_str())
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
    tick_in(store()?, now, base_dir).await
}

/// The starts of `when` from `first` up to `now`: how many, and the last.
fn missed_starts(when: &When, first: u64, now: u64) -> (u32, u64) {
    let (mut count, mut last, mut at) = (0u32, first, Some(first));
    while let Some(t) = at.filter(|&t| t <= now) {
        count += 1;
        last = t;
        if count >= 100_000 {
            break;
        }
        at = next_millis(when, t).filter(|&n| n > t);
    }
    (count, last)
}

/// [`tick`] with the schedules in `s`.
pub async fn tick_in(s: &Store, now: u64, base_dir: &std::path::Path) -> Result<Vec<u64>, String> {
    let webhook = std::env::var(crate::schedule_notify::ENV_NAME)
        .ok()
        .filter(|url| !url.trim().is_empty());
    tick_with_webhook(s, now, base_dir, webhook).await
}

async fn tick_with_webhook(
    s: &Store,
    now: u64,
    base_dir: &std::path::Path,
    webhook: Option<String>,
) -> Result<Vec<u64>, String> {
    let mut started = Vec::new();
    for (sch, p) in all(s).await? {
        let Some(at) = sch.next_at.filter(|&at| sch.enabled && at <= now) else {
            continue;
        };
        let busy = sch.last_run.is_some_and(run::is_running);
        let next = next_millis(&sch.when, now.max(at));
        let late = now.saturating_sub(at) > GRACE_MS;
        let mut last = sch.last_run;
        let mut ran = None;
        let catch_up = sch.catch_up == CatchUp::Once && open_at_millis(&sch.when, now);
        if !busy && (!late || catch_up) {
            let id = if let Some(url) = webhook.clone() {
                let (id, completion) =
                    run::start_scheduled(p, base_dir.to_path_buf(), sch.name.clone()).await;
                crate::schedule_notify::watch(sch.name.clone(), id, url, completion);
                id
            } else {
                run::start_triggered(p, base_dir.to_path_buf(), sch.name.clone()).await
            };
            started.push(id);
            last = Some(id);
            ran = Some(id);
        }
        sqlx::query("UPDATE schedules SET next_at = ?, last_run = ? WHERE id = ?")
            .bind(next.map(|x| x as i64))
            .bind(last.map(|x| x as i64))
            .bind(sch.id as i64)
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?;
        if late {
            let (count, last_at) = missed_starts(&sch.when, at, now);
            sqlx::query(
                "UPDATE schedules SET missed = ?, missed_first = ?, missed_last = ?, caught_up_run = ? WHERE id = ?",
            )
            .bind(i64::from(count))
            .bind(at as i64)
            .bind(last_at as i64)
            .bind(ran.map(|x| x as i64))
            .bind(sch.id as i64)
            .execute(&s.pool)
            .await
            .map_err(|e| e.to_string())?;
        }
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
}
