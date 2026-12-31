//! Workflows: actions (run a pipeline or another workflow, run SQL, check,
//! copy, move or delete files, ...) joined by hops that are followed when
//! an action succeeds, fails, or always, like Apache Hop workflows.
//!
//! A workflow starts at the actions no hop leads to, in file order. After
//! an action, its hops are followed in file order, one after the other;
//! an action reached by several hops runs each time. The workflow's result
//! is the result of the last action run, as in Hop.

#[cfg(test)]
#[path = "../tests/unit/snowflake_warehouse_tests.rs"]
mod snowflake_warehouse_tests;

mod mail;
pub use mail::MailSpec;

use std::path::{Path, PathBuf};

use std::time::{Duration, Instant};

use toml::{Table, Value};

use crate::definition::{self, substitute};

use crate::runner::{self, RunOptions};

use crate::suggest::closest;

#[path = "snowflake_staged_replace.rs"]
mod snowflake_staged_replace;

pub use snowflake_staged_replace::validate_template as validate_staged_replacement_template;

/// Action types, as written in the file.
pub const ACTION_TYPES: &[&str] = &[
    "pipeline",
    "workflow",
    "sql",
    "snowflake-warehouse",
    "snowflake-replace-staged",
    "publish-s3",
    "file-exists",
    "file-fresh",
    "folder-empty",
    "file-metrics",
    "copy-files",
    "sftp-get",
    "sftp-put",
    "move-files",
    "delete-files",
    "create-folder",
    "log",
    "wait",
    "notify",
    "mail",
    "success",
    "fail",
    "delete-folder",
    "compare-files",
    "create-file",
    "write-file",
    "set-variables",
    "check",
    "row-count",
    "check-db",
    "check-system",
    "check-table",
    "run-tests",
    "shell",
    "download",
    "check-site",
    "repeat",
    "end-repeat",
    "join",
];

/// How `check` and `row-count` compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Empty,
    NotEmpty,
    In,
    NotIn,
}

impl Compare {
    pub const NAMES: &[&str] = &[
        "equal",
        "not-equal",
        "less",
        "less-or-equal",
        "greater",
        "greater-or-equal",
        "contains",
        "not-contains",
        "starts-with",
        "ends-with",
        "empty",
        "not-empty",
        "in",
        "not-in",
    ];
    const ALL: &[Compare] = &[
        Compare::Equal,
        Compare::NotEqual,
        Compare::Less,
        Compare::LessOrEqual,
        Compare::Greater,
        Compare::GreaterOrEqual,
        Compare::Contains,
        Compare::NotContains,
        Compare::StartsWith,
        Compare::EndsWith,
        Compare::Empty,
        Compare::NotEmpty,
        Compare::In,
        Compare::NotIn,
    ];

