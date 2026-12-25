//! Starting the runs that are due, and what to do about missed ones.

use super::*;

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
    pub(super) fn as_str(self) -> &'static str {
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
pub(super) const GRACE_MS: u64 = 2 * 60 * 1000;

/// Starts every schedule that is due at `now`; returns the runs started.
pub async fn tick(now: u64, base_dir: &std::path::Path) -> Result<Vec<u64>, String> {
    tick_in(store()?, now, base_dir).await
}

/// The starts of `when` from `first` up to `now`: how many, and the last.
pub(super) fn missed_starts(when: &When, first: u64, now: u64) -> (u32, u64) {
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

/// Moves schedule `id` from the start at `at` on to `next`. False when
/// someone else has moved it: another `hoppin serve` took this start, or the
/// schedule was changed.
pub(super) async fn claim(s: &Store, id: u64, at: u64, next: Option<u64>) -> Result<bool, String> {
    let done = sqlx::query(
        "UPDATE schedules SET next_at = ? WHERE id = ? AND next_at = ? AND enabled = 1",
    )
    .bind(next.map(|x| x as i64))
    .bind(id as i64)
    .bind(at as i64)
    .execute(&s.pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() == 1)
}

/// [`tick`] with the schedules in `s`.
pub async fn tick_in(s: &Store, now: u64, base_dir: &std::path::Path) -> Result<Vec<u64>, String> {
    let webhook = std::env::var(crate::schedule_notify::ENV_NAME)
        .ok()
        .filter(|url| !url.trim().is_empty());
    tick_with_webhook(s, now, base_dir, webhook).await
}

pub(super) async fn tick_with_webhook(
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
        let mut ran = None;
        let catch_up = sch.catch_up == CatchUp::Once && open_at_millis(&sch.when, now);
        // Take the turn before starting the run, so that a stop or a failed
        // write here cannot start it twice (formal/tla/Scheduler.tla).
        if !claim(s, sch.id, at, next).await? {
            continue;
        }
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
            ran = Some(id);
            sqlx::query("UPDATE schedules SET last_run = ? WHERE id = ?")
                .bind(id as i64)
                .bind(sch.id as i64)
                .execute(&s.pool)
                .await
                .map_err(|e| e.to_string())?;
        }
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
