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
pub(super) async fn claim<'e>(
    ex: impl sqlx::Executor<'e, Database = sqlx::Sqlite>,
    id: u64,
    at: u64,
    next: Option<u64>,
) -> Result<bool, String> {
    let done = sqlx::query(
        "UPDATE schedules SET next_at = ? WHERE id = ? AND next_at = ? AND enabled = 1",
    )
    .bind(next.map(|x| x as i64))
    .bind(id as i64)
    .bind(at as i64)
    .execute(ex)
    .await
    .map_err(|e| e.to_string())?;
    Ok(done.rows_affected() == 1)
}

/// What a due start turns into.
pub(super) struct Turn {
    pub at: u64,
    pub next: Option<u64>,
    pub now: u64,
    pub late: bool,
    /// Run it.
    pub run: bool,
    /// Skipped because the previous run is still going.
    pub skip: bool,
}

/// Takes the turn and notes what became of it, all in one transaction, so
/// that a stop at any point leaves either the turn still due or a record of
/// it (formal/tla/Scheduler.tla). `None` when someone else took it; else the
/// id and start of the run noted in the history, if it is to run.
pub(super) async fn take(
    s: &Store,
    sch: &Schedule,
    p: &Pipeline,
    turn: &Turn,
) -> Result<Option<Option<(u64, u64)>>, String> {
    let err = |e: sqlx::Error| e.to_string();
    let mut tx = s.pool.begin().await.map_err(err)?;
    if !claim(&mut *tx, sch.id, turn.at, turn.next).await? {
        return Ok(None);
    }
    let mut noted = None;
    if turn.run {
        let started_at = now_millis();
        let origin = history::Origin {
            trigger: Some(sch.name.clone()),
            ..history::Origin::default()
        };
        let id = Store::insert_run(&mut *tx, p, started_at, &origin).await?;
        sqlx::query("UPDATE schedules SET last_run = ?, due_at = ? WHERE id = ?")
            .bind(id as i64)
            .bind(sch.limit.due(turn.at, started_at).map(|x| x as i64))
            .bind(sch.id as i64)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        noted = Some((id, started_at));
    }
    if turn.skip {
        sqlx::query(
            "UPDATE schedules SET skipped = COALESCE(skipped, 0) + 1, skipped_last = ? WHERE id = ?",
        )
        .bind(turn.at as i64)
        .bind(sch.id as i64)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    }
    // Also an on-time start can pass over later ones (every minute, a tick
    // 90 seconds late).
    let (count, last_at) = missed_starts(&sch.when, turn.at, turn.now);
    if turn.late || count > 1 {
        sqlx::query(
            "UPDATE schedules SET missed = ?, missed_first = ?, missed_last = ?, caught_up_run = ? WHERE id = ?",
        )
        .bind(i64::from(count))
        .bind(turn.at as i64)
        .bind(last_at as i64)
        .bind(noted.map(|(id, _)| id as i64))
        .bind(sch.id as i64)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
    }
    tx.commit().await.map_err(err)?;
    Ok(Some(noted))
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
    // Before new starts: a start replaces the run whose limit is watched.
    for late in super::sla::check(s, now).await? {
        if let Some(url) = webhook.clone() {
            crate::schedule_notify::overdue(late.name, late.run, late.millis, url);
        }
    }
    for (sch, p) in all(s).await? {
        let Some(at) = sch.next_at.filter(|&at| sch.enabled && at <= now) else {
            continue;
        };
        let busy = sch.last_run.is_some_and(run::is_running);
        let late = now.saturating_sub(at) > GRACE_MS;
        let catch_up = sch.catch_up == CatchUp::Once && open_at_millis(&sch.when, now);
        let wanted = !late || catch_up;
        let turn = Turn {
            at,
            next: next_millis(&sch.when, now.max(at)),
            now,
            late,
            run: wanted && !busy,
            skip: wanted && busy,
        };
        // Take the turn before starting the run, so that a stop or a failed
        // write here cannot start it twice.
        let Some(Some(noted)) = take(s, &sch, &p, &turn).await? else {
            continue;
        };
        let (id, completion) =
            run::start_scheduled(p, base_dir.to_path_buf(), sch.name.clone(), noted).await;
        if let Some(url) = webhook.clone() {
            // Told at the start, while there is still time to act.
            let past = crate::design::past_times(s).await;
            if let Some(times) = past.get(&sch.name)
                && let Some(f) = super::sla::forecast(
                    &Schedule {
                        next_at: Some(turn.at),
                        ..sch.clone()
                    },
                    times,
                    None,
                    now,
                )
                && f.late
            {
                crate::schedule_notify::expected_late(sch.name.clone(), id, f.takes, url.clone());
            }
            crate::schedule_notify::watch(sch.name.clone(), id, url, completion);
        }
        started.push(id);
    }
    Ok(started)
}

/// Checks the schedules every 15 seconds while `hoppin serve` runs.
pub fn spawn(base_dir: PathBuf) {
    tokio::spawn(async move {
        let mut told = false;
        loop {
            if let Some(s) = history::store() {
                if !std::mem::replace(&mut told, true) {
                    crate::schedule_notify::interrupted(&s.interrupted);
                }
                let _ = tick(now_millis(), &base_dir).await;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}