    pub fn name(self) -> &'static str {
        Compare::NAMES[Compare::ALL.iter().position(|c| *c == self).unwrap()]
    }

    pub fn parse(s: &str) -> Option<Compare> {
        Compare::NAMES
            .iter()
            .position(|n| *n == s)
            .map(|i| Compare::ALL[i])
    }

    /// Whether this needs a `to` value.
    pub fn needs_value(self) -> bool {
        !matches!(self, Compare::Empty | Compare::NotEmpty)
    }

    /// Compares `v` with `to`: as numbers when `numbers` (or when both are
    /// numbers for the order comparisons), as text otherwise. `in` takes a
    /// comma-separated list.
    pub fn test(self, v: &str, to: &str, numbers: bool) -> Result<bool, String> {
        let num = |s: &str| -> Result<rust_decimal::Decimal, String> {
            s.trim()
                .parse::<rust_decimal::Decimal>()
                .or_else(|_| rust_decimal::Decimal::from_scientific(s.trim()))
                .map_err(|_| format!("`{s}` is not a number"))
        };
        let both = num(v).is_ok() && num(to).is_ok();
        let order = |f: fn(std::cmp::Ordering) -> bool| -> Result<bool, String> {
            if numbers || both {
                Ok(f(num(v)?.cmp(&num(to)?)))
            } else {
                Ok(f(v.cmp(to)))
            }
        };
        let list = || to.split(',').map(str::trim).collect::<Vec<_>>();
        let member = |v: &str| -> Result<bool, String> {
            if numbers {
                let x = num(v)?;
                for item in list() {
                    if num(item)? == x {
                        return Ok(true);
                    }
                }
                Ok(false)
            } else {
                Ok(list().contains(&v.trim()))
            }
        };
        Ok(match self {
            Compare::Equal => order(|o| o.is_eq())?,
            Compare::NotEqual => order(|o| o.is_ne())?,
            Compare::Less => order(|o| o.is_lt())?,
            Compare::LessOrEqual => order(|o| o.is_le())?,
            Compare::Greater => order(|o| o.is_gt())?,
            Compare::GreaterOrEqual => order(|o| o.is_ge())?,
            Compare::Contains => v.contains(to),
            Compare::NotContains => !v.contains(to),
            Compare::StartsWith => v.starts_with(to),
            Compare::EndsWith => v.ends_with(to),
            Compare::Empty => v.is_empty(),
            Compare::NotEmpty => !v.is_empty(),
            Compare::In => member(v)?,
            Compare::NotIn => !member(v)?,
        })
    }

    fn sign(self) -> &'static str {
        match self {
            Compare::Equal => "=",
            Compare::NotEqual => "<>",
            Compare::Less => "<",
            Compare::LessOrEqual => "<=",
            Compare::Greater => ">",
            Compare::GreaterOrEqual => ">=",
            other => other.name(),
        }
    }
}

/// Keys every action may have.
const COMMON_KEYS: &[&str] = &["name", "type", "note", "retries", "retry-wait", "parallel"];

/// What copying or moving does when the target file exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IfExists {
    /// The action fails (nothing more is copied).
    #[default]
    Fail,
    Overwrite,
    /// Leaves both files as they are and goes on.
    Skip,
    /// Copies under a free name: `name_1.csv`, `name_2.csv`, ...
    Rename,
}

impl IfExists {
    pub const NAMES: [&'static str; 4] = ["fail", "overwrite", "skip", "rename"];

    pub fn name(self) -> &'static str {
        match self {
            IfExists::Fail => "fail",
            IfExists::Overwrite => "overwrite",
            IfExists::Skip => "skip",
            IfExists::Rename => "rename",
        }
    }

    pub fn parse(s: &str) -> Option<IfExists> {
        Some(match s {
            "fail" | "error" => IfExists::Fail,
            "overwrite" | "replace" => IfExists::Overwrite,
            "skip" | "keep" => IfExists::Skip,
            "rename" | "unique" => IfExists::Rename,
            _ => return None,
        })
    }
}

/// When a hop is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Success,
    Missing,
    DataFailure,
    Failure,
    Always,
}

impl When {
    fn name(self) -> &'static str {
        match self {
            When::Success => "success",
            When::Failure => "failure",
            When::Missing => "missing",
            When::DataFailure => "data-failure",
            When::Always => "always",
        }
    }
}

/// Folder-to-folder SFTP transfer settings. Passwords are variable references.
#[derive(Debug, Clone, PartialEq)]
pub struct SftpAction {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: Option<String>,
    pub remote: String,
    pub local: String,
    pub pattern: String,
    pub preserve_time: bool,
    pub create_target: bool,
    pub fail_if_empty: bool,
}

