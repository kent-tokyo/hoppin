//! Reviewed database loads. The operator approves a saved plan in a terminal.
//! An MCP request can start it once and read the worker's durable result.

use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hoppin_core::{fingerprint::sha256_hex, paths::canonicalize};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::replace_exec::LoadDiagnostics;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Database,
    Snowflake,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Input {
    path: String,
    real: PathBuf,
    sha256: String,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Review {
    destination: Value,
    table: String,
    periods: Option<String>,
    files: Vec<Input>,
    sql: String,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: String,
    id: String,
    cwd: PathBuf,
    roots: Vec<PathBuf>,
    kind: Kind,
    args: Vec<String>,
    files_at: usize,
    connection: String,
    review: Review,
}

#[derive(Serialize, Deserialize)]
struct Run {
    run_id: String,
    destination: Value,
    table: String,
    periods: Option<String>,
    status: String,
    phase: String,
    started_at_ms: u64,
    finished_at_ms: Option<u64>,
    rows_loaded: Option<u64>,
    rejected_rows: Option<u64>,
    failed_plan_step: Option<usize>,
    unchanged: bool,
    error: Option<String>,
}

enum Load {
    Database(Box<crate::db_load::Job>),
    Snowflake(Box<crate::replace_plan::Prepared>),
}

impl Load {
    fn prepare(kind: Kind, args: &[String]) -> Result<Self, String> {
        match kind {
            Kind::Database => {
                let mut job =
                    crate::db_load::prepare_job(args)?.ok_or("no database load was prepared")?;
                if let Some(path) = job.url.strip_prefix("sqlite:") {
                    job.url = sqlite_destination(path)?;
                }
                Ok(Self::Database(Box::new(job)))
            }
            Kind::Snowflake => {
                crate::replace_plan::prepare(args).map(|plan| Self::Snowflake(Box::new(plan)))
            }
        }
    }

    fn review(&self, roots: &[PathBuf]) -> Result<(Review, String), String> {
        let (destination, connection, table, periods, files, sql) = match self {
            Self::Database(job) => {
                let plan = job.plan.as_ref().ok_or("the plan has no load to run")?;
                let url = job.url.split('?').next().unwrap_or(&job.url);
                (
                    json!(hoppin_db::redact_url(url)),
                    sha256_hex(job.url.as_bytes()),
                    &job.table,
                    (!plan.deleted.is_empty()).then(|| plan.deleted.label()),
                    &job.files,
                    plan.to_sql_script(),
                )
            }
            Self::Snowflake(prepared) => {
                let plan = prepared
                    .plan
                    .as_ref()
                    .ok_or("the plan has no load to run")?;
                let cfg =
                    hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
                let destination = json!({"account":cfg.account, "user":cfg.user, "role":cfg.role,
                    "warehouse":cfg.warehouse, "database":cfg.database, "schema":cfg.schema});
                (
                    destination.clone(),
                    sha256_hex(destination.to_string().as_bytes()),
                    &prepared.table,
                    Some(plan.deleted.label()),
                    &prepared.files,
                    plan.to_sql_script(),
                )
            }
        };
        let files = files
            .iter()
            .map(|path| {
                let real = input_path(path, roots)?;
                let sha256 = crate::replace_plan::sha256_file(&real).map_err(|e| e.to_string())?;
                Ok(Input {
                    path: path.clone(),
                    real,
                    sha256,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok((
            Review {
                destination,
                table: table.clone(),
                periods,
                files,
                sql,
            },
            connection,
        ))
    }

    fn execute(
        &self,
        files: &[String],
        diagnostics: &mut LoadDiagnostics,
    ) -> Result<(u64, bool), String> {
        match self {
            Self::Database(job) => crate::db_load::execute(job, files, diagnostics),
            Self::Snowflake(plan) => crate::replace_exec::execute(plan, files, diagnostics)
                .map(|outcome| (outcome.rows, outcome.unchanged)),
        }
    }
}

// Use the actual file as the destination, including when HOPPIN_DB_URL
// names a relative path or a symlink. Preserve the connector's query options.
fn sqlite_destination(path: &str) -> Result<String, String> {
    use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
    const ESCAPE: &AsciiSet = &CONTROLS.add(b'%').add(b'?').add(b'#');
    let path = path.strip_prefix("//").unwrap_or(path);
    let (file, options) = path.split_once('?').unwrap_or((path, ""));
    let file = percent_decode_str(file)
        .decode_utf8()
        .map_err(|e| e.to_string())?;
    let real = canonicalize(Path::new(file.as_ref()))
        .map_err(|e| format!("reviewed SQLite loads require an existing database file: {e}"))?;
    if !real.is_file() {
        return Err("reviewed SQLite loads require an existing database file".into());
    }
    let utf8 = real.to_str().ok_or("SQLite database path is not UTF-8")?;
    Ok(format!(
        "sqlite://{}?{options}",
        utf8_percent_encode(utf8, ESCAPE)
    ))
}

fn input_path(path: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let real = canonicalize(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    if !roots.iter().any(|root| real.starts_with(root)) || !real.is_file() {
        return Err(format!("{path}: expected a regular file inside --root"));
    }
    Ok(real)
}

pub fn check_directory(dir: &Path, roots: &[PathBuf]) -> Result<(), String> {
    if !dir.is_dir()
        || roots.is_empty()
        || roots
            .iter()
            .any(|root| dir.starts_with(root) || root.starts_with(dir))
    {
        return Err(
            "--review-dir must be an existing private directory disjoint from every --root".into(),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(dir)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o077
            != 0
        {
            return Err("--review-dir must be private (chmod 700)".into());
        }
    }
    Ok(())
}

fn persisted(dir: &Path, name: &str, value: &impl Serialize) -> Result<(), String> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(tmp.as_file_mut(), value).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist_noclobber(dir.join(name))
        .map_err(|e| format!("{name}: {}", e.error))?;
    Ok(())
}

fn read<T: for<'de> Deserialize<'de>>(dir: &Path, name: &str) -> Result<T, String> {
    let file = File::open(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
    serde_json::from_reader(file).map_err(|e| format!("{name}: {e}"))
}

fn entry(root: &Path, id: &str) -> Result<PathBuf, String> {
    if id.len() != 21
        || !id.starts_with("load-")
        || !id[5..].bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err("invalid load plan ID".into());
    }
    let dir = canonicalize(&root.join(id)).map_err(|_| "load plan was not found")?;
    if dir.parent() != Some(root) || !dir.is_dir() {
        return Err("load plan was not found".into());
    }
    Ok(dir)
}

fn digest(saved: &Saved) -> Result<String, String> {
    serde_json::to_vec(saved)
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|e| e.to_string())
}

fn approval(dir: &Path, saved: &Saved) -> Result<(), String> {
    let confirmed: String = read(dir, "approved.json")
        .map_err(|_| "the load plan has not been approved in a terminal")?;
    if confirmed != digest(saved)? {
        return Err("the saved load plan changed after approval".into());
    }
    Ok(())
}

fn now() -> u64 {
    hoppin_server::history::now_millis()
}

pub fn prepare(
    root: &Path,
    roots: &[PathBuf],
    kind: Kind,
    mut args: Vec<String>,
    files_at: usize,
) -> Result<Value, String> {
    for file in &args[files_at..] {
        input_path(file, roots)?;
    }
    let dir = tempfile::Builder::new()
        .prefix("load-")
        .rand_bytes(16)
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    let id = dir
        .path()
        .file_name()
        .and_then(|p| p.to_str())
        .ok_or("invalid plan directory")?
        .to_owned();
    let prefix = ["--execute".into(), "--load-id".into(), id.clone()];
    let files_at_after = files_at + prefix.len();
    args.splice(files_at..files_at, prefix);
    let load = Load::prepare(kind, &args)?;
    let (review, connection) = load.review(roots)?;
    let saved = Saved {
        version: hoppin_core::VERSION.into(),
        id,
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        roots: roots.to_vec(),
        kind,
        args,
        files_at: files_at_after,
        review,
        connection,
    };
    let response = json!({"plan_id": saved.id, "approval": "required", "review": saved.review});
    if response.to_string().len() > crate::mcp::MAX_OUTPUT {
        return Err("load plan is too large to review in a single MCP response".into());
    }
    persisted(dir.path(), "plan.json", &saved)?;
    let _ = dir.keep();
    Ok(response)
}

/// Called by a person in a terminal, outside the MCP tool surface.
pub fn review(args: &[String]) -> Result<u8, String> {
    let [root, id] = args else {
        return Err("usage: hoppin mcp review DIR PLAN_ID".into());
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("review requires an interactive terminal".into());
    }
    let root = canonicalize(Path::new(root)).map_err(|e| e.to_string())?;
    let dir = entry(&root, id)?;
    let saved: Saved = read(&dir, "plan.json")?;
    let summary = json!({"destination":saved.review.destination, "table":saved.review.table,
        "periods": saved.review.periods, "files":saved.review.files, "arguments": saved.args});
    println!(
        "{}",
        serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?
    );
    // Escape control characters from user-supplied identifiers and filenames in SQL.
    println!(
        "{}",
        saved
            .review
            .sql
            .replace(|c: char| c.is_control() && c != '\n' && c != '\t', "?")
    );
    print!("Type the load plan ID {id} to approve this plan: ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut reply = String::new();
    io::stdin()
        .read_line(&mut reply)
        .map_err(|e| e.to_string())?;
    if reply.trim() != id {
        return Err("load plan approval cancelled".into());
    }
    persisted(&dir, "approved.json", &digest(&saved)?)?;
    println!("Approved {id}");
    Ok(0)
}

pub fn start(root: &Path, roots: &[PathBuf], id: &str, exe: &Path) -> Result<Value, String> {
    let dir = entry(root, id)?;
    let saved: Saved = read(&dir, "plan.json")?;
    approval(&dir, &saved)?;
    if saved.roots != roots || saved.version != hoppin_core::VERSION {
        return Err("reviewed load configuration changed; prepare a new plan".into());
    }
    let run = Run {
        run_id: id.to_owned(),
        destination: saved.review.destination,
        table: saved.review.table,
        periods: saved.review.periods,
        status: "running".into(),
        phase: "verifying_inputs".into(),
        started_at_ms: now(),
        finished_at_ms: None,
        rows_loaded: None,
        rejected_rows: None,
        failed_plan_step: None,
        unchanged: false,
        error: None,
    };
    // A no-clobber claim consumes the approval before starting any worker.
    persisted(&dir, "started.json", &run)
        .map_err(|e| format!("cannot start this plan again: {e}"))?;
    let child = Command::new(exe)
        .arg("mcp")
        .arg("load-worker")
        .arg(root)
        .arg(id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            std::thread::spawn(move || {
                if child.wait().is_ok_and(|s| s.success()) || dir.join("result.json").exists() {
                    return;
                }
                let mut run = run;
                run.status = "interrupted".into();
                run.finished_at_ms = Some(now());
                run.error = Some(
                    "load worker stopped without a result; inspect the target before retrying"
                        .into(),
                );
                let _ = persisted(&dir, "result.json", &run);
            });
            Ok(json!({"run_id":id, "status":"running"}))
        }
        Err(e) => {
            let mut run = run;
            run.status = "failed".into();
            run.finished_at_ms = Some(now());
            run.error = Some(format!("cannot start load worker: {e}"));
            persisted(&dir, "result.json", &run)?;
            Ok(json!(run))
        }
    }
}

fn run_load(dir: &Path, saved: &Saved, run: &mut Run) -> Result<(), String> {
    approval(dir, saved)?;
    if saved.version != hoppin_core::VERSION
        || saved.cwd != std::env::current_dir().map_err(|e| e.to_string())?
    {
        return Err("load environment changed; prepare a new plan".into());
    }

    // Rebuild the plan before connecting. This detects relative periods that
    // crossed a boundary and connection settings that changed since approval.
    for file in saved
        .args
        .get(saved.files_at..)
        .ok_or("invalid saved load arguments")?
    {
        input_path(file, &saved.roots)?;
    }
    let load = Load::prepare(saved.kind, &saved.args)?;
    let (review, connection) = load.review(&saved.roots)?;
    if review != saved.review || connection != saved.connection {
        return Err(
            "load inputs, destination or affected periods changed; prepare a new plan".into(),
        );
    }
    let scratch = tempfile::tempdir_in(dir).map_err(|e| e.to_string())?;
    let mut copies = Vec::with_capacity(review.files.len());
    for (index, input) in review.files.iter().enumerate() {
        let source = input_path(&input.path, &saved.roots)?;
        if source != input.real {
            return Err("the input path changed after approval".into());
        }
        let folder = scratch.path().join(index.to_string());
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let name = Path::new(&input.path)
            .file_name()
            .ok_or("invalid input name")?;
        let copy = folder.join(name);
        fs::copy(source, &copy).map_err(|e| e.to_string())?;
        if crate::replace_plan::sha256_file(&copy).map_err(|e| e.to_string())? != input.sha256 {
            return Err("the input contents changed after approval".into());
        }
        copies.push(
            copy.into_os_string()
                .into_string()
                .map_err(|_| "snapshot path is not UTF-8")?,
        );
    }
    run.phase = "loading".into();
    persisted(dir, "loading.json", run)?;
    let mut diagnostics = LoadDiagnostics::default();
    let result = load.execute(&copies, &mut diagnostics);
    run.rejected_rows = diagnostics.rejected_rows;
    run.failed_plan_step = diagnostics.failed_plan_step;
    let (rows, unchanged) = result?;
    run.rows_loaded = Some(rows);
    run.rejected_rows.get_or_insert(0);
    run.unchanged = unchanged;
    Ok(())
}

pub fn worker(args: &[String]) -> Result<u8, String> {
    let [root, id] = args else {
        return Err("invalid load worker arguments".into());
    };
    let root = canonicalize(Path::new(root)).map_err(|e| e.to_string())?;
    let dir = entry(&root, id)?;
    let mut run: Run = read(&dir, "started.json")?;
    let saved: Saved = read(&dir, "plan.json")?;
    // Claim in the worker too, so invoking the same worker twice cannot load twice.
    persisted(&dir, "worker.json", &true)?;
    match run_load(&dir, &saved, &mut run) {
        Ok(()) => run.status = "succeeded".into(),
        Err(e) => {
            run.status = "failed".into();
            let clean = hoppin_server::history::mask_urls(&e);
            run.error = Some(clean.chars().take(4000).collect());
        }
    }
    run.finished_at_ms = Some(now());
    persisted(&dir, "result.json", &run)?;
    Ok(0)
}

fn current(dir: &Path) -> Result<Run, String> {
    for file in ["result.json", "loading.json", "started.json"] {
        if dir.join(file).is_file() {
            return read(dir, file);
        }
    }
    Err("this load has not been started".into())
}

pub fn status(root: &Path, id: &str) -> Result<Value, String> {
    current(&entry(root, id)?).map(|run| json!(run))
}

pub fn history(root: &Path) -> Result<Value, String> {
    let mut runs = Vec::new();
    for item in fs::read_dir(root).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        if let Some(id) = item.file_name().to_str()
            && let Ok(dir) = entry(root, id)
            && dir.join("started.json").is_file()
        {
            runs.push(current(&dir)?);
        }
    }
    runs.sort_by(|a, b| {
        b.started_at_ms
            .cmp(&a.started_at_ms)
            .then_with(|| b.run_id.cmp(&a.run_id))
    });
    runs.truncate(20);
    Ok(json!({"runs":runs}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_bound_to_plan_and_start_is_claimed_once() {
        let scratch = tempfile::tempdir().unwrap();
        let mut saved = Saved {
            version: hoppin_core::VERSION.into(),
            id: "load-01234567abcdefgh".into(),
            cwd: scratch.path().into(),
            roots: Vec::new(),
            kind: Kind::Database,
            args: Vec::new(),
            files_at: 0,
            connection: "original".into(),
            review: Review {
                destination: json!("local database"),
                table: "sales".into(),
                periods: Some("202611".into()),
                files: Vec::new(),
                sql: "reviewed SQL".into(),
            },
        };
        assert!(approval(scratch.path(), &saved).is_err());
        persisted(scratch.path(), "approved.json", &digest(&saved).unwrap()).unwrap();
        assert!(approval(scratch.path(), &saved).is_ok());
        saved.review.periods = Some("202612".into());
        assert!(approval(scratch.path(), &saved).is_err());

        persisted(scratch.path(), "started.json", &1).unwrap();
        assert!(persisted(scratch.path(), "started.json", &2).is_err());
        assert_eq!(read::<u8>(scratch.path(), "started.json").unwrap(), 1);
    }
}
