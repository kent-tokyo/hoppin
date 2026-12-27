//! Run history kept in a SQLite file, so past runs survive a restart of
//! `hoppin serve`.
//!
//! Each run is a row: when it started, how it ended (rows read and written,
//! rejected rows, time, the problem), its counts per step, and the pipeline
//! it ran, to open it or run it again. Secrets are never stored: passwords
//! typed in the editor are not part of the pipeline, and a password written
//! into a URL (`postgres://user:secret@host`) is masked before saving. Rows
//! older than the retention period are deleted when the file is opened and
//! after each run.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;

use serde::Serialize;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::pipeline::{Pipeline, Problem, compose};
use crate::run::RunAnswer;

/// Default retention, in days.
pub const DEFAULT_KEEP_DAYS: u32 = 90;

/// Where the history is kept and for how long (`GET /api/pipeline/runs`).
#[derive(Debug, Clone, Serialize)]
pub struct StoreInfo {
    pub path: String,
    /// 0: forever.
    pub keep_days: u32,
}

/// The history file.
#[derive(Debug)]
pub struct Store {
    pub(crate) pool: SqlitePool,
    info: StoreInfo,
    /// Scheduled runs (id, schedule name) found unfinished when opened.
    pub(crate) interrupted: Vec<(u64, String)>,
}

/// One stored run.
#[derive(Debug, Clone)]
pub struct Record {
    pub id: u64,
    pub name: String,
    pub kind: String,
    pub started_at: u64,
    pub again_of: Option<u64>,
    /// Set when the run ended.
    pub answer: Option<RunAnswer>,
    pub steps: usize,
    /// Fingerprint of the definition that ran (16 hex digits).
    pub version: String,
    /// What started it besides the editor: `schedule <name>`.
    pub trigger: Option<String>,
    /// The user who started it, where users sign in.
    pub started_by: Option<String>,
    /// The file it ran, for runs of a file as saved in the folder.
    pub file: Option<String>,
}

/// Where a run comes from.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// The run it repeats.
    pub again_of: Option<u64>,
    /// What started it besides a person: `schedule <name>`.
    pub trigger: Option<String>,
    pub started_by: Option<String>,
    pub file: Option<String>,
}

static STORE: OnceLock<Store> = OnceLock::new();

/// The history `hoppin serve` keeps, if any.
pub fn store() -> Option<&'static Store> {
    STORE.get()
}