/// How a parent waits for a child pipeline or workflow.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ChildWait {
    #[default]
    UntilFinished,
    Detached,
    Timeout(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActionKind {
    /// Runs a pipeline definition; `params` are passed to it.
    Pipeline {
        file: String,
        params: Vec<(String, String)>,
        wait: ChildWait,
        fail_on_rejected: bool,
        /// Store the successful child's total output row count in this variable.
        output_count_variable: Option<String>,
        /// Check that a selected fallback child retains its safety settings.
        fallback_check: Option<String>,
    },
    /// Runs a pipeline or workflow once for each result row, one after
    /// another, with that row as its result rows.
    PipelineEachRow {
        file: String,
        params: Vec<(String, String)>,
        /// Parameters taken from a column of the row: (parameter, column).
        row_params: Vec<(String, String)>,
    },
    /// Publish one already validated local file at a new S3 key.
    PublishS3 {
        file: String,
        to: String,
        /// Set only after publication succeeds.
        result_variable: Option<String>,
    },
    /// Runs another workflow.
    Workflow {
        file: String,
        params: Vec<(String, String)>,
        wait: ChildWait,
    },
    /// Runs statements (separated by `;`) in one connection.
    Sql {
        url: String,
        /// The statements (empty when they come from `file`).
        sql: String,
        /// A file holding the statements, read when the action runs.
        file: Option<String>,
        /// Only these placeholder names are expanded. None uses the legacy rule.
        variables: Option<Vec<String>>,
    },
    /// Replace exact tuples from a manifest of staged CSV files.
    SnowflakeReplaceStaged {
        file: String,
        /// Keep this action's failure in the parent result after failure hops.
        retain_failure: bool,
        /// Fail before connecting if the reviewed manifest has changed.
        manifest_sha256: Option<String>,
        /// Name of the Snowflake connection (default: the unnamed one).
        connection: Option<String>,
    },
    /// Inspect or change the state and size of a Snowflake warehouse.
    SnowflakeWarehouse {
        warehouse: String,
        operation: String,
        size: Option<String>,
        /// Name of the Snowflake connection (default: the unnamed one).
        connection: Option<String>,
    },
    /// Succeeds when the file or folder exists.
    FileExists {
        file: String,
        nonempty: bool,
        allow_missing: bool,
    },
    /// Succeeds when the newest file `file` names was changed less than
    /// `max_age` ago (`90s`, `30m`, `24h`, `2d`, `1d12h`).
    FileFresh {
        file: String,
        max_age: String,
        allow_missing: bool,
    },
    /// Succeeds if the folder contains no matching regular files.
    FolderEmpty {
        folder: String,
        regex: Option<String>,
        subfolders: bool,
    },
    /// Compare the count or total size of files from one local source.
    FileMetrics {
        source: String,
        regex: Option<String>,
        subfolders: bool,
        size: bool,
        scale: u64,
        is: Compare,
        value: String,
    },
    /// Send or receive matching files over SFTP.
    SftpGet(Box<SftpAction>),
    SftpPut(Box<SftpAction>),
    /// Copies the files matching `files` (`*` and `?` in the last part, or
    /// a folder: the files in it) into the folder `to`.
    CopyFiles {
        files: String,
        to: String,
        /// When a file of the same name is already there.
        if_exists: IfExists,
        /// Also files in folders below, into the same folders below `to`.
        subfolders: bool,
        /// `to` names the target file (exactly one file may match).
        to_file: bool,
    },
    MoveFiles {
        files: String,
        to: String,
        if_exists: IfExists,
        subfolders: bool,
        to_file: bool,
    },
    /// Deletes the files matching `files` (with `subfolders`, also in the
    /// folders below); none matching is a success.
    DeleteFiles {
        files: String,
        subfolders: bool,
    },
    CreateFolder {
        folder: String,
    },
    /// Writes a line to the run's output.
    Log {
        text: String,
    },
    Wait {
        seconds: u64,
    },
    /// Posts `{"text": ...}` (Slack / Teams / generic webhooks) to `url`.
    Notify {
        url: String,
        text: String,
    },
    /// Sends one e-mail over SMTP.
    Mail(Box<MailSpec>),
    /// Deletes a folder and everything in it; a missing folder is a
    /// success.
    DeleteFolder {
        folder: String,
    },
    /// Succeeds when the two files have the same bytes.
    CompareFiles {
        file: String,
        other: String,
    },
    /// Creates an empty file.
    CreateFile {
        file: String,
        /// Fail when it exists (default: keep it as it is).
        fail_if_exists: bool,
    },
    /// Saves what a URL answers (HTTP GET) to a file.
    Download(Box<Download>),
    /// Succeeds when every site answers as expected and its certificate is
    /// not about to expire.
    CheckSite(CheckSite),
    /// Runs a pipeline or workflow again and again until a value is set,
    /// an `end-repeat` action in it runs, or it fails.
    Repeat(Box<Repeat>),
    /// Tells the `repeat` action running this workflow to stop after this
    /// run.
    EndRepeat,
    /// Writes `text` (UTF-8) to a file.
    WriteFile {
        file: String,
        text: String,
        append: bool,
    },
    /// Sets values for the actions after it (and the workflows and
    /// pipelines they run, for the parameters those declare).
    SetVariables {
        values: Vec<(String, String)>,
    },
    /// Succeeds when `value` compares with `to` as `is` says.
    Check {
        value: String,
        is: Compare,
        to: Option<String>,
        /// Compare as numbers.
        numbers: bool,
    },
    /// Counts the rows of a table or query and compares the count.
    RowCount {
        url: String,
        table: Option<String>,
        query: Option<String>,
        is: Compare,
        to: i64,
    },
    /// Runs pipeline tests ([`crate::unit_test`]); succeeds when all pass.
    RunTests {
        files: Vec<String>,
    },
    /// Succeeds when every connection opens.
    CheckDb {
        urls: Vec<String>,
    },
    /// Succeeds while the CPU, memory and disk use of this computer are
    /// below the limits.
    CheckSystem(SystemCheck),
    /// Succeeds while a table's row count, its change since the last run and
    /// the age of its newest date are within the limits.
    CheckTable(Box<TableCheck>),
    /// Runs a command (`sh -c` on Linux and macOS, `cmd /C` on Windows);
    /// succeeds when it exits with 0.
    Shell {
        command: String,
        program: Option<String>,
        arguments: Vec<String>,
        /// Working folder (default: the workflow's folder).
        folder: Option<String>,
        /// Seconds after which it is stopped, with every program it started
        /// (a number or `${NAME}`; none: no limit).
        timeout: Option<String>,
        /// What the output is written in (none: found out from the output).
        encoding: Option<hoppin_encoding::TextEncoding>,
    },
    /// Ends the workflow with success.
    Success,
    /// Waits for every action with a hop into it, then goes on once: a
    /// success when each of them reached it (Hop's Join).
    Join,
    /// Ends the workflow with a failure and `message`.
    Fail {
        message: Option<String>,
    },
}

impl ActionKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            ActionKind::Pipeline { .. } => "pipeline",
            ActionKind::PipelineEachRow { .. } => "pipeline-each-row",
            ActionKind::Workflow { .. } => "workflow",
            ActionKind::Sql { .. } => "sql",
            ActionKind::PublishS3 { .. } => "publish-s3",
            ActionKind::SnowflakeReplaceStaged { .. } => "snowflake-replace-staged",
            ActionKind::SnowflakeWarehouse { .. } => "snowflake-warehouse",
            ActionKind::FileExists { .. } => "file-exists",
            ActionKind::FileFresh { .. } => "file-fresh",
            ActionKind::FolderEmpty { .. } => "folder-empty",
            ActionKind::FileMetrics { .. } => "file-metrics",
            ActionKind::SftpGet(_) => "sftp-get",
            ActionKind::SftpPut(_) => "sftp-put",
            ActionKind::CopyFiles { .. } => "copy-files",
            ActionKind::MoveFiles { .. } => "move-files",
            ActionKind::DeleteFiles { .. } => "delete-files",
            ActionKind::CreateFolder { .. } => "create-folder",
            ActionKind::Log { .. } => "log",
            ActionKind::Wait { .. } => "wait",
            ActionKind::Notify { .. } => "notify",
            ActionKind::Mail(_) => "mail",
            ActionKind::Success => "success",
            ActionKind::Join => "join",
            ActionKind::Fail { .. } => "fail",
            ActionKind::DeleteFolder { .. } => "delete-folder",
            ActionKind::CompareFiles { .. } => "compare-files",
            ActionKind::CreateFile { .. } => "create-file",
            ActionKind::WriteFile { .. } => "write-file",
            ActionKind::Download(_) => "download",
            ActionKind::CheckSite(_) => "check-site",
            ActionKind::Repeat(_) => "repeat",
            ActionKind::EndRepeat => "end-repeat",
            ActionKind::SetVariables { .. } => "set-variables",
            ActionKind::Check { .. } => "check",
            ActionKind::RowCount { .. } => "row-count",
            ActionKind::CheckDb { .. } => "check-db",
            ActionKind::CheckSystem(_) => "check-system",
            ActionKind::CheckTable(_) => "check-table",
            ActionKind::RunTests { .. } => "run-tests",
            ActionKind::Shell { .. } => "shell",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionDef {
    pub name: String,
    pub kind: ActionKind,
    /// Why the importer could not carry everything over.
    pub note: Option<String>,
    /// Runs again up to this many times when it fails.
    pub retries: u32,
    /// Seconds between tries.
    pub retry_wait: u64,
    /// Follows its hops at the same time and waits for all of them.
    pub parallel: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowHop {
    pub from: String,
    pub to: String,
    pub when: When,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkflowDef {
    pub name: String,
    pub description: Option<String>,
    /// Labels to find and group definitions by; not used when running.
    pub tags: Vec<String>,
    /// Design-check findings meant that way: `code@action`.
    pub accept_findings: Vec<String>,
    pub keep_failures: bool,
    pub parameters: Vec<(String, String)>,
    pub actions: Vec<ActionDef>,
    pub hops: Vec<WorkflowHop>,
    /// Where each action is drawn in the web UI's editor (`[layout]`,
    /// `action name = [x, y]`), as in pipelines. Not used when running.
    pub layout: definition::Layout,
    pub canvas_notes: Vec<definition::CanvasNote>,
    pub setting_notes: Vec<definition::SettingNote>,
    pub source_comments: Vec<definition::SourceComment>,
}

/// Whether definition text is a workflow (it has `[[actions]]`).
pub fn is_workflow(src: &str) -> bool {
    src.parse::<Table>()
        .map(|t| t.contains_key("actions"))
        .unwrap_or(false)
}

pub fn read(path: &Path) -> Result<WorkflowDef, String> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse(&src).map_err(|e| format!("{}: {e}", path.display()))
}

/// Keys every action takes, after its own (see [`action_keys`]).
pub const ACTION_COMMON_KEYS: &[&str] = &["retries", "retry-wait", "parallel", "note"];

/// What one action did.
#[derive(Debug, Clone)]
pub struct ActionReport {
    pub name: String,
    pub kind: &'static str,
    pub ok: bool,
    /// A summary (rows read and written, files copied) or the error.
    pub message: String,
    pub elapsed: Duration,
    /// Child workflows: depth below the top workflow.
    pub depth: usize,
    pub missing: bool,
    pub data_failure: bool,
    pub counts: Option<PipelineCounts>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PipelineCounts {
    pub read: u64,
    pub output_rows: u64,
    pub excluded: u64,
    pub rejected: u64,
}

#[derive(Debug, Clone)]
pub struct WorkflowResult {
    pub references: Vec<crate::reference::ReferenceUse>,
    pub ok: bool,
    pub run_id: String,
    pub actions: Vec<ActionReport>,
    pub elapsed: Duration,
    /// The values at the end (parameters and `set-variables`).
    pub values: Vec<(String, String)>,
    /// An `end-repeat` action ran.
    pub end_repeat: bool,
    /// The rows the last pipeline handed on (`to-result`).
    pub rows: Option<crate::flow::ResultRows>,
}

/// Most actions one run may start (a loop of hops stops here).
const MAX_RUNS: usize = 10_000;

/// Most nested workflows.
const MAX_DEPTH: usize = 16;

struct Ctx<'a> {
    def: &'a WorkflowDef,
    base: &'a Path,
    opts: &'a RunOptions,
    values: Vec<(String, String)>,
    reports: Vec<ActionReport>,
    runs: usize,
    depth: usize,
    run_id: &'a str,
    /// `success` / `fail` actions end the workflow.
    stop: Option<bool>,
    /// Rows the last pipeline handed on (`to-result`), for the next one's
    /// `from-result` steps.
    rows: Option<crate::flow::ResultRows>,
    /// `join` actions: how many hops reached each one so far.
    arrivals: std::collections::HashMap<usize, usize>,
    /// Inside a parallel branch: a `join` ends the branch, and the action
    /// that started the branches goes on from it.
    in_branch: bool,
    /// A `join` that all branches are done with, run once now.
    resolving: Option<usize>,
    /// An `end-repeat` action ran.
    end_repeat: bool,
    /// What the last child workflow ended with (for `repeat`).
    child: Option<(bool, Vec<(String, String)>)>,
    counts: Option<PipelineCounts>,
    missing: bool,
    data_failure: bool,
}

/// Posts `{"text": ..., "workflow": ...}` to a webhook. The URL is left out
/// of errors (it often holds a token).
/// A `repeat` action's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Repeat {
    /// The pipeline or workflow to run.
    pub file: String,
    pub params: Vec<(String, String)>,
    /// Stop once this value is set (not empty), or equals `until_value`.
    pub until: Option<String>,
    pub until_value: Option<String>,
    /// Seconds between runs.
    pub wait: u64,
    /// Most runs (default 10,000); reaching it fails the action.
    pub max: Option<u64>,
}

/// A `download` action's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub url: String,
    pub file: String,
    pub headers: Vec<(String, String)>,
    pub append: bool,
    /// `http://host:port` (otherwise HTTP_PROXY / HTTPS_PROXY are used).
    pub proxy: Option<String>,
    /// Accept any TLS certificate (self-signed test servers).
    pub insecure: bool,
}

/// A `check-site` action's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckSite {
    pub urls: Vec<String>,
    /// HTTP statuses that are fine (none: any 2xx, after redirects).
    pub status: Vec<u16>,
    /// Fails when the certificate has fewer days than this left.
    pub cert_days: Option<u32>,
    /// Seconds to wait for a site.
    pub timeout: Option<u64>,
    /// Gets the message (what is wrong, or what was found).
    pub result_variable: Option<String>,
}

/// Only an absent entry in a readable directory is treated as missing.
pub(crate) fn checked_files(path: &Path, nonempty: bool) -> Result<bool, String> {
    let error =
        |path: &Path, message: &dyn std::fmt::Display| format!("{}: {message}", path.display());
    let check = |path: &Path, metadata: std::fs::Metadata| {
        if nonempty && (!metadata.is_file() || metadata.len() == 0) {
            Err(error(path, &"expected a nonempty regular file"))
        } else {
            Ok(())
        }
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path.file_name().and_then(|name| name.to_str());
    if let Some(pattern) = name.filter(|name| name.contains(['*', '?'])) {
        let mut found = false;
        for entry in std::fs::read_dir(parent).map_err(|e| error(parent, &e))? {
            let entry = entry.map_err(|e| error(parent, &e))?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| wildcard(pattern, name))
            {
                let path = entry.path();
                check(
                    &path,
                    std::fs::metadata(&path).map_err(|e| error(&path, &e))?,
                )?;
                found = true;
            }
        }
        return Ok(found);
    }
    match std::fs::metadata(path) {
        Ok(metadata) => {
            check(path, metadata)?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if std::fs::symlink_metadata(path).is_ok() {
                return Err(error(path, &e));
            }
            // A missing or inaccessible directory/share is an operational error.
            std::fs::read_dir(parent).map_err(|e| error(parent, &e))?;
            Ok(false)
        }
        Err(e) => Err(error(path, &e)),
    }
}

mod actions;
mod files;
mod parse;
mod run;
pub(crate) mod shell;
mod system;
mod table;
mod write;

pub use system::SystemCheck;
pub use table::TableCheck;

pub(crate) use files::wildcard;
pub use parse::{action_keys, parse};
#[cfg(test)]
use run::{child_task, snowflake_warehouse_sql, validate_fallback_pipeline};
pub use run::{protect_notification_pipeline, run};

#[cfg(test)]
#[path = "../tests/unit/workflow_child_wait_tests.rs"]
mod child_wait_tests;
#[cfg(test)]
#[path = "../tests/unit/workflow_file_tests.rs"]
mod file_tests;
#[cfg(test)]
#[path = "../tests/unit/workflow_tests.rs"]
mod tests;