/// Makes `s` the history for this process (once).
pub fn install(s: Store) -> Result<(), String> {
    STORE
        .set(s)
        .map_err(|_| "the run history is already open".to_string())
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The problem of a run that `hoppin serve` did not see the end of.
pub(crate) const STOPPED: &str = "hoppin serve stopped while this run was going";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    again_of INTEGER,
    steps INTEGER NOT NULL,
    version TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    answer TEXT
);
CREATE INDEX IF NOT EXISTS runs_started_at ON runs (started_at);
CREATE TABLE IF NOT EXISTS schedules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    spec TEXT NOT NULL,
    pipeline TEXT NOT NULL,
    next_at INTEGER,
    last_run INTEGER,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS connections (
    name TEXT PRIMARY KEY,
    url TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
";

impl Store {
    /// Opens (or creates) the history at `path`, keeping `keep_days` days
    /// of runs (0: all). Runs left unfinished by a stop of `hoppin serve`
    /// are marked as interrupted.
    pub async fn open(path: &Path, keep_days: u32) -> Result<Store, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let what = |e: sqlx::Error| format!("run history {}: {e}", path.display());
        keep_private(path).map_err(|e| format!("run history {}: {e}", path.display()))?;
        let opts = SqliteConnectOptions::from_str("sqlite:")
            .map_err(what)?
            .filename(path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .map_err(what)?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await.map_err(what)?;
        sqlx::raw_sql(crate::audit::SCHEMA)
            .execute(&pool)
            .await
            .map_err(what)?;
        sqlx::raw_sql(crate::approval::SCHEMA)
            .execute(&pool)
            .await
            .map_err(what)?;
        let _ = sqlx::raw_sql("ALTER TABLE proposals ADD COLUMN batch INTEGER")
            .execute(&pool)
            .await;
        // An approval that a stop cut off waits again.
        sqlx::query("UPDATE proposals SET status = 'open' WHERE status = 'applying'")
            .execute(&pool)
            .await
            .map_err(what)?;
        sqlx::raw_sql(crate::versions::SCHEMA)
            .execute(&pool)
            .await
            .map_err(what)?;
        // Added after the first version of the file: fails when already there.
        for col in ["trigger TEXT", "started_by TEXT", "file TEXT"] {
            let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE runs ADD COLUMN {col}"
            )))
            .execute(&pool)
            .await;
        }
        for col in [
            "catch_up TEXT",
            "missed INTEGER",
            "missed_first INTEGER",
            "missed_last INTEGER",
            "caught_up_run INTEGER",
            "skipped INTEGER",
            "skipped_last INTEGER",
            "finish_by TEXT",
            "max_minutes INTEGER",
            "due_at INTEGER",
            "overdue_run INTEGER",
            "overdue_due INTEGER",
        ] {
            let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE schedules ADD COLUMN {col}"
            )))
            .execute(&pool)
            .await;
        }
        let store = Store {
            interrupted: Vec::new(),
            pool,
            info: StoreInfo {
                path: path.display().to_string(),
                keep_days,
            },
        };
        let interrupted = sqlx::query(
            "SELECT id, trigger FROM runs WHERE answer IS NULL AND trigger IS NOT NULL",
        )
        .fetch_all(&store.pool)
        .await
        .map_err(what)?
        .iter()
        .map(|r| (r.get::<i64, _>("id") as u64, r.get("trigger")))
        .collect();
        let store = Store {
            interrupted,
            ..store
        };
        let stopped = RunAnswer {
            problem: Some(Problem {
                message: STOPPED.into(),
                step: None,
                key: None,
                hop: None,
            }),
            ..RunAnswer::default()
        };
        sqlx::query("UPDATE runs SET answer = ? WHERE answer IS NULL")
            .bind(serde_json::to_string(&stopped).unwrap_or_default())
            .execute(&store.pool)
            .await
            .map_err(what)?;
        store.purge(now_millis()).await?;
        Ok(store)
    }

    pub fn info(&self) -> &StoreInfo {
        &self.info
    }

    /// Folder of the rejected rows of each run (`<id>.csv`), next to the
    /// history file.
    pub fn rejected_dir(&self) -> PathBuf {
        Path::new(&self.info.path).with_extension("rejected")
    }

    /// Notes a run that starts now; returns its id.
    pub async fn begin(
        &self,
        p: &Pipeline,
        started_at: u64,
        origin: &Origin,
    ) -> Result<u64, String> {
        Store::insert_run(&self.pool, p, started_at, origin).await
    }

    /// [`Store::begin`] on `ex`, which may be a transaction.
    pub(crate) async fn insert_run<'e>(
        ex: impl sqlx::Executor<'e, Database = sqlx::Sqlite>,
        p: &Pipeline,
        started_at: u64,
        origin: &Origin,
    ) -> Result<u64, String> {
        let kept = without_passwords(p);
        let r = sqlx::query(
            "INSERT INTO runs (name, kind, started_at, again_of, steps, version, pipeline, trigger, \
             started_by, file) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&p.name)
        .bind(if p.is_workflow() {
            "workflow"
        } else {
            "pipeline"
        })
        .bind(started_at as i64)
        .bind(origin.again_of.map(|x| x as i64))
        .bind(p.steps.len() as i64)
        .bind(version(p))
        .bind(serde_json::to_string(&kept).map_err(|e| e.to_string())?)
        .bind(&origin.trigger)
        .bind(&origin.started_by)
        .bind(&origin.file)
        .execute(ex)
        .await
        .map_err(|e| e.to_string())?;
        Ok(r.last_insert_rowid() as u64)
    }

    /// Notes how run `id` ended.
    pub async fn finish(&self, id: u64, answer: &RunAnswer) -> Result<(), String> {
        sqlx::query("UPDATE runs SET answer = ? WHERE id = ?")
            .bind(serde_json::to_string(answer).map_err(|e| e.to_string())?)
            .bind(id as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        self.purge(now_millis()).await
    }

    /// Deletes runs older than the retention period.
    pub async fn purge(&self, now: u64) -> Result<(), String> {
        if self.info.keep_days == 0 {
            return Ok(());
        }
        let cutoff = now.saturating_sub(u64::from(self.info.keep_days) * 86_400_000);
        sqlx::query("DELETE FROM runs WHERE started_at < ? AND answer IS NOT NULL")
            .bind(cutoff as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        // Rejected rows of runs no longer kept.
        let oldest: Option<i64> = sqlx::query_scalar("SELECT MIN(id) FROM runs")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        if let Ok(entries) = std::fs::read_dir(self.rejected_dir()) {
            for e in entries.flatten() {
                let id = e
                    .path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse::<i64>().ok());
                if let Some(id) = id
                    && oldest.is_none_or(|o| id < o)
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        Ok(())
    }

    /// The latest `limit` runs, newest first.
    pub async fn list(&self, limit: usize) -> Result<Vec<Record>, String> {
        self.select(limit, false, None).await
    }

    /// Like [`Store::list`], only runs of a file as saved in the folder;
    /// with `id`, only that run.
    pub async fn of_files(&self, limit: usize, id: Option<u64>) -> Result<Vec<Record>, String> {
        self.select(limit, true, id).await
    }

    async fn select(
        &self,
        limit: usize,
        of_files: bool,
        id: Option<u64>,
    ) -> Result<Vec<Record>, String> {
        let rows = sqlx::query(
            "SELECT id, name, kind, started_at, again_of, steps, version, answer, trigger, \
             started_by, file FROM runs \
             WHERE (NOT ? OR file IS NOT NULL) AND id = COALESCE(?, id) \
             ORDER BY id DESC LIMIT ?",
        )
        .bind(of_files)
        .bind(id.map(|x| x as i64))
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.iter().map(record).collect())
    }

    /// The latest run of each definition (name, kind and version) and file,
    /// newest first.
    pub async fn latest(&self) -> Result<Vec<Record>, String> {
        let rows = sqlx::query(
            "SELECT id, name, kind, started_at, again_of, steps, version, answer, trigger, started_by, file \
             FROM runs WHERE id IN (SELECT MAX(id) FROM runs GROUP BY name, kind, version, file) \
             ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.iter().map(record).collect())
    }

    /// The pipeline run `id` ran.
    pub async fn pipeline(&self, id: u64) -> Result<Option<Pipeline>, String> {
        let row = sqlx::query("SELECT pipeline FROM runs WHERE id = ?")
            .bind(id as i64)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.and_then(|r| serde_json::from_str(&r.get::<String, _>("pipeline")).ok()))
    }

    /// How run `id` ended, if it did.
    /// When run `id` started.
    pub(crate) async fn started_at(&self, id: u64) -> Result<Option<u64>, String> {
        sqlx::query_scalar::<_, i64>("SELECT started_at FROM runs WHERE id = ?")
            .bind(id as i64)
            .fetch_optional(&self.pool)
            .await
            .map(|t| t.map(|t| t as u64))
            .map_err(|e| e.to_string())
    }

    pub async fn answer(&self, id: u64) -> Result<Option<RunAnswer>, String> {
        let row = sqlx::query("SELECT answer FROM runs WHERE id = ?")
            .bind(id as i64)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        Ok(row
            .and_then(|r| r.get::<Option<String>, _>("answer"))
            .and_then(|a| serde_json::from_str(&a).ok()))
    }
}

/// The history holds pipelines and their problems, so only this user may
/// read it: the file (and a `.hoppin` folder around it) are closed to
/// others, including ones made by an earlier version.
pub(crate) fn keep_private(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent()
        && dir.file_name().is_some_and(|n| n == ".hoppin")
    {
        restrict(dir, 0o700)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?;
    restrict(path, 0o600)
}

/// Sets the Unix permissions of `path`; nothing elsewhere.
pub(crate) fn restrict(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// Whether a parameter's name says its value is a secret. Narrower than
/// [`crate::secret::is_password`]: `SORT_KEY` is an ordinary setting.
fn holds_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n == "PASS"
        || n == "PWD"
        || [
            "PASSWORD",
            "PASSWD",
            "_PASS",
            "_PWD",
            "SECRET",
            "TOKEN",
            "API_KEY",
            "APIKEY",
            "ACCESS_KEY",
            "SECRET_KEY",
            "PRIVATE_KEY",
        ]
        .iter()
        .any(|end| n.ends_with(end))
}

/// A row of `runs`, without its pipeline.
fn record(r: &sqlx::sqlite::SqliteRow) -> Record {
    Record {
        id: r.get::<i64, _>("id") as u64,
        name: r.get("name"),
        kind: r.get("kind"),
        started_at: r.get::<i64, _>("started_at") as u64,
        again_of: r.get::<Option<i64>, _>("again_of").map(|x| x as u64),
        answer: r
            .get::<Option<String>, _>("answer")
            .and_then(|a| serde_json::from_str(&a).ok()),
        steps: r.get::<i64, _>("steps") as usize,
        version: r.get("version"),
        trigger: r.get("trigger"),
        started_by: r.get("started_by"),
        file: r.get("file"),
    }
}

/// Fingerprint of the definition `p` describes: FNV-1a over the TOML the
/// editor would save, so runs of the same definition share it. Tags are left
/// out: they do not change what runs.
pub fn version(p: &Pipeline) -> String {
    let text = if p.tags.is_empty() {
        compose(p).toml
    } else {
        let untagged = Pipeline {
            tags: Vec::new(),
            ..p.clone()
        };
        compose(&untagged).toml
    };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// `p` as it may be kept: every password written into a URL replaced by
/// `***`, and the value of a parameter that names a secret left out (run
/// again, it is asked for like one that had no value).
pub fn without_passwords(p: &Pipeline) -> Pipeline {
    let mut p = p.clone();
    for (k, v) in &mut p.parameters {
        if holds_secret(k) && !v.starts_with("${") {
            v.clear();
        } else {
            *v = mask_urls(v);
        }
    }
    for s in &mut p.steps {
        let kind =
            s.ty.split('-')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
        for f in &mut s.fields {
            // A password written into a step: asked for on the next run.
            if f.key == "password"
                && !["\"\"", ""].contains(&f.value.as_str())
                && !f.value.contains("${")
            {
                f.value = format!("\"${{{kind}_PASSWORD}}\"");
            }
            f.value = mask_urls(&f.value);
        }
    }
    p
}

/// Masks the password of each `scheme://user:password@host` in `s`.
/// `${NAME}` references are left as they are: they are not secrets.
pub fn mask_urls(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        // The user info ends at the last `@` before the host part.
        let slash = slash_in_password(head);
        let end = tail
            .find(|c: char| (c == '/' && !slash) || c == '"' || c == '\'' || c.is_whitespace())
            .unwrap_or(tail.len());
        let auth_host = &tail[..end];
        match auth_host.rsplit_once('@') {
            Some((auth, host)) => match auth.split_once(':') {
                Some((user, pw))
                    if !pw.is_empty() && !(pw.starts_with("${") && pw.ends_with('}')) =>
                {
                    out.push_str(user);
                    out.push_str(":***@");
                    out.push_str(host);
                }
                _ => out.push_str(auth_host),
            },
            None => out.push_str(auth_host),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Whether the URL ending in `head` (`scheme://`) is one whose password may
/// hold `/`: these are read up to the last `@`.
pub(crate) fn slash_in_password(head: &str) -> bool {
    [
        "clickhouse://",
        "clickhouses://",
        "trino://",
        "firebird://",
        "cassandra://",
        "cassandras://",
        "scylla://",
        "scyllas://",
        "trinos://",
        "neo4j+http://",
        "neo4j+https://",
    ]
    .iter()
    .any(|s| head.to_ascii_lowercase().ends_with(s))
}

/// Default history file: `.hoppin/history.sqlite` in `dir`.
pub fn default_path(dir: &Path) -> PathBuf {
    dir.join(".hoppin").join("history.sqlite")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{Field, Step};

    #[test]
    fn a_password_written_into_a_step_is_not_kept() {
        let mut p = sample();
        p.steps = vec![Step {
            name: "dir".into(),
            ty: "ldap-input".into(),
            fields: vec![Field {
                key: "password".into(),
                value: "\"s3cret\"".into(),
            }],
        }];
        let kept = without_passwords(&p);
        assert_eq!(kept.steps[0].fields[0].value, "\"${LDAP_PASSWORD}\"");
    }

    fn sample() -> Pipeline {
        Pipeline {
            name: "売上".into(),
            parameters: vec![("DB_URL".into(), "postgres://app:s3cret@db/sales".into())],
            steps: vec![Step {
                name: "読込".into(),
                ty: "db-input".into(),
                fields: vec![
                    Field {
                        key: "url".into(),
                        value: "\"mysql://root:pw@localhost:3306/x\"".into(),
                    },
                    Field {
                        key: "query".into(),
                        value: "\"SELECT 1\"".into(),
                    },
                ],
            }],
            ..Pipeline::default()
        }
    }

    #[test]
    fn secret_parameters_are_not_kept() {
        let p = Pipeline {
            parameters: [
                ("API_TOKEN", "abc"),
                ("DB_PASSWORD", "${OTHER_PASSWORD}"),
                ("SORT_KEY", "name"),
                ("TOKEN_URL", "https://a.test/token"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec(),
            ..Pipeline::default()
        };
        let kept: Vec<String> = without_passwords(&p)
            .parameters
            .into_iter()
            .map(|(_, v)| v)
            .collect();
        assert_eq!(
            kept,
            ["", "${OTHER_PASSWORD}", "name", "https://a.test/token"]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn history_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = default_path(dir.path());
        Store::open(&path, 0).await.unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }

    #[test]
    fn passwords_are_masked() {
        assert_eq!(
            mask_urls("postgres://app:s3cret@db/sales"),
            "postgres://app:***@db/sales"
        );
        assert_eq!(
            mask_urls("\"mysql://root:p@ss@h:1/x\" and https://example.com/a"),
            "\"mysql://root:***@h:1/x\" and https://example.com/a"
        );
        assert_eq!(
            mask_urls("postgres://app:${DB_PASSWORD}@db/x"),
            "postgres://app:${DB_PASSWORD}@db/x"
        );
        assert_eq!(mask_urls("sqlite://売上.db"), "sqlite://売上.db");
        assert_eq!(
            mask_urls("clickhouse://app:ab/cd@h:8123/db"),
            "clickhouse://app:***@h:8123/db"
        );
        assert_eq!(
            mask_urls("neo4j+https://neo4j:a/b?c@h/db"),
            "neo4j+https://neo4j:***@h/db"
        );
        let p = without_passwords(&sample());
        assert_eq!(p.parameters[0].1, "postgres://app:***@db/sales");
        assert_eq!(
            p.steps[0].fields[0].value,
            "\"mysql://root:***@localhost:3306/x\""
        );
        assert_eq!(p.steps[0].fields[1].value, "\"SELECT 1\"");
    }

    #[tokio::test]
    async fn runs_survive_reopening_and_expire() {
        let dir = tempfile::tempdir().unwrap();
        let path = default_path(dir.path());
        let s = Store::open(&path, 90).await.unwrap();
        let now = now_millis();
        let old = s
            .begin(&sample(), now - 91 * 86_400_000, &Origin::default())
            .await
            .unwrap();
        s.finish(old, &RunAnswer::default()).await.unwrap();
        let id = s
            .begin(
                &sample(),
                now,
                &Origin {
                    trigger: Some("schedule 毎朝".into()),
                    ..Origin::default()
                },
            )
            .await
            .unwrap();
        let done = s
            .begin(
                &sample(),
                now,
                &Origin {
                    again_of: Some(id),
                    started_by: Some("tanaka".into()),
                    file: Some("a.toml".into()),
                    ..Origin::default()
                },
            )
            .await
            .unwrap();
        s.finish(
            done,
            &RunAnswer {
                read: 3,
                written: 2,
                millis: 40,
                ..RunAnswer::default()
            },
        )
        .await
        .unwrap();
        drop(s);

        let s = Store::open(&path, 90).await.unwrap();
        let list = s.list(10).await.unwrap();
        // The 91-day-old run is gone; the newest comes first.
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), [done, id]);
        assert_eq!(list[0].again_of, Some(id));
        assert_eq!(list[0].started_by.as_deref(), Some("tanaka"));
        let ids = |l: Vec<Record>| l.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(s.of_files(10, None).await.unwrap()), [done]);
        assert!(s.of_files(10, Some(id)).await.unwrap().is_empty());
        assert_eq!(list[1].trigger.as_deref(), Some("schedule 毎朝"));
        assert_eq!(list[0].answer.as_ref().unwrap().written, 2);
        assert_eq!(list[0].version, version(&sample()));
        // A run that was going when the server stopped is marked so.
        let stopped = list[1].answer.as_ref().unwrap().problem.as_ref().unwrap();
        assert!(stopped.message.contains("stopped"), "{}", stopped.message);
        // What is kept has no password.
        let kept = s.pipeline(id).await.unwrap().unwrap();
        assert_eq!(kept.parameters[0].1, "postgres://app:***@db/sales");
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"s3cret"));
    }
}
