//! Workflows: actions (run a pipeline or another workflow, run SQL, check,
//! copy, move or delete files, ...) joined by hops that are followed when
//! an action succeeds, fails, or always, like Apache Hop workflows.
//!
//! A workflow starts at the actions no hop leads to, in file order. After
//! an action, its hops are followed in file order, one after the other;
//! an action reached by several hops runs each time. The workflow's result
//! is the result of the last action run, as in Hop.

#[cfg(test)]
#[path = "snowflake_warehouse_tests.rs"]
mod snowflake_warehouse_tests;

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
    "run-tests",
    "shell",
    "download",
    "repeat",
    "end-repeat",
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
    },
    /// Inspect or change the state and size of a Snowflake warehouse.
    SnowflakeWarehouse {
        warehouse: String,
        operation: String,
        size: Option<String>,
    },
    /// Succeeds when the file or folder exists.
    FileExists {
        file: String,
        nonempty: bool,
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
    /// Runs a command (`sh -c` on Linux and macOS, `cmd /C` on Windows);
    /// succeeds when it exits with 0.
    Shell {
        command: String,
        program: Option<String>,
        arguments: Vec<String>,
        /// Working folder (default: the workflow's folder).
        folder: Option<String>,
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
            ActionKind::Workflow { .. } => "workflow",
            ActionKind::Sql { .. } => "sql",
            ActionKind::PublishS3 { .. } => "publish-s3",
            ActionKind::SnowflakeReplaceStaged { .. } => "snowflake-replace-staged",
            ActionKind::SnowflakeWarehouse { .. } => "snowflake-warehouse",
            ActionKind::FileExists { .. } => "file-exists",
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
            ActionKind::Success => "success",
            ActionKind::Join => "join",
            ActionKind::Fail { .. } => "fail",
            ActionKind::DeleteFolder { .. } => "delete-folder",
            ActionKind::CompareFiles { .. } => "compare-files",
            ActionKind::CreateFile { .. } => "create-file",
            ActionKind::WriteFile { .. } => "write-file",
            ActionKind::Download(_) => "download",
            ActionKind::Repeat(_) => "repeat",
            ActionKind::EndRepeat => "end-repeat",
            ActionKind::SetVariables { .. } => "set-variables",
            ActionKind::Check { .. } => "check",
            ActionKind::RowCount { .. } => "row-count",
            ActionKind::CheckDb { .. } => "check-db",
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

fn text(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Boolean(b) => Ok(b.to_string()),
        _ => Err(format!("{what} must be text, for example \"value\"")),
    }
}

fn unknown_key(k: &str, allowed: &[&str], what: &str) -> String {
    let hint = closest(k, allowed.iter().copied())
        .map(|c| format!("did you mean `{c}`? "))
        .unwrap_or_default();
    format!(
        "unknown key `{k}` in {what} ({hint}keys: {})",
        allowed.join(", ")
    )
}

pub fn parse(src: &str) -> Result<WorkflowDef, String> {
    let root: Table = src.parse().map_err(|e: toml::de::Error| {
        format!("not a valid workflow file: {}", e.to_string().trim())
    })?;
    const TOP: &[&str] = &[
        "format",
        "name",
        "parameters",
        "actions",
        "hops",
        "layout",
        "canvas_notes",
        "setting_notes",
        "source_comments",
        "keep-failures",
    ];
    for k in root.keys() {
        if !TOP.contains(&k.as_str()) {
            return Err(unknown_key(k, TOP, "the workflow"));
        }
    }
    if let Some(f) = root.get("format")
        && f.as_integer() != Some(1)
    {
        return Err("format must be 1".into());
    }
    let mut def = WorkflowDef {
        name: match root.get("name") {
            Some(v) => text(v, "name")?,
            None => String::new(),
        },
        keep_failures: root
            .get("keep-failures")
            .map(|v| v.as_bool().ok_or("keep-failures must be true or false"))
            .transpose()?
            .unwrap_or(false),
        ..WorkflowDef::default()
    };
    if let Some(p) = root.get("parameters") {
        let Value::Table(t) = p else {
            return Err("[parameters] must be a table of NAME = \"default\"".into());
        };
        for (k, v) in t {
            def.parameters
                .push((k.clone(), text(v, &format!("parameters.{k}"))?));
        }
    }
    let Some(Value::Array(actions)) = root.get("actions") else {
        return Err("a workflow needs [[actions]]".into());
    };
    for (i, a) in actions.iter().enumerate() {
        let Value::Table(t) = a else {
            return Err(format!("actions[{}] must be a table", i + 1));
        };
        def.actions.push(action(t, i)?);
    }
    if let Some(h) = root.get("hops") {
        let Value::Array(hops) = h else {
            return Err("[[hops]] must be a list of tables".into());
        };
        for (i, h) in hops.iter().enumerate() {
            let what = format!("hops[{}]", i + 1);
            let Value::Table(t) = h else {
                return Err(format!("{what} must be a table"));
            };
            for k in t.keys() {
                if !["from", "to", "when"].contains(&k.as_str()) {
                    return Err(format!(
                        "{what}: {}",
                        unknown_key(k, &["from", "to", "when"], "a hop")
                    ));
                }
            }
            let get = |k: &str| -> Result<String, String> {
                t.get(k)
                    .map(|v| text(v, k))
                    .transpose()?
                    .ok_or_else(|| format!("{what} needs `{k}`"))
            };
            let when = match t
                .get("when")
                .map(|v| text(v, "when"))
                .transpose()?
                .as_deref()
            {
                None | Some("success") => When::Success,
                Some("failure") => When::Failure,
                Some("missing") => When::Missing,
                Some("data-failure") => When::DataFailure,
                Some("always") => When::Always,
                Some(other) => {
                    return Err(format!(
                        "{what}: when = \"{other}\": write \"success\", \"failure\", \"missing\", \"data-failure\" or \"always\""
                    ));
                }
            };
            def.hops.push(WorkflowHop {
                from: get("from")?,
                to: get("to")?,
                when,
            });
        }
    }
    if let Some(comments) = root.get("source_comments") {
        def.source_comments = definition::parse_source_comments(comments)?;
    }
    if let Some(notes) = root.get("setting_notes") {
        def.setting_notes = definition::parse_setting_notes(notes)?;
    }
    if let Some(notes) = root.get("canvas_notes") {
        def.canvas_notes = definition::parse_canvas_notes(notes)?;
    }
    if let Some(l) = root.get("layout") {
        def.layout = definition::parse_layout(l)?;
    }
    check(&def)?;
    Ok(def)
}

/// The keys an action type takes besides `name`, `type`, `note`,
/// `retries`, `retry-wait` and `parallel`; `None` for an unknown type.
pub fn action_keys(ty: &str) -> Option<&'static [&'static str]> {
    Some(match ty {
        "pipeline" => &[
            "file",
            "params",
            "wait",
            "timeout-ms",
            "fail-on-rejected",
            "output-count-variable",
            "fallback-check",
        ],
        "workflow" => &["file", "params", "wait", "timeout-ms"],
        "sql" => &["url", "sql", "file", "variables"],
        "publish-s3" => &["file", "to", "result-variable"],
        "snowflake-replace-staged" => &["file", "retain-failure", "manifest-sha256"],
        "snowflake-warehouse" => &["warehouse", "operation", "size"],
        "file-exists" => &["file", "nonempty", "allow-missing"],
        "folder-empty" => &["folder", "regex", "subfolders"],
        "file-metrics" => &[
            "source",
            "regex",
            "subfolders",
            "metric",
            "scale",
            "is",
            "value",
        ],
        "sftp-get" | "sftp-put" => &[
            "host",
            "port",
            "user",
            "password",
            "remote",
            "local",
            "pattern",
            "preserve-time",
            "create-target",
            "fail-if-empty",
        ],
        "copy-files" | "move-files" => &[
            "files",
            "to",
            "if-exists",
            "overwrite",
            "subfolders",
            "to-file",
        ],
        "delete-files" => &["files", "subfolders"],
        "create-folder" => &["folder"],
        "log" => &["text"],
        "wait" => &["seconds"],
        "notify" => &["url", "text"],
        "success" => &[],
        "join" => &[],
        "fail" => &["message"],
        "delete-folder" => &["folder"],
        "compare-files" => &["file", "other"],
        "create-file" => &["file", "fail-if-exists"],
        "write-file" => &["file", "text", "append"],
        "download" => &["url", "file", "headers", "append", "proxy", "insecure"],
        "repeat" => &["file", "params", "until", "until-value", "wait", "max"],
        "end-repeat" => &[],
        "set-variables" => &["values"],
        "check" => &["value", "is", "to", "as"],
        "row-count" => &["url", "table", "query", "is", "to"],
        "check-db" => &["url", "urls"],
        "run-tests" => &["file", "files"],
        "shell" => &["command", "program", "arguments", "folder"],
        _ => return None,
    })
}

/// Keys every action takes, after its own (see [`action_keys`]).
pub const ACTION_COMMON_KEYS: &[&str] = &["retries", "retry-wait", "parallel", "note"];

fn action(t: &Table, i: usize) -> Result<ActionDef, String> {
    let get = |k: &str| t.get(k).or_else(|| t.get(&k.replace('-', "_")));
    let name = match get("name") {
        Some(v) => text(v, "name")?,
        None => return Err(format!("actions[{}] needs a `name`", i + 1)),
    };
    let what = format!("action `{name}`");
    let ty = match get("type") {
        Some(v) => text(v, "type")?,
        None => {
            return Err(format!(
                "{what} needs a `type` ({})",
                ACTION_TYPES.join(", ")
            ));
        }
    };
    let allowed: &[&str] = match action_keys(&ty) {
        Some(k) => k,
        None => {
            let hint = closest(&ty, ACTION_TYPES.iter().copied())
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "{what}: unknown type `{ty}` ({hint}types: {})",
                ACTION_TYPES.join(", ")
            ));
        }
    };
    for k in t.keys() {
        let k2 = k.replace('_', "-");
        if !COMMON_KEYS.contains(&k2.as_str()) && !allowed.contains(&k2.as_str()) {
            let keys: Vec<&str> = allowed.iter().chain(&COMMON_KEYS[3..]).copied().collect();
            return Err(format!(
                "{what}: {}",
                unknown_key(k, &keys, &format!("a {ty} action"))
            ));
        }
    }
    let req = |k: &str| -> Result<String, String> {
        match get(k) {
            Some(v) => text(v, k).map_err(|e| format!("{what}: {e}")),
            None => Err(format!("{what}: a {ty} action needs `{k}`")),
        }
    };
    let opt = |k: &str| -> Result<Option<String>, String> {
        get(k)
            .map(|v| text(v, k))
            .transpose()
            .map_err(|e| format!("{what}: {e}"))
    };
    let flag = |k: &str| -> Result<bool, String> {
        match get(k) {
            None => Ok(false),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{what}: `{k}` is true or false")),
        }
    };
    let params = || -> Result<Vec<(String, String)>, String> {
        match get("params") {
            None => Ok(Vec::new()),
            Some(Value::Table(p)) => p
                .iter()
                .map(|(k, v)| Ok((k.clone(), text(v, &format!("params.{k}"))?)))
                .collect::<Result<_, String>>()
                .map_err(|e| format!("{what}: {e}")),
            Some(_) => Err(format!(
                "{what}: params must be a table, for example params = {{ YM = \"${{YM}}\" }}"
            )),
        }
    };
    let child_wait = || -> Result<ChildWait, String> {
        let wait = match get("wait") {
            None => true,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `wait` is true or false")),
        };
        let timeout = opt("timeout-ms")?;
        match (wait, timeout) {
            (false, Some(_)) => Err(format!("{what}: `timeout-ms` requires `wait = true`")),
            (false, None) => Ok(ChildWait::Detached),
            (true, None) => Ok(ChildWait::UntilFinished),
            (true, Some(value)) => Ok(ChildWait::Timeout(value)),
        }
    };
    let kind = match ty.as_str() {
        "pipeline" => {
            let wait = child_wait()?;
            let output_count_variable = opt("output-count-variable")?;
            let fallback_check = opt("fallback-check")?;
            if fallback_check
                .as_deref()
                .is_some_and(|value| !matches!(value, "candidate" | "copy" | "notification"))
            {
                return Err(format!(
                    "{what}: fallback-check must be candidate, copy or notification"
                ));
            }
            if wait == ChildWait::Detached && output_count_variable.is_some() {
                return Err(format!(
                    "{what}: output-count-variable requires waiting for the child"
                ));
            }
            ActionKind::Pipeline {
                file: req("file")?,
                params: params()?,
                wait,
                fail_on_rejected: flag("fail-on-rejected")?,
                output_count_variable,
                fallback_check,
            }
        }
        "workflow" => ActionKind::Workflow {
            file: req("file")?,
            params: params()?,
            wait: child_wait()?,
        },
        "publish-s3" => ActionKind::PublishS3 {
            file: req("file")?,
            to: req("to")?,
            result_variable: opt("result-variable")?,
        },
        "sql" => {
            let file = opt("file")?;
            let sql = match (opt("sql")?, &file) {
                (Some(s), None) => s,
                (None, Some(_)) => String::new(),
                (Some(_), Some(_)) => {
                    return Err(format!("{what}: give `sql` or `file`, not both"));
                }
                (None, None) => {
                    return Err(format!(
                        "{what} needs `sql` (the statements) or `file` (a .sql file)"
                    ));
                }
            };
            ActionKind::Sql {
                url: req("url")?,
                sql,
                file,
                variables: get("variables")
                    .map(|v| definition::list(v, "variables"))
                    .transpose()?,
            }
        }
        "snowflake-replace-staged" => ActionKind::SnowflakeReplaceStaged {
            file: req("file")?,
            retain_failure: flag("retain-failure")?,
            manifest_sha256: opt("manifest-sha256")?
                .map(|value| definition::parse_sha256(&value).map(|_| value))
                .transpose()?,
        },
        "snowflake-warehouse" => {
            let operation = req("operation")?;
            let warehouse = req("warehouse")?;
            let size = opt("size")?;
            if !matches!(
                operation.as_str(),
                "status" | "resume" | "suspend" | "resize" | "enable" | "disable"
            ) {
                return Err(format!(
                    "{what}: operation must be status, resume, suspend, resize, enable or disable"
                ));
            }
            if (operation == "resize") != size.is_some() {
                return Err(format!("{what}: `size` is required only for resize"));
            }
            ActionKind::SnowflakeWarehouse {
                warehouse,
                operation,
                size,
            }
        }
        "file-exists" => ActionKind::FileExists {
            file: req("file")?,
            nonempty: flag("nonempty")?,
            allow_missing: flag("allow-missing")?,
        },
        "folder-empty" => {
            let regex = opt("regex")?;
            if let Some(pattern) = &regex
                && !pattern.contains("${")
            {
                regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
                    .map_err(|e| format!("{what}: invalid `regex`: {e}"))?;
            }
            ActionKind::FolderEmpty {
                folder: req("folder")?,
                regex,
                subfolders: flag("subfolders")?,
            }
        }
        "file-metrics" => {
            let metric = req("metric")?;
            let size = match metric.as_str() {
                "count" => false,
                "size" => true,
                _ => return Err(format!("{what}: metric must be count or size")),
            };
            let scale = match opt("scale")?.as_deref().unwrap_or("bytes") {
                "bytes" => 1,
                "kbytes" => 1024,
                "mbytes" => 1024 * 1024,
                "gbytes" => 1024 * 1024 * 1024,
                _ => return Err(format!("{what}: unknown size scale")),
            };
            let cmp = req("is")?;
            let is = Compare::parse(&cmp)
                .filter(|v| {
                    matches!(
                        v,
                        Compare::Equal
                            | Compare::NotEqual
                            | Compare::Less
                            | Compare::LessOrEqual
                            | Compare::Greater
                            | Compare::GreaterOrEqual
                    )
                })
                .ok_or_else(|| format!("{what}: unsupported comparison `{cmp}`"))?;
            let regex = opt("regex")?;
            if let Some(r) = &regex
                && !r.contains("${")
            {
                regex::Regex::new(&format!(r"\A(?:{r})\z"))
                    .map_err(|e| format!("{what}: invalid regex: {e}"))?;
            }
            ActionKind::FileMetrics {
                source: req("source")?,
                regex,
                subfolders: flag("subfolders")?,
                size,
                scale,
                is,
                value: req("value")?,
            }
        }
        "sftp-get" | "sftp-put" => {
            let password = opt("password")?;
            if let Some(p) = &password {
                let valid = p
                    .strip_prefix("${")
                    .and_then(|v| v.strip_suffix('}'))
                    .is_some_and(|v| {
                        !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                if !valid {
                    return Err(format!(
                        "{what}: password must be a variable reference such as ${{SFTP_PASSWORD}}"
                    ));
                }
            }
            let spec = Box::new(SftpAction {
                host: req("host")?,
                port: opt("port")?.unwrap_or_else(|| "22".into()),
                user: req("user")?,
                password,
                remote: req("remote")?,
                local: req("local")?,
                pattern: opt("pattern")?.unwrap_or_else(|| ".*".into()),
                preserve_time: flag("preserve-time")?,
                create_target: flag("create-target")?,
                fail_if_empty: flag("fail-if-empty")?,
            });
            if ty == "sftp-get" {
                ActionKind::SftpGet(spec)
            } else {
                ActionKind::SftpPut(spec)
            }
        }
        "copy-files" | "move-files" => {
            let (files, to) = (req("files")?, req("to")?);
            let if_exists = match (opt("if-exists")?, flag("overwrite")?) {
                (Some(v), _) => IfExists::parse(&v.to_ascii_lowercase()).ok_or_else(|| {
                    let hint = closest(&v, IfExists::NAMES.iter().copied())
                        .map(|c| format!("did you mean `{c}`? "))
                        .unwrap_or_default();
                    format!(
                        "{what}: if-exists `{v}` is not known ({hint}write one of {})",
                        IfExists::NAMES.join(", ")
                    )
                })?,
                (None, true) => IfExists::Overwrite,
                (None, false) => IfExists::Fail,
            };
            let (subfolders, to_file) = (flag("subfolders")?, flag("to-file")?);
            if subfolders && to_file {
                return Err(format!(
                    "{what}: `to-file` copies one file, so `subfolders` cannot be used with it"
                ));
            }
            if ty == "copy-files" {
                ActionKind::CopyFiles {
                    files,
                    to,
                    if_exists,
                    subfolders,
                    to_file,
                }
            } else {
                ActionKind::MoveFiles {
                    files,
                    to,
                    if_exists,
                    subfolders,
                    to_file,
                }
            }
        }
        "delete-files" => ActionKind::DeleteFiles {
            files: req("files")?,
            subfolders: flag("subfolders")?,
        },
        "create-folder" => ActionKind::CreateFolder {
            folder: req("folder")?,
        },
        "log" => ActionKind::Log { text: req("text")? },
        "wait" => match get("seconds") {
            Some(Value::Integer(n)) if *n >= 0 => ActionKind::Wait { seconds: *n as u64 },
            _ => {
                return Err(format!(
                    "{what}: a wait action needs `seconds`, for example seconds = 30"
                ));
            }
        },
        "notify" => ActionKind::Notify {
            url: req("url")?,
            text: req("text")?,
        },
        "success" => ActionKind::Success,
        "join" => ActionKind::Join,
        "delete-folder" => ActionKind::DeleteFolder {
            folder: req("folder")?,
        },
        "compare-files" => ActionKind::CompareFiles {
            file: req("file")?,
            other: req("other")?,
        },
        "create-file" => ActionKind::CreateFile {
            file: req("file")?,
            fail_if_exists: flag("fail-if-exists")?,
        },
        "repeat" => {
            let num = |k: &str| -> Result<Option<u64>, String> {
                match get(k) {
                    None => Ok(None),
                    Some(Value::Integer(n)) if *n >= 0 => Ok(Some(*n as u64)),
                    Some(_) => Err(format!(
                        "{what}: `{k}` is a whole number, for example {k} = 5"
                    )),
                }
            };
            let max = num("max")?;
            if max == Some(0) {
                return Err(format!("{what}: `max` is at least 1"));
            }
            ActionKind::Repeat(Box::new(Repeat {
                file: req("file")?,
                params: params()?,
                until: opt("until")?.filter(|u| !u.trim().is_empty()),
                until_value: opt("until-value")?,
                wait: num("wait")?.unwrap_or(0),
                max,
            }))
        }
        "end-repeat" => ActionKind::EndRepeat,
        "download" => ActionKind::Download(Box::new(Download {
            url: req("url")?,
            file: req("file")?,
            headers: match get("headers") {
                None => Vec::new(),
                Some(Value::Table(p)) => p
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), text(v, &format!("headers.{k}"))?)))
                    .collect::<Result<_, String>>()
                    .map_err(|e| format!("{what}: {e}"))?,
                Some(_) => {
                    return Err(format!(
                        "{what}: `headers` is a table, for example headers = {{ Accept = \"text/csv\" }}"
                    ));
                }
            },
            append: flag("append")?,
            proxy: opt("proxy")?,
            insecure: flag("insecure")?,
        })),
        "write-file" => ActionKind::WriteFile {
            file: req("file")?,
            text: req("text")?,
            append: flag("append")?,
        },
        "set-variables" => match get("values") {
            Some(Value::Table(p)) if !p.is_empty() => ActionKind::SetVariables {
                values: p
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), text(v, &format!("values.{k}"))?)))
                    .collect::<Result<_, String>>()
                    .map_err(|e| format!("{what}: {e}"))?,
            },
            _ => {
                return Err(format!(
                    "{what}: a set-variables action needs `values`, for example values = {{ YM = \"202611\" }}"
                ));
            }
        },
        "check" | "row-count" => {
            let is = match opt("is")? {
                None if ty == "row-count" => Compare::Greater,
                None => {
                    return Err(format!(
                        "{what}: a check action needs `is` ({})",
                        Compare::NAMES.join(", ")
                    ));
                }
                Some(v) => Compare::parse(&v.to_ascii_lowercase()).ok_or_else(|| {
                    let hint = closest(&v, Compare::NAMES.iter().copied())
                        .map(|c| format!("did you mean `{c}`? "))
                        .unwrap_or_default();
                    format!(
                        "{what}: is = `{v}` is not known ({hint}write one of {})",
                        Compare::NAMES.join(", ")
                    )
                })?,
            };
            if ty == "check" {
                let to = opt("to")?;
                if is.needs_value() && to.is_none() {
                    return Err(format!(
                        "{what}: is = \"{}\" needs `to`, the value to compare with",
                        is.name()
                    ));
                }
                let numbers = match opt("as")?.as_deref() {
                    None | Some("text") => false,
                    Some("number") => true,
                    Some(other) => {
                        return Err(format!(
                            "{what}: as = `{other}` is not known (write \"text\" or \"number\")"
                        ));
                    }
                };
                ActionKind::Check {
                    value: req("value")?,
                    is,
                    to,
                    numbers,
                }
            } else {
                if !matches!(
                    is,
                    Compare::Equal
                        | Compare::NotEqual
                        | Compare::Less
                        | Compare::LessOrEqual
                        | Compare::Greater
                        | Compare::GreaterOrEqual
                ) {
                    return Err(format!(
                        "{what}: a row count compares with equal, not-equal, less, less-or-equal, greater or greater-or-equal, not {}",
                        is.name()
                    ));
                }
                let (table, query) = (opt("table")?, opt("query")?);
                if table.is_some() == query.is_some() {
                    return Err(format!("{what}: set `table` or `query` (one of them)"));
                }
                ActionKind::RowCount {
                    url: req("url")?,
                    table,
                    query,
                    is,
                    to: match get("to") {
                        None => 0,
                        Some(Value::Integer(n)) => *n,
                        Some(_) => {
                            return Err(format!(
                                "{what}: `to` takes a whole number, for example to = 0"
                            ));
                        }
                    },
                }
            }
        }
        "check-db" => {
            let mut urls = Vec::new();
            if let Some(u) = opt("url")? {
                urls.push(u);
            }
            match get("urls") {
                None => {}
                Some(Value::Array(a)) => {
                    for v in a {
                        urls.push(text(v, "urls").map_err(|e| format!("{what}: {e}"))?);
                    }
                }
                Some(_) => {
                    return Err(format!(
                        "{what}: `urls` is a list, for example urls = [\"${{DWH_URL}}\"]"
                    ));
                }
            }
            if urls.is_empty() {
                return Err(format!("{what}: a check-db action needs `url` or `urls`"));
            }
            ActionKind::CheckDb { urls }
        }
        "run-tests" => {
            let mut files = Vec::new();
            if let Some(f) = opt("file")? {
                files.push(f);
            }
            match get("files") {
                None => {}
                Some(Value::Array(a)) => {
                    for v in a {
                        files.push(text(v, "files").map_err(|e| format!("{what}: {e}"))?);
                    }
                }
                Some(_) => {
                    return Err(format!(
                        "{what}: `files` is a list, for example files = [\"tests/sales.test.toml\"]"
                    ));
                }
            }
            if files.is_empty() {
                return Err(format!(
                    "{what}: a run-tests action needs `file` or `files`"
                ));
            }
            ActionKind::RunTests { files }
        }
        "shell" => {
            let program = opt("program")?;
            let command = opt("command")?;
            if program.is_some() == command.is_some()
                || (program.is_none() && get("arguments").is_some())
            {
                return Err(format!(
                    "{what}: give command or program with optional arguments"
                ));
            }
            let arguments = get("arguments")
                .map(|value| definition::list(value, "arguments"))
                .transpose()?
                .unwrap_or_default();
            ActionKind::Shell {
                command: command.unwrap_or_default(),
                program,
                arguments,
                folder: opt("folder")?,
            }
        }
        _ => ActionKind::Fail {
            message: opt("message")?,
        },
    };
    let count = |k: &str| -> Result<u64, String> {
        match get(k) {
            None => Ok(0),
            Some(Value::Integer(n)) if *n >= 0 => Ok(*n as u64),
            Some(_) => Err(format!(
                "{what}: `{k}` takes a whole number, for example {k} = 3"
            )),
        }
    };
    Ok(ActionDef {
        name,
        kind,
        note: opt("note")?,
        retries: count("retries")?.min(u64::from(u32::MAX)) as u32,
        retry_wait: count("retry-wait")?,
        parallel: flag("parallel")?,
    })
}

fn check(def: &WorkflowDef) -> Result<(), String> {
    if def.actions.is_empty() {
        return Err("the workflow has no actions".into());
    }
    let mut seen = std::collections::HashSet::new();
    for a in &def.actions {
        if !seen.insert(a.name.as_str()) {
            return Err(format!("two actions have the same name `{}`", a.name));
        }
        if let ActionKind::Pipeline {
            fallback_check: Some(role),
            wait,
            ..
        } = &a.kind
            && role == "notification"
            && (*wait != ChildWait::UntilFinished || a.retries != 0 || a.parallel)
        {
            return Err(format!(
                "{}: checked notification must wait without retries or parallel execution",
                a.name
            ));
        }
    }
    let names = || def.actions.iter().map(|a| a.name.as_str());
    for h in &def.hops {
        for n in [&h.from, &h.to] {
            if !seen.contains(n.as_str()) {
                let hint = closest(n, names())
                    .map(|c| format!(" (did you mean `{c}`?)"))
                    .unwrap_or_default();
                return Err(format!(
                    "a hop names action `{n}`, which does not exist{hint}"
                ));
            }
        }
    }
    if starts(def).is_empty() {
        return Err(
            "every action has a hop leading to it, so the workflow has nowhere to start; remove the hop into the first action"
                .into(),
        );
    }
    Ok(())
}

/// Actions no hop leads to, in file order.
fn starts(def: &WorkflowDef) -> Vec<usize> {
    (0..def.actions.len())
        .filter(|&i| !def.hops.iter().any(|h| h.to == def.actions[i].name))
        .collect()
}

impl WorkflowDef {
    /// The definition as TOML text (what `parse` reads back).
    pub fn to_toml(&self) -> String {
        use std::fmt::Write;
        let q = |s: &str| Value::String(s.to_string()).to_string();
        let key = |s: &str| {
            if !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                s.to_string()
            } else {
                q(s)
            }
        };
        let mut o = String::new();
        let _ = writeln!(
            o,
            "# Hoppin workflow (run it with `hoppin run <this file>`)"
        );
        let _ = writeln!(o, "format = 1");
        if !self.name.is_empty() {
            let _ = writeln!(o, "name = {}", q(&self.name));
        }
        if self.keep_failures {
            let _ = writeln!(o, "keep-failures = true");
        }
        if !self.parameters.is_empty() {
            let _ = writeln!(o, "\n[parameters]");
            for (k, v) in &self.parameters {
                let _ = writeln!(o, "{} = {}", key(k), q(v));
            }
        }
        for a in &self.actions {
            let _ = writeln!(o, "\n[[actions]]");
            let _ = writeln!(o, "name = {}", q(&a.name));
            let _ = writeln!(o, "type = {}", q(a.kind.type_name()));
            if let Some(note) = &a.note {
                let _ = writeln!(o, "note = {}", q(note));
            }
            let params = |o: &mut String, p: &[(String, String)]| {
                if !p.is_empty() {
                    let items: Vec<String> = p
                        .iter()
                        .map(|(k, v)| format!("{} = {}", key(k), q(v)))
                        .collect();
                    let _ = writeln!(o, "params = {{ {} }}", items.join(", "));
                }
            };
            match &a.kind {
                ActionKind::Pipeline {
                    file,
                    params: p,
                    wait,
                    ..
                }
                | ActionKind::Workflow {
                    file,
                    params: p,
                    wait,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    params(&mut o, p);
                    if let ActionKind::Pipeline {
                        fail_on_rejected: true,
                        ..
                    } = &a.kind
                    {
                        let _ = writeln!(o, "fail-on-rejected = true");
                    }
                    if let ActionKind::Pipeline {
                        output_count_variable: Some(name),
                        ..
                    } = &a.kind
                    {
                        let _ = writeln!(o, "output-count-variable = {}", q(name));
                    }
                    if let ActionKind::Pipeline {
                        fallback_check: Some(role),
                        ..
                    } = &a.kind
                    {
                        let _ = writeln!(o, "fallback-check = {}", q(role));
                    }
                    match wait {
                        ChildWait::UntilFinished => {}
                        ChildWait::Detached => {
                            let _ = writeln!(o, "wait = false");
                        }
                        ChildWait::Timeout(ms) => {
                            let _ = writeln!(o, "timeout-ms = {}", q(ms));
                        }
                    }
                }
                ActionKind::PublishS3 {
                    file,
                    to,
                    result_variable,
                } => {
                    let _ = writeln!(o, "file = {}\nto = {}", q(file), q(to));
                    if let Some(name) = result_variable {
                        let _ = writeln!(o, "result-variable = {}", q(name));
                    }
                }
                ActionKind::Sql {
                    url,
                    sql,
                    file,
                    variables,
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    if let Some(names) = variables {
                        let values = names.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ");
                        let _ = writeln!(o, "variables = [{values}]");
                    }
                    match file {
                        Some(f) => {
                            let _ = writeln!(o, "file = {}", q(f));
                        }
                        None => {
                            let _ = writeln!(o, "sql = {}", q(sql));
                        }
                    }
                }
                ActionKind::SnowflakeReplaceStaged {
                    file,
                    retain_failure,
                    manifest_sha256,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if *retain_failure {
                        let _ = writeln!(o, "retain-failure = true");
                    }
                    if let Some(hash) = manifest_sha256 {
                        let _ = writeln!(o, "manifest-sha256 = {}", q(hash));
                    }
                }
                ActionKind::SnowflakeWarehouse {
                    warehouse,
                    operation,
                    size,
                } => {
                    let _ = writeln!(
                        o,
                        "warehouse = {}\noperation = {}",
                        q(warehouse),
                        q(operation)
                    );
                    if let Some(size) = size {
                        let _ = writeln!(o, "size = {}", q(size));
                    }
                }
                ActionKind::FileExists {
                    file,
                    nonempty,
                    allow_missing,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if *nonempty {
                        let _ = writeln!(o, "nonempty = true");
                    }
                    if *allow_missing {
                        let _ = writeln!(o, "allow-missing = true");
                    }
                }
                ActionKind::FolderEmpty {
                    folder,
                    regex,
                    subfolders,
                } => {
                    let _ = writeln!(o, "folder = {}", q(folder));
                    if let Some(pattern) = regex {
                        let _ = writeln!(o, "regex = {}", q(pattern));
                    }
                    if *subfolders {
                        let _ = writeln!(o, "subfolders = true");
                    }
                }
                ActionKind::FileMetrics {
                    source,
                    regex,
                    subfolders,
                    size,
                    scale,
                    is,
                    value,
                } => {
                    let _ = writeln!(o, "source = {}", q(source));
                    if let Some(r) = regex {
                        let _ = writeln!(o, "regex = {}", q(r));
                    }
                    if *subfolders {
                        let _ = writeln!(o, "subfolders = true");
                    }
                    let _ = writeln!(o, "metric = {}", q(if *size { "size" } else { "count" }));
                    let unit = match scale {
                        1024 => "kbytes",
                        1048576 => "mbytes",
                        1073741824 => "gbytes",
                        _ => "bytes",
                    };
                    let _ = writeln!(
                        o,
                        "scale = {}\nis = {}\nvalue = {}",
                        q(unit),
                        q(is.name()),
                        q(value)
                    );
                }
                ActionKind::SftpGet(s) | ActionKind::SftpPut(s) => {
                    let _ = writeln!(
                        o,
                        "host = {}\nport = {}\nuser = {}",
                        q(&s.host),
                        q(&s.port),
                        q(&s.user)
                    );
                    if let Some(password) = &s.password {
                        let _ = writeln!(o, "password = {}", q(password));
                    }
                    let _ = writeln!(
                        o,
                        "remote = {}\nlocal = {}\npattern = {}",
                        q(&s.remote),
                        q(&s.local),
                        q(&s.pattern)
                    );
                    if s.preserve_time {
                        let _ = writeln!(o, "preserve-time = true");
                    }
                    if s.create_target {
                        let _ = writeln!(o, "create-target = true");
                    }
                    if s.fail_if_empty {
                        let _ = writeln!(o, "fail-if-empty = true");
                    }
                }
                ActionKind::CopyFiles {
                    files,
                    to,
                    if_exists,
                    subfolders,
                    to_file,
                }
                | ActionKind::MoveFiles {
                    files,
                    to,
                    if_exists,
                    subfolders,
                    to_file,
                } => {
                    let _ = writeln!(o, "files = {}\nto = {}", q(files), q(to));
                    if *if_exists != IfExists::Fail {
                        let _ = writeln!(o, "if-exists = {}", q(if_exists.name()));
                    }
                    if *subfolders {
                        let _ = writeln!(o, "subfolders = true");
                    }
                    if *to_file {
                        let _ = writeln!(o, "to-file = true");
                    }
                }
                ActionKind::DeleteFiles { files, subfolders } => {
                    let _ = writeln!(o, "files = {}", q(files));
                    if *subfolders {
                        let _ = writeln!(o, "subfolders = true");
                    }
                }
                ActionKind::CreateFolder { folder } => {
                    let _ = writeln!(o, "folder = {}", q(folder));
                }
                ActionKind::Log { text } => {
                    let _ = writeln!(o, "text = {}", q(text));
                }
                ActionKind::Wait { seconds } => {
                    let _ = writeln!(o, "seconds = {seconds}");
                }
                ActionKind::Notify { url, text } => {
                    let _ = writeln!(o, "url = {}\ntext = {}", q(url), q(text));
                }
                ActionKind::Success | ActionKind::Join => {}
                ActionKind::Fail { message } => {
                    if let Some(m) = message {
                        let _ = writeln!(o, "message = {}", q(m));
                    }
                }
                ActionKind::DeleteFolder { folder } => {
                    let _ = writeln!(o, "folder = {}", q(folder));
                }
                ActionKind::CompareFiles { file, other } => {
                    let _ = writeln!(o, "file = {}\nother = {}", q(file), q(other));
                }
                ActionKind::CreateFile {
                    file,
                    fail_if_exists,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if *fail_if_exists {
                        let _ = writeln!(o, "fail-if-exists = true");
                    }
                }
                ActionKind::Repeat(r) => {
                    let _ = writeln!(o, "file = {}", q(&r.file));
                    params(&mut o, &r.params);
                    if let Some(u) = &r.until {
                        let _ = writeln!(o, "until = {}", q(u));
                    }
                    if let Some(v) = &r.until_value {
                        let _ = writeln!(o, "until-value = {}", q(v));
                    }
                    if r.wait > 0 {
                        let _ = writeln!(o, "wait = {}", r.wait);
                    }
                    if let Some(m) = r.max {
                        let _ = writeln!(o, "max = {m}");
                    }
                }
                ActionKind::EndRepeat => {}
                ActionKind::Download(d) => {
                    let _ = writeln!(o, "url = {}\nfile = {}", q(&d.url), q(&d.file));
                    if !d.headers.is_empty() {
                        let items: Vec<String> = d
                            .headers
                            .iter()
                            .map(|(k, v)| format!("{} = {}", key(k), q(v)))
                            .collect();
                        let _ = writeln!(o, "headers = {{ {} }}", items.join(", "));
                    }
                    if d.append {
                        let _ = writeln!(o, "append = true");
                    }
                    if let Some(p) = &d.proxy {
                        let _ = writeln!(o, "proxy = {}", q(p));
                    }
                    if d.insecure {
                        let _ = writeln!(o, "insecure = true");
                    }
                }
                ActionKind::WriteFile { file, text, append } => {
                    let _ = writeln!(o, "file = {}\ntext = {}", q(file), q(text));
                    if *append {
                        let _ = writeln!(o, "append = true");
                    }
                }
                ActionKind::SetVariables { values } => {
                    let items: Vec<String> = values
                        .iter()
                        .map(|(k, v)| format!("{} = {}", key(k), q(v)))
                        .collect();
                    let _ = writeln!(o, "values = {{ {} }}", items.join(", "));
                }
                ActionKind::Check {
                    value,
                    is,
                    to,
                    numbers,
                } => {
                    let _ = writeln!(o, "value = {}\nis = {}", q(value), q(is.name()));
                    if let Some(t) = to {
                        let _ = writeln!(o, "to = {}", q(t));
                    }
                    if *numbers {
                        let _ = writeln!(o, "as = \"number\"");
                    }
                }
                ActionKind::RowCount {
                    url,
                    table,
                    query,
                    is,
                    to,
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    if let Some(t) = table {
                        let _ = writeln!(o, "table = {}", q(t));
                    }
                    if let Some(t) = query {
                        let _ = writeln!(o, "query = {}", q(t));
                    }
                    let _ = writeln!(o, "is = {}\nto = {to}", q(is.name()));
                }
                ActionKind::RunTests { files } => {
                    if let [f] = files.as_slice() {
                        let _ = writeln!(o, "file = {}", q(f));
                    } else {
                        let items: Vec<String> = files.iter().map(|u| q(u)).collect();
                        let _ = writeln!(o, "files = [{}]", items.join(", "));
                    }
                }
                ActionKind::CheckDb { urls } => {
                    if let [u] = urls.as_slice() {
                        let _ = writeln!(o, "url = {}", q(u));
                    } else {
                        let items: Vec<String> = urls.iter().map(|u| q(u)).collect();
                        let _ = writeln!(o, "urls = [{}]", items.join(", "));
                    }
                }
                ActionKind::Shell {
                    command,
                    program,
                    arguments,
                    folder,
                } => {
                    if let Some(program) = program {
                        let _ = writeln!(o, "program = {}", q(program));
                        let values = arguments
                            .iter()
                            .map(|value| q(value))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "arguments = [{values}]");
                    } else {
                        let _ = writeln!(o, "command = {}", q(command));
                    }
                    if let Some(f) = folder {
                        let _ = writeln!(o, "folder = {}", q(f));
                    }
                }
            }
            if a.retries > 0 {
                let _ = writeln!(o, "retries = {}", a.retries);
            }
            if a.retry_wait > 0 {
                let _ = writeln!(o, "retry-wait = {}", a.retry_wait);
            }
            if a.parallel {
                let _ = writeln!(o, "parallel = true");
            }
        }
        for h in &self.hops {
            let _ = writeln!(o, "\n[[hops]]");
            let _ = writeln!(o, "from = {}\nto = {}", q(&h.from), q(&h.to));
            if h.when != When::Success {
                let _ = writeln!(o, "when = {}", q(h.when.name()));
            }
        }
        definition::write_canvas_notes(&mut o, &self.canvas_notes);
        definition::write_setting_notes(&mut o, &self.setting_notes);
        definition::write_source_comments(&mut o, &self.source_comments);
        let placed: Vec<_> = self
            .layout
            .iter()
            .filter(|(n, _)| self.actions.iter().any(|a| &a.name == n))
            .collect();
        if !placed.is_empty() {
            let _ = writeln!(o, "\n# Where the web UI's editor draws each action");
            let _ = writeln!(o, "[layout]");
            for (n, (x, y)) in placed {
                let _ = writeln!(o, "{} = [{x}, {y}]", key(n));
            }
        }
        o
    }
}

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

/// Build SQL from validated operations, with identifier and literal quoting.
fn snowflake_warehouse_sql(
    warehouse: &str,
    operation: &str,
    size: Option<&str>,
) -> Result<(String, bool), String> {
    use hoppin_snowflake::replace::{quote_ident, quote_str};
    if warehouse.is_empty() || warehouse.chars().any(char::is_control) {
        return Err("warehouse name must not be empty or contain control characters".into());
    }
    let name = quote_ident(warehouse);
    match operation {
        "status" if size.is_none() => Ok((
            format!(
                "SHOW WAREHOUSES LIKE {} ->> SELECT COALESCE(\"type\", 'UNKNOWN') || ' / ' || COALESCE(\"state\", 'UNKNOWN') || ' / ' || COALESCE(\"size\", 'not reported') FROM $1 WHERE \"name\" = {}",
                quote_str(warehouse),
                quote_str(warehouse)
            ),
            true,
        )),
        "resume" if size.is_none() => {
            Ok((format!("ALTER WAREHOUSE {name} RESUME IF SUSPENDED"), false))
        }
        "suspend" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} SUSPEND"), false)),
        "enable" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} ENABLE"), false)),
        "disable" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} DISABLE"), false)),
        "resize" => {
            let size = size
                .ok_or("resize requires size")?
                .to_ascii_uppercase()
                .replace('-', "");
            if !matches!(
                size.as_str(),
                "XSMALL"
                    | "SMALL"
                    | "MEDIUM"
                    | "LARGE"
                    | "XLARGE"
                    | "XXLARGE"
                    | "XXXLARGE"
                    | "X4LARGE"
                    | "X5LARGE"
                    | "X6LARGE"
            ) {
                return Err("invalid Snowflake warehouse size".into());
            }
            Ok((
                format!("ALTER WAREHOUSE {name} SET WAREHOUSE_SIZE = {size}"),
                false,
            ))
        }
        _ => Err("invalid Snowflake warehouse operation or size".into()),
    }
}

/// Runs a workflow. Parameters: `opts.params`, then the environment (with
/// `use_env`), then the defaults under `[parameters]`.
pub fn run(def: &WorkflowDef, opts: &RunOptions) -> Result<WorkflowResult, String> {
    let run_id = crate::db_step::load_id();
    run_at(def, opts, 0, &run_id)
}

fn run_at(
    def: &WorkflowDef,
    opts: &RunOptions,
    depth: usize,
    run_id: &str,
) -> Result<WorkflowResult, String> {
    let started = Instant::now();
    for (k, _) in &opts.params {
        if !def.parameters.iter().any(|(p, _)| p == k) {
            let hint = closest(k, def.parameters.iter().map(|(p, _)| p.as_str()))
                .map(|c| format!(" (did you mean {c}?)"))
                .unwrap_or_default();
            return Err(format!(
                "unknown parameter {k}{hint}; the workflow's parameters: {}",
                if def.parameters.is_empty() {
                    "none".to_string()
                } else {
                    def.parameters
                        .iter()
                        .map(|(p, _)| p.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ));
        }
    }
    let values = resolve(def, opts, run_id)?;
    let mut ctx = Ctx {
        def,
        base: &opts.base_dir,
        opts,
        values,
        reports: Vec::new(),
        runs: 0,
        depth,
        run_id,
        stop: None,
        rows: opts.result_rows.clone(),
        arrivals: Default::default(),
        in_branch: false,
        resolving: None,
        end_repeat: false,
        child: None,
        counts: None,
        missing: false,
        data_failure: false,
    };
    let entry = match &opts.resume_from {
        None => starts(def),
        Some(name) => match def.actions.iter().position(|a| a.name == *name) {
            Some(i) => vec![i],
            None => {
                let hint = closest(name, def.actions.iter().map(|a| a.name.as_str()))
                    .map(|c| format!(" (did you mean {c}?)"))
                    .unwrap_or_default();
                return Err(format!("no action `{name}` to resume from{hint}"));
            }
        },
    };
    let mut last = true;
    for i in entry {
        last = ctx.visit(i)?;
        if ctx.stop.is_some() {
            break;
        }
    }
    let retained_failure = ctx.reports.iter().any(|report| {
        report.depth == depth
            && !report.ok
            && def.actions.iter().any(|action| {
                action.name == report.name
                    && matches!(
                        action.kind,
                        ActionKind::SnowflakeReplaceStaged {
                            retain_failure: true,
                            ..
                        }
                    )
            })
    });
    let ok = ctx.stop.unwrap_or(last)
        && (!def.keep_failures || ctx.reports.iter().all(|report| report.ok))
        && !retained_failure;
    Ok(WorkflowResult {
        ok,
        run_id: run_id.into(),
        actions: ctx.reports,
        elapsed: started.elapsed(),
        values: ctx.values,
        end_repeat: ctx.end_repeat,
        rows: ctx.rows,
    })
}

// Timed children get their own cancellation flag. The parent waits for the
// child to stop before following a failure branch, as Hop does.
fn child_task<T: Send + 'static>(
    wait: Option<Option<Duration>>,
    child_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    parent_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let Some(timeout) = wait else {
        return task().map(Some);
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hoppin-child".into())
        .spawn(move || {
            let _ = sender.send(task());
        })
        .map_err(|e| format!("cannot start child: {e}"))?;
    let Some(timeout) = timeout else {
        return Ok(None);
    };
    let child_cancel = child_cancel.ok_or("timed child has no cancellation flag")?;
    let started = Instant::now();
    loop {
        let parent_stopped = parent_cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
        let remaining = timeout.saturating_sub(started.elapsed());
        if parent_stopped || remaining.is_zero() {
            child_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            // Do not let a timed-out child write after the failure branch starts.
            let _ = receiver.recv();
            return Err(if parent_stopped {
                "parent workflow was cancelled".into()
            } else {
                format!("child did not finish within {} ms", timeout.as_millis())
            });
        }
        match receiver.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(result) => return result.map(Some),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("child execution terminated unexpectedly".into());
            }
        }
    }
}

/// Parameter values, defaults resolved (they may use other values).
fn resolve(
    def: &WorkflowDef,
    opts: &RunOptions,
    run_id: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (k, default) in &def.parameters {
        let v = match opts.given(k) {
            Some((v, _)) => v,
            None => default.clone(),
        };
        out.push((k.clone(), v));
    }
    // Defaults may refer to other parameters.
    for _ in 0..8 {
        let snapshot = out.clone();
        let lookup = |n: &str| lookup(&snapshot, opts, run_id, n);
        for (_, v) in &mut out {
            if v.contains("${") {
                *v = substitute(v, &lookup).unwrap_or_else(|_| v.clone());
            }
        }
    }
    Ok(out)
}

fn lookup(
    values: &[(String, String)],
    opts: &RunOptions,
    run_id: &str,
    name: &str,
) -> Option<String> {
    if name == "HOPPIN_WORKFLOW_RUN_ID" {
        return Some(run_id.into());
    }
    values
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .or_else(|| opts.given(name).map(|(v, _)| v))
}

fn validate_fallback_pipeline(def: &definition::PipelineDef, role: &str) -> Result<(), String> {
    use definition::StepKind;
    match role {
        "candidate" => {
            let outputs: Vec<_> = def
                .steps
                .iter()
                .filter(|step| step.kind.is_output())
                .collect();
            if def.steps.iter().any(|step| {
                matches!(
                    step.kind,
                    StepKind::CsvInput {
                        min_file_rows: 0,
                        ..
                    }
                )
            }) {
                return Err(
                    "fallback candidate requires min-file-rows >= 1 on every CSV input".into(),
                );
            }
            if !def.fail_on_rejected
                || outputs.len() != 1
                || !matches!(&outputs[0].kind, StepKind::CsvOutput { file, min_rows, header, footer, ending_line, line_ending, enclosure, delimiter, hop_compat, validate_csv, .. }
                    if file == "${HOPPIN_FALLBACK_OUTPUT}" && *min_rows >= 1 && *header && !footer && ending_line.is_none() && line_ending.as_deref() != Some("none") && enclosure.as_deref().is_none_or(|value| !value.is_empty() && !value.contains("${")) && delimiter.as_deref().is_none_or(|value| !value.is_empty() && !value.contains("${")) && (!hop_compat || *validate_csv))
                || def.steps.iter().any(|step| {
                    step.kind.writes()
                        || matches!(step.kind, StepKind::Http(_) | StepKind::DbQuery(_))
                })
            {
                return Err("fallback candidate does not have the required staged, nonempty and strict CSV output".into());
            }
        }
        "copy" => {
            let queries: Vec<_> = def
                .steps
                .iter()
                .filter_map(|step| match &step.kind {
                    StepKind::DbQuery(query) => Some(query),
                    _ => None,
                })
                .collect();
            if queries.len() != 1
                || def.steps.iter().any(|step| {
                    step.kind.is_output()
                        || matches!(step.kind, StepKind::Http(_))
                        || (step.kind.writes() && !matches!(step.kind, StepKind::DbQuery(_)))
                })
            {
                return Err(
                    "fallback COPY pipeline has unexpected output or external actions".into(),
                );
            }
            let query = queries[0];
            let placeholder = "${HOPPIN_FALLBACK_URI}";
            let example = "s3://hoppin-fallback-check/run/data.csv";
            let sql = query.query.replace(placeholder, example);
            if !query.execute
                || query.literal_sql
                || query.query_column.is_some()
                || !query.params.is_empty()
                || query.copy_expected_rows.as_deref() != Some("${HOPPIN_FALLBACK_EXPECTED_ROWS}")
                || query.query.matches(placeholder).count() != 1
                || crate::db_query::checked_copy_source(&sql).ok() != Some(example)
            {
                return Err(
                    "fallback COPY pipeline does not have the required URI and row-count checks"
                        .into(),
                );
            }
        }
        _ => return Err("unknown fallback check".into()),
    }
    Ok(())
}

/// Apply strict HTTP failure handling to a single reviewed notification call.
/// Validation is repeated at execution so edits to the child cannot introduce
/// other effects or a second request.
pub fn protect_notification_pipeline(def: &mut definition::PipelineDef) -> Result<(), String> {
    use definition::{Route, StepKind};
    if def.steps.len() != 2 || def.fail_on_rejected {
        return Err("notification must contain one generated row and one HTTP request".into());
    }
    let grid = def
        .steps
        .iter()
        .position(|step| matches!(step.kind, StepKind::DataGrid { .. }))
        .ok_or("notification requires a generated row")?;
    let http = def
        .steps
        .iter()
        .position(|step| matches!(step.kind, StepKind::Http(_)))
        .ok_or("notification requires an HTTP request")?;
    if (def.hops.is_empty() && grid > http)
        || (!def.hops.is_empty()
            && (def.hops.len() != 1
                || def.hops[0].from != def.steps[grid].name
                || def.hops[0].to != def.steps[http].name
                || def.hops[0].when != Route::Rows))
    {
        return Err("notification must have one generated-row-to-HTTP hop".into());
    }
    let (columns, rows, repeat) = match &def.steps[grid].kind {
        StepKind::DataGrid {
            columns,
            rows,
            repeat,
        } => (columns.clone(), rows.clone(), *repeat),
        _ => unreachable!(),
    };
    let StepKind::Http(options) = &mut def.steps[http].kind else {
        unreachable!()
    };
    let body = options.body_column.as_ref().and_then(|name| {
        let mut matches = columns
            .iter()
            .enumerate()
            .filter(|(_, column)| *column == name);
        let first = matches.next()?.0;
        matches.next().is_none().then_some(first)
    });
    if repeat != 1
        || rows.len() != 1
        || rows[0].len() != columns.len()
        || body.is_none_or(|index| rows[0][index].is_empty())
        || options.method.as_deref() != Some("POST")
        || !options.no_retry
        || !options.hide_endpoint
    {
        return Err(
            "notification needs one nonempty body row, a redacted POST and no retries".into(),
        );
    }
    options.fail_on_error = true;
    options.require_body = true;
    Ok(())
}

impl Ctx<'_> {
    fn sub(&self, s: &str) -> Result<String, String> {
        substitute(s, &|n| lookup(&self.values, self.opts, self.run_id, n)).map_err(|missing| {
            format!(
                "no value for {}; add it under [parameters] or set the environment variable",
                missing.join(", ")
            )
        })
    }

    fn path(&self, s: &str) -> Result<PathBuf, String> {
        Ok(definition::resolve_path(&self.sub(s)?, self.base))
    }

    /// Runs action `i`, then follows its hops; returns the result of the
    /// last action run.
    fn visit(&mut self, i: usize) -> Result<bool, String> {
        if self
            .opts
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(format!(
                "the run was cancelled before action `{}`",
                self.def.actions[i].name
            ));
        }
        self.runs += 1;
        if self.runs > MAX_RUNS {
            return Err(format!(
                "more than {MAX_RUNS} actions ran; the hops make a loop (last: `{}`)",
                self.def.actions[i].name
            ));
        }
        let def = self.def;
        let a = &def.actions[i];
        let join = matches!(a.kind, ActionKind::Join);
        let incoming = def.hops.iter().filter(|h| h.to == a.name).count();
        if join && self.resolving != Some(i) {
            *self.arrivals.entry(i).or_default() += 1;
            // Later: when the branches are done, or the last hop arrives.
            if self.in_branch || self.arrivals[&i] < incoming {
                self.runs -= 1;
                return Ok(true);
            }
        }
        if join {
            self.resolving = None;
        }
        let started = Instant::now();
        let at = self.reports.len();
        self.counts = None;
        self.missing = false;
        self.data_failure = false;
        let mut tries = 0;
        let arrived = self.arrivals.get(&i).copied().unwrap_or(0);
        let (ok, mut message) = if join {
            if arrived >= incoming {
                (true, String::new())
            } else {
                (
                    false,
                    format!(
                        "only {arrived} of the {incoming} actions before it went on to it (the others failed or did not run)"
                    ),
                )
            }
        } else {
            loop {
                self.counts = None;
                self.missing = false;
                self.data_failure = false;
                tries += 1;
                match self.act(&a.kind) {
                    Ok(m) => break (true, m),
                    Err(e) if tries > a.retries => break (false, e),
                    Err(_) => std::thread::sleep(Duration::from_secs(a.retry_wait)),
                }
            }
        };
        if tries > 1 {
            let note = if ok {
                format!("succeeded on try {tries}")
            } else {
                format!("failed {tries} times")
            };
            message = if message.is_empty() {
                note
            } else {
                format!("{message} ({note})")
            };
        }
        let missing = self.missing;
        self.reports.insert(
            at,
            ActionReport {
                name: a.name.clone(),
                kind: a.kind.type_name(),
                ok,
                message,
                elapsed: started.elapsed(),
                depth: self.depth,
                missing,
                data_failure: self.data_failure,
                counts: self.counts.take(),
            },
        );
        match a.kind {
            ActionKind::Success => {
                self.stop = Some(true);
                return Ok(true);
            }
            ActionKind::Fail { .. } => {
                self.stop = Some(false);
                return Ok(false);
            }
            _ => {}
        }
        let mut last = ok;
        let next: Vec<usize> = def
            .hops
            .iter()
            .filter(|h| h.from == a.name)
            .filter(|h| match h.when {
                When::Always => true,
                When::Success => ok && !missing,
                When::Failure => !ok,
                When::Missing => missing,
                When::DataFailure => !ok && self.data_failure,
            })
            .filter_map(|h| def.actions.iter().position(|x| x.name == h.to))
            .collect();
        if a.parallel && next.len() > 1 {
            return self.branches(&next);
        }
        for j in next {
            last = self.visit(j)?;
            if self.stop.is_some() {
                break;
            }
        }
        Ok(last)
    }

    /// Follows several hops at the same time and waits for all of them:
    /// succeeds when every branch does. The branches' actions are reported
    /// branch by branch.
    fn branches(&mut self, next: &[usize]) -> Result<bool, String> {
        let results: Vec<Result<(bool, Ctx), String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = next
                .iter()
                .map(|&j| {
                    let mut c = Ctx {
                        def: self.def,
                        base: self.base,
                        opts: self.opts,
                        values: self.values.clone(),
                        reports: Vec::new(),
                        runs: self.runs,
                        depth: self.depth,
                        run_id: self.run_id,
                        stop: None,
                        rows: self.rows.clone(),
                        arrivals: Default::default(),
                        in_branch: true,
                        resolving: None,
                        end_repeat: false,
                        child: None,
                        counts: None,
                        missing: false,
                        data_failure: false,
                    };
                    scope.spawn(move || c.visit(j).map(|ok| (ok, c)))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("a parallel branch crashed".to_string()))
                })
                .collect()
        });
        let mut all = true;
        let mut joins: Vec<usize> = Vec::new();
        for r in results {
            let (ok, c) = r?;
            self.runs = self.runs.max(c.runs);
            self.reports.extend(c.reports);
            self.end_repeat |= c.end_repeat;
            all &= ok;
            for (j, n) in c.arrivals {
                *self.arrivals.entry(j).or_default() += n;
                if !joins.contains(&j) {
                    joins.push(j);
                }
            }
            match (self.stop, c.stop) {
                (_, Some(false)) => self.stop = Some(false),
                (None, Some(true)) => self.stop = Some(true),
                _ => {}
            }
        }
        if self.stop == Some(true) && !all {
            self.stop = Some(false);
        }
        // Each join the branches reached goes on once, now that they are
        // all done.
        joins.sort_unstable();
        for j in joins {
            if self.stop.is_some() {
                break;
            }
            self.resolving = Some(j);
            all = self.visit(j)?;
        }
        Ok(all)
    }

    fn act(&mut self, k: &ActionKind) -> Result<String, String> {
        match k {
            ActionKind::Pipeline {
                file,
                params,
                wait,
                fail_on_rejected,
                output_count_variable,
                fallback_check,
            } => {
                let path = self.path(file)?;
                let mut def = definition::read(&path)?;
                if let Some(role) = fallback_check {
                    if role == "notification" {
                        protect_notification_pipeline(&mut def)?;
                    } else {
                        validate_fallback_pipeline(&def, role)?;
                    }
                }
                // A pipeline gets this workflow's values for the parameters
                // it declares and for the `${NAME}`s it uses without
                // declaring them (as Hop's variables reach child pipelines).
                let mut wanted = def.parameters.clone();
                for n in runner::referenced(&def) {
                    if !wanted.iter().any(|(k, _)| *k == n) {
                        wanted.push((n, String::new()));
                    }
                }
                let mut opts = self.child_opts(&path, params, &wanted)?;
                opts.fail_on_rejected |= *fail_on_rejected;
                let progress = std::sync::Arc::new(runner::Progress::new());
                opts.progress = Some(progress.clone());
                let wait = self.child_wait(wait)?;
                let parent_cancel = opts.cancel.clone();
                let child_cancel = matches!(wait, Some(Some(_)))
                    .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
                if let Some(token) = &child_cancel {
                    opts.cancel = Some(token.clone());
                }
                let Some((def, result)) =
                    child_task(wait, child_cancel, parent_cancel, move || {
                        let result = runner::run(&def, &opts);
                        Ok((def, result))
                    })?
                else {
                    return Ok("child pipeline started without waiting".into());
                };
                self.data_failure = progress.data_failed();
                let steps = match &result {
                    Ok(result) => result.steps.clone(),
                    Err(_) => progress.snapshot(),
                };
                let output_states = progress.outputs();
                let mut counts = PipelineCounts::default();
                for report in &steps {
                    if let Some(step) = def.steps.iter().find(|step| step.name == report.name) {
                        if step.kind.is_input() {
                            counts.read += report.rows_in;
                        }
                        if step.kind.is_output()
                            && (result.is_ok()
                                || output_states
                                    .contains(&(report.name.clone(), runner::OutputState::Written)))
                        {
                            counts.output_rows += report.rows_out;
                        }
                    }
                    counts.excluded += report.skipped + report.to_false;
                    counts.rejected += report.rejected + report.to_error;
                }
                let output_rows = counts.output_rows;
                self.counts = Some(counts);
                let r = result?;
                // The rows it handed on replace the ones before (none when
                // it has no `to-result` step), as Hop's result rows.
                self.rows = r.rows.clone();
                // `set-variables` steps give values to the actions after it.
                for (k, v) in &r.variables {
                    match self.values.iter_mut().find(|(n, _)| n == k) {
                        Some(slot) => slot.1 = v.clone(),
                        None => self.values.push((k.clone(), v.clone())),
                    }
                }
                if let Some(name) = output_count_variable {
                    let value = output_rows.to_string();
                    match self.values.iter_mut().find(|(key, _)| key == name) {
                        Some((_, current)) => *current = value,
                        None => self.values.push((name.clone(), value)),
                    }
                }
                let n = hoppin_core::sql::thousands;
                let mut m = format!(
                    "{} rows read, {} written",
                    n(r.report.read as i64),
                    n(r.report.written as i64)
                );
                if r.report.rejected > 0 {
                    m.push_str(&format!(", {} rejected", n(r.report.rejected as i64)));
                }
                Ok(m)
            }
            ActionKind::Workflow { file, params, wait } => {
                if self.depth + 1 >= MAX_DEPTH {
                    return Err(format!(
                        "workflows nested more than {MAX_DEPTH} deep; does a workflow run itself?"
                    ));
                }
                let path = self.path(file)?;
                let def = read(&path)?;
                let mut opts = self.child_opts(&path, params, &def.parameters)?;
                let wait = self.child_wait(wait)?;
                let parent_cancel = opts.cancel.clone();
                let child_cancel = matches!(wait, Some(Some(_)))
                    .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
                if let Some(token) = &child_cancel {
                    opts.cancel = Some(token.clone());
                }
                let depth = self.depth + 1;
                let run_id = self.run_id.to_owned();
                let Some(r) = child_task(wait, child_cancel, parent_cancel, move || {
                    run_at(&def, &opts, depth, &run_id)
                })?
                else {
                    return Ok("child workflow started without waiting".into());
                };
                let n = r.actions.len();
                self.reports.extend(r.actions);
                self.child = Some((r.end_repeat, r.values));
                if r.ok {
                    Ok(format!("{n} actions"))
                } else {
                    Err(format!("the workflow failed ({n} actions)"))
                }
            }
            ActionKind::Sql {
                url,
                sql,
                file,
                variables,
            } => {
                let sql = match file {
                    Some(f) => {
                        let p = self.path(f)?;
                        std::fs::read_to_string(&p)
                            .map_err(|e| format!("cannot read {}: {e}", p.display()))?
                    }
                    None => sql.clone(),
                };
                let sql = if let Some(names) = variables {
                    definition::substitute_only(
                        &sql,
                        &|n| lookup(&self.values, self.opts, self.run_id, n),
                        |n| names.iter().any(|name| name == n),
                    )
                    .map_err(|missing| format!("no value for {}", missing.join(", ")))?
                } else {
                    self.sub(&sql)?
                };
                let url = self.sub(url)?;
                std::thread::spawn(move || -> Result<(), String> {
                    crate::db_step::runtime()?.block_on(async move {
                        if url == "snowflake://" {
                            use hoppin_snowflake::Executor;
                            let config = hoppin_snowflake::SnowflakeConfig::from_env()
                                .map_err(|e| e.to_string())?;
                            let mut session = hoppin_snowflake::connect(&config)
                                .await
                                .map_err(|e| e.to_string())?;
                            session.execute(&sql).await.map_err(|e| e.to_string())
                        } else {
                            let mut db = crate::db_step::connect(&url).await?;
                            db.execute(&sql).await.map_err(|e| e.to_string())
                        }
                    })
                })
                .join()
                .map_err(|_| "the database side crashed".to_string())??;
                Ok(String::new())
            }
            ActionKind::SnowflakeReplaceStaged {
                file,
                manifest_sha256,
                ..
            } => {
                let path = self.path(file)?;
                let source = std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                if let Some(hash) = manifest_sha256 {
                    use sha2::Digest;
                    let expected = definition::parse_sha256(hash)?;
                    if sha2::Sha256::digest(source.as_bytes()).as_slice() != expected {
                        return Err("staged replacement manifest fingerprint changed; review and import again".into());
                    }
                }
                let mut manifest: snowflake_staged_replace::Manifest =
                    toml::from_str(&source).map_err(|e| format!("{}: {e}", path.display()))?;
                manifest.resolve(|value| self.sub(value))?;
                std::thread::spawn(move || crate::db_step::runtime()?.block_on(manifest.execute()))
                    .join()
                    .map_err(|_| "the Snowflake side crashed".to_string())?
            }
            ActionKind::SnowflakeWarehouse {
                warehouse,
                operation,
                size,
            } => {
                let warehouse = self.sub(warehouse)?;
                let size = size.as_deref().map(|s| self.sub(s)).transpose()?;
                let (sql, status) =
                    snowflake_warehouse_sql(&warehouse, operation, size.as_deref())?;
                let operation = operation.clone();
                std::thread::spawn(move || -> Result<String, String> {
                    use hoppin_snowflake::Executor;
                    crate::db_step::runtime()?.block_on(async move {
                        let config = hoppin_snowflake::SnowflakeConfig::from_env()
                            .map_err(|e| e.to_string())?;
                        let mut session = hoppin_snowflake::connect(&config)
                            .await
                            .map_err(|e| e.to_string())?;
                        if status {
                            let values = session
                                .query_strings(&sql)
                                .await
                                .map_err(|e| e.to_string())?
                                .ok_or("Snowflake did not return warehouse status")?;
                            values.into_iter().next().ok_or_else(|| {
                                format!(
                                    "warehouse {warehouse:?} not found or not visible to this role"
                                )
                            })
                        } else {
                            session.execute(&sql).await.map_err(|e| e.to_string())?;
                            Ok(format!("{operation} {warehouse}"))
                        }
                    })
                })
                .join()
                .map_err(|_| "the Snowflake side crashed".to_string())?
            }
            ActionKind::PublishS3 {
                file,
                to,
                result_variable,
            } => {
                let path = self.path(file)?;
                let location = self.sub(to)?;
                if result_variable.is_some()
                    && (location
                        .chars()
                        .any(|c| c == '\'' || c == '\\' || c.is_control())
                        || crate::db_query::checked_copy_source(&format!(
                            "COPY INTO T FROM '{location}' PURGE = FALSE"
                        ))
                        .is_err())
                {
                    return Err("published S3 URI cannot be used as a checked COPY source".into());
                }
                let remote = crate::remote::Remote::parse(&location)
                    .ok_or("publish-s3 needs an s3:// object URL")??;
                remote.upload_new(&path)?;
                if let Some(name) = result_variable {
                    match self.values.iter_mut().find(|(key, _)| key == name) {
                        Some((_, value)) => *value = location.clone(),
                        None => self.values.push((name.clone(), location.clone())),
                    }
                }
                Ok(format!("published {location}"))
            }
            ActionKind::FileExists {
                file,
                nonempty,
                allow_missing,
            } => {
                let path = self.path(file)?;
                if checked_files(&path, *nonempty)? {
                    Ok(format!("{} exists", path.display()))
                } else if *allow_missing {
                    self.missing = true;
                    Ok(format!("{} did not arrive", path.display()))
                } else {
                    Err(format!("{} does not exist", path.display()))
                }
            }
            ActionKind::FolderEmpty {
                folder,
                regex,
                subfolders,
            } => {
                let resolved = self.sub(folder)?;
                if resolved.contains("://") {
                    return Err("folder-empty supports local folders only".into());
                }
                let path = definition::resolve_path(&resolved, self.base);
                let pattern = regex.as_ref().map(|r| self.sub(r)).transpose()?;
                let pattern = pattern
                    .as_ref()
                    .map(|r| regex::Regex::new(&format!(r"\A(?:{r})\z")))
                    .transpose()
                    .map_err(|e| format!("invalid folder-empty regex: {e}"))?;
                if folder_has_matching_file(&path, pattern.as_ref(), *subfolders)? {
                    Err(format!("{} contains a matching file", path.display()))
                } else {
                    Ok(format!("{} has no matching files", path.display()))
                }
            }
            ActionKind::FileMetrics {
                source,
                regex,
                subfolders,
                size,
                scale,
                is,
                value,
            } => {
                let source = self.sub(source)?;
                if source.contains("://") {
                    return Err("file-metrics supports local files only".into());
                }
                let path = definition::resolve_path(&source, self.base);
                let pattern = regex.as_ref().map(|r| self.sub(r)).transpose()?;
                let pattern = pattern
                    .as_ref()
                    .map(|r| regex::Regex::new(&format!(r"\A(?:{r})\z")))
                    .transpose()
                    .map_err(|e| format!("invalid file-metrics regex: {e}"))?;
                let measured = file_metrics(&path, pattern.as_ref(), *subfolders, *size)?;
                let target_text = self.sub(value)?;
                if target_text.contains('_') {
                    return Err("invalid file-metrics value: underscores are not supported".into());
                }
                let base = target_text.split(['e', 'E']).next().unwrap_or("");
                let exact = rust_decimal::Decimal::from_str_exact(base)
                    .map_err(|e| format!("invalid or imprecise file-metrics value: {e}"))?;
                let target = if target_text.contains(['e', 'E']) {
                    rust_decimal::Decimal::from_scientific(&target_text)
                        .map_err(|e| format!("invalid file-metrics value: {e}"))?
                } else {
                    exact
                };
                let multiplier = if *size { *scale } else { 1 };
                let mantissa = target
                    .mantissa()
                    .checked_mul(i128::from(multiplier))
                    .ok_or("file-metrics target overflows")?;
                let target =
                    rust_decimal::Decimal::try_from_i128_with_scale(mantissa, target.scale())
                        .map_err(|_| "file-metrics target exceeds exact numeric precision")?;
                if is.test(&measured.to_string(), &target.to_string(), true)? {
                    Ok(format!("file metric {measured} {} {target}", is.sign()))
                } else {
                    Err(format!(
                        "file metric {measured} is not {} {target}",
                        is.sign()
                    ))
                }
            }
            ActionKind::SftpGet(spec) | ActionKind::SftpPut(spec) => {
                let port: u16 = self
                    .sub(&spec.port)?
                    .parse()
                    .map_err(|_| "SFTP port must be a number from 1 to 65535")?;
                if port == 0 {
                    return Err("SFTP port must be a number from 1 to 65535".into());
                }
                let server = crate::sftp::SftpFile {
                    host: self.sub(&spec.host)?,
                    user: self.sub(&spec.user)?,
                    port,
                    password: spec.password.as_deref().map(|p| self.sub(p)).transpose()?,
                    path: self.sub(&spec.remote)?,
                };
                let transfer = crate::sftp::Transfer {
                    server,
                    local: self.path(&spec.local)?,
                    pattern: self.sub(&spec.pattern)?,
                    direction: if matches!(k, ActionKind::SftpGet(_)) {
                        crate::sftp::TransferDirection::Get
                    } else {
                        crate::sftp::TransferDirection::Put
                    },
                    preserve_time: spec.preserve_time,
                    create_target: spec.create_target,
                    fail_if_empty: spec.fail_if_empty,
                };
                let count = transfer.run()?;
                Ok(format!("{count} files transferred"))
            }
            ActionKind::CopyFiles {
                files,
                to,
                if_exists,
                subfolders,
                to_file,
            }
            | ActionKind::MoveFiles {
                files,
                to,
                if_exists,
                subfolders,
                to_file,
            } => {
                let moving = matches!(k, ActionKind::MoveFiles { .. });
                let list = matching_tree(&self.path(files)?, *subfolders)?;
                let to = self.path(to)?;
                if *to_file && list.len() > 1 {
                    return Err(format!(
                        "{} files match, but `to-file` names one target file ({})",
                        list.len(),
                        to.display()
                    ));
                }
                let target_of = |rel: &Path| if *to_file { to.clone() } else { to.join(rel) };
                // Look at every target before changing anything, so a
                // conflict does not leave half of the files copied.
                for (f, rel) in &list {
                    let target = target_of(rel);
                    if same_file(f, &target) && *if_exists != IfExists::Rename {
                        return Err(format!(
                            "{} would be {} onto itself; set `to` to another folder",
                            f.display(),
                            if moving { "moved" } else { "copied" }
                        ));
                    }
                    if *if_exists == IfExists::Fail && target.exists() {
                        return Err(format!(
                            "{} already exists; set if-exists = \"overwrite\", \"skip\" or \"rename\" to go on (nothing was {})",
                            target.display(),
                            if moving { "moved" } else { "copied" }
                        ));
                    }
                    if target.is_dir() {
                        return Err(format!(
                            "{} is a folder, so {} cannot be {} there",
                            target.display(),
                            f.display(),
                            if moving { "moved" } else { "copied" }
                        ));
                    }
                }
                let (mut done, mut skipped) = (0, 0);
                for (f, rel) in &list {
                    let mut target = target_of(rel);
                    if let Some(dir) = target.parent() {
                        std::fs::create_dir_all(dir)
                            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
                    }
                    if target.exists() {
                        match if_exists {
                            IfExists::Fail => {
                                return Err(format!(
                                    "{} already exists; set if-exists = \"overwrite\", \"skip\" or \"rename\" to go on",
                                    target.display()
                                ));
                            }
                            IfExists::Skip => {
                                skipped += 1;
                                continue;
                            }
                            IfExists::Rename => target = free_name(&target),
                            IfExists::Overwrite => {}
                        }
                    }
                    if moving {
                        if std::fs::rename(f, &target).is_err() {
                            std::fs::copy(f, &target)
                                .and_then(|_| std::fs::remove_file(f))
                                .map_err(|e| format!("cannot move {}: {e}", f.display()))?;
                        }
                    } else {
                        std::fs::copy(f, &target)
                            .map_err(|e| format!("cannot copy {}: {e}", f.display()))?;
                    }
                    done += 1;
                }
                let mut m = format!("{done} files {}", if moving { "moved" } else { "copied" });
                if skipped > 0 {
                    m.push_str(&format!(", {skipped} skipped (already there)"));
                }
                Ok(m)
            }
            ActionKind::DeleteFiles { files, subfolders } => {
                let list: Vec<PathBuf> = matching_tree(&self.path(files)?, *subfolders)?
                    .into_iter()
                    .map(|(p, _)| p)
                    .collect();
                for f in &list {
                    std::fs::remove_file(f)
                        .map_err(|e| format!("cannot delete {}: {e}", f.display()))?;
                }
                Ok(format!("{} files deleted", list.len()))
            }
            ActionKind::CreateFolder { folder } => {
                let p = self.path(folder)?;
                std::fs::create_dir_all(&p)
                    .map_err(|e| format!("cannot create {}: {e}", p.display()))?;
                Ok(String::new())
            }
            ActionKind::Log { text } => self.sub(text),
            ActionKind::Notify { url, text } => {
                let (url, text) = (self.sub(url)?, self.sub(text)?);
                notify(&url, &text, &self.def.name)
            }
            ActionKind::Wait { seconds } => {
                let duration = Duration::from_secs(*seconds);
                let started = Instant::now();
                while started.elapsed() < duration {
                    if self
                        .opts
                        .cancel
                        .as_ref()
                        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        return Err("the wait was cancelled".into());
                    }
                    std::thread::sleep(
                        duration
                            .saturating_sub(started.elapsed())
                            .min(Duration::from_millis(50)),
                    );
                }
                Ok(String::new())
            }
            ActionKind::Success | ActionKind::Join => Ok(String::new()),
            ActionKind::Fail { message } => Err(match message {
                Some(m) => self.sub(m)?,
                None => "the workflow was ended as failed".into(),
            }),
            ActionKind::DeleteFolder { folder } => {
                let p = self.path(folder)?;
                if !p.exists() {
                    return Ok(format!("{} does not exist", p.display()));
                }
                if !p.is_dir() {
                    return Err(format!(
                        "{} is a file, not a folder (use a delete-files action)",
                        p.display()
                    ));
                }
                std::fs::remove_dir_all(&p)
                    .map_err(|e| format!("cannot delete {}: {e}", p.display()))?;
                Ok(format!("{} deleted", p.display()))
            }
            ActionKind::CompareFiles { file, other } => {
                let (a, b) = (self.path(file)?, self.path(other)?);
                let read = |p: &Path| {
                    std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
                };
                if read(&a)? == read(&b)? {
                    Ok(format!("{} and {} are the same", a.display(), b.display()))
                } else {
                    Err(format!("{} and {} differ", a.display(), b.display()))
                }
            }
            ActionKind::CreateFile {
                file,
                fail_if_exists,
            } => {
                let p = self.path(file)?;
                if p.exists() {
                    return if *fail_if_exists {
                        Err(format!("{} already exists", p.display()))
                    } else {
                        Ok(format!("{} already exists", p.display()))
                    };
                }
                std::fs::File::create(&p)
                    .map_err(|e| format!("cannot create {}: {e}", p.display()))?;
                Ok(String::new())
            }
            ActionKind::EndRepeat => {
                self.end_repeat = true;
                Ok(String::new())
            }
            ActionKind::Repeat(r) => {
                let path = self.path(&r.file)?;
                let src = std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let child = if is_workflow(&src) {
                    ActionKind::Workflow {
                        file: r.file.clone(),
                        params: r.params.clone(),
                        wait: ChildWait::UntilFinished,
                    }
                } else {
                    ActionKind::Pipeline {
                        file: r.file.clone(),
                        params: r.params.clone(),
                        wait: ChildWait::UntilFinished,
                        fail_on_rejected: false,
                        output_count_variable: None,
                        fallback_check: None,
                    }
                };
                let max = r.max.unwrap_or(MAX_RUNS as u64);
                for i in 1..=max {
                    if i > 1 && r.wait > 0 {
                        std::thread::sleep(Duration::from_secs(r.wait));
                    }
                    self.child = None;
                    self.act(&child).map_err(|e| format!("run {i}: {e}"))?;
                    let (ended, values) = self.child.take().unwrap_or_default();
                    let done = ended
                        || r.until.as_ref().is_some_and(|u| {
                            let v = values
                                .iter()
                                .chain(&self.values)
                                .find(|(k, _)| k == u)
                                .map(|(_, v)| v.as_str());
                            match (&r.until_value, v) {
                                (Some(want), Some(v)) => v == want,
                                (None, Some(v)) => !v.is_empty(),
                                _ => false,
                            }
                        });
                    if done {
                        return Ok(format!("{i} runs"));
                    }
                }
                Err(format!(
                    "still not done after {max} runs{}",
                    match &r.until {
                        Some(u) => format!(" ({u} was not set)"),
                        None => " (no end-repeat action ran)".into(),
                    }
                ))
            }
            ActionKind::Download(d) => {
                let p = self.path(&d.file)?;
                let url = self.sub(&d.url)?;
                let headers = d
                    .headers
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), self.sub(v)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                let proxy = d.proxy.as_deref().map(|x| self.sub(x)).transpose()?;
                download(&url, &p, &headers, d.append, proxy.as_deref(), d.insecure)
            }
            ActionKind::WriteFile { file, text, append } => {
                use std::io::Write as _;
                let (p, text) = (self.path(file)?, self.sub(text)?);
                if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
                }
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(*append)
                    .truncate(!*append)
                    .open(&p)
                    .map_err(|e| format!("cannot open {}: {e}", p.display()))?;
                f.write_all(text.as_bytes())
                    .map_err(|e| format!("cannot write {}: {e}", p.display()))?;
                Ok(String::new())
            }
            ActionKind::SetVariables { values } => {
                let mut set = Vec::new();
                for (k, v) in values {
                    let v = self.sub(v)?;
                    match self.values.iter_mut().find(|(n, _)| n == k) {
                        Some(slot) => slot.1 = v,
                        None => self.values.push((k.clone(), v)),
                    }
                    set.push(k.as_str());
                }
                Ok(format!("set {}", set.join(", ")))
            }
            ActionKind::Check {
                value,
                is,
                to,
                numbers,
            } => {
                let v = self.sub(value)?;
                let t = match to {
                    Some(t) => self.sub(t)?,
                    None => String::new(),
                };
                let shown = if is.needs_value() {
                    format!("`{v}` {} `{t}`", is.sign())
                } else {
                    format!("`{v}` is {}", is.name())
                };
                if is.test(&v, &t, *numbers)? {
                    Ok(shown)
                } else {
                    Err(format!("not true: {shown}"))
                }
            }
            ActionKind::RowCount {
                url,
                table,
                query,
                is,
                to,
            } => {
                let url = self.sub(url)?;
                let table = table.as_deref().map(|t| self.sub(t)).transpose()?;
                let query = query.as_deref().map(|t| self.sub(t)).transpose()?;
                let n = std::thread::spawn(move || -> Result<i64, String> {
                    crate::db_step::runtime()?.block_on(async move {
                        let mut db = crate::db_step::connect(&url).await?;
                        let sql = match (table, query) {
                            (Some(t), _) => {
                                format!("SELECT COUNT(*) FROM {}", db.dialect().quote_name(&t))
                            }
                            (None, Some(q)) => format!("SELECT COUNT(*) FROM ({q}) hoppin_count"),
                            (None, None) => unreachable!("checked when read"),
                        };
                        let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
                        rows.first()
                            .and_then(|r| r.first().cloned().flatten())
                            .and_then(|v| v.trim().parse::<i64>().ok())
                            .ok_or_else(|| "the row count query returned no number".to_string())
                    })
                })
                .join()
                .map_err(|_| "the database side crashed".to_string())??;
                let shown = format!("{n} rows {} {to}", is.sign());
                if is.test(&n.to_string(), &to.to_string(), true)? {
                    Ok(shown)
                } else {
                    Err(format!("not true: {shown}"))
                }
            }
            ActionKind::RunTests { files } => {
                let mut failed = Vec::new();
                for f in files {
                    let p = self.path(f)?;
                    let r = crate::unit_test::run_file(&p, &[], &self.opts.env_file);
                    if !r.ok {
                        failed.push(format!("{}: {}", r.name, r.failures.join("; ")));
                    }
                }
                if failed.is_empty() {
                    Ok(format!("{} test(s) passed", files.len()))
                } else {
                    Err(format!(
                        "{} of {} test(s) failed: {}",
                        failed.len(),
                        files.len(),
                        failed.join(" | ")
                    ))
                }
            }
            ActionKind::CheckDb { urls } => {
                let urls = urls
                    .iter()
                    .map(|u| self.sub(u))
                    .collect::<Result<Vec<_>, _>>()?;
                let n = urls.len();
                std::thread::spawn(move || -> Result<(), String> {
                    crate::db_step::runtime()?.block_on(async move {
                        for u in &urls {
                            let mut db = crate::db_step::connect(u).await?;
                            let sql = if db.dialect() == hoppin_core::sql::Dialect::Oracle {
                                "SELECT 1 FROM DUAL"
                            } else {
                                "SELECT 1"
                            };
                            db.query_text(sql).await.map_err(|e| e.to_string())?;
                        }
                        Ok(())
                    })
                })
                .join()
                .map_err(|_| "the database side crashed".to_string())??;
                Ok(format!("{n} connections open"))
            }
            ActionKind::Shell {
                command,
                program,
                arguments,
                folder,
            } => {
                let dir = match folder {
                    Some(f) => self.path(f)?,
                    None => self.base.to_path_buf(),
                };
                let (program, args) = if let Some(program) = program {
                    let program = self.sub(program)?;
                    let program_path = Path::new(&program);
                    let executable =
                        if program_path.is_relative() && program_path.components().count() > 1 {
                            std::path::absolute(dir.join(program_path))
                                .map_err(|e| format!("cannot resolve executable: {e}"))?
                                .into_os_string()
                        } else {
                            program.into()
                        };
                    let args = arguments
                        .iter()
                        .map(|arg| self.sub(arg))
                        .collect::<Result<Vec<_>, _>>()?;
                    (executable, args)
                } else {
                    // Inline scripts may use the shell's own variables.
                    let command = substitute(command, &|n| {
                        lookup(&self.values, self.opts, self.run_id, n)
                            .or_else(|| Some(format!("${{{n}}}")))
                    })
                    .unwrap_or_else(|_| command.clone());
                    let (program, flag) = if cfg!(windows) {
                        ("cmd", "/C")
                    } else {
                        ("sh", "-c")
                    };
                    (program.into(), vec![flag.into(), command])
                };
                let mut cmd = std::process::Command::new(program);
                cmd.args(args);
                for (k, v) in &self.values {
                    cmd.env(k, v);
                }
                let out = cmd
                    .current_dir(&dir)
                    .output()
                    .map_err(|e| format!("cannot run the command: {e}"))?;
                let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
                let (so, se) = (text(&out.stdout), text(&out.stderr));
                // The last lines say what went wrong.
                let lines: Vec<&str> = se.lines().collect();
                let se = lines[lines.len().saturating_sub(20)..].join("\n");
                if out.status.success() {
                    Ok(so)
                } else {
                    let code = out
                        .status
                        .code()
                        .map(|c| format!("exit code {c}"))
                        .unwrap_or_else(|| "stopped by a signal".into());
                    Err(format!(
                        "the command failed ({code}){}",
                        if se.is_empty() {
                            String::new()
                        } else {
                            format!(": {se}")
                        }
                    ))
                }
            }
        }
    }

    fn child_wait(&self, wait: &ChildWait) -> Result<Option<Option<Duration>>, String> {
        match wait {
            ChildWait::UntilFinished => Ok(None),
            ChildWait::Detached => Ok(Some(None)),
            ChildWait::Timeout(raw) => {
                let value = self.sub(raw)?;
                let millis = value
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("invalid child timeout `{value}`"))?;
                if millis == 0 {
                    Ok(None)
                } else {
                    Ok(Some(Some(Duration::from_millis(millis))))
                }
            }
        }
    }

    /// Options for a child: `params` (values may use this workflow's
    /// parameters), then this workflow's values the child declares.
    fn child_opts(
        &self,
        path: &Path,
        params: &[(String, String)],
        declared: &[(String, String)],
    ) -> Result<RunOptions, String> {
        let mut out = Vec::new();
        for (k, v) in &self.values {
            if declared.iter().any(|(d, _)| d == k) {
                out.push((k.clone(), v.clone()));
            }
        }
        for (k, v) in params {
            out.push((k.clone(), self.sub(v)?));
        }
        Ok(RunOptions {
            base_dir: path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
            params: out,
            use_env: true,
            env_file: self.opts.env_file.clone(),
            state_file: Some(crate::checkpoint::state_file(path)),
            full: self.opts.full,
            progress: None,
            cancel: self.opts.cancel.clone(),
            reject_file: None,
            resume_from: None,
            result_rows: self.rows.clone(),
            capture: None,
            fail_on_rejected: self.opts.fail_on_rejected,
        })
    }
}

/// `path` with `_1`, `_2`, ... before the extension: the first name that is
/// free.
/// Whether two paths name the same existing file (`./a.csv` and `a.csv`).
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn free_name(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..)
        .map(|n| path.with_file_name(format!("{stem}_{n}{ext}")))
        .find(|p| !p.exists())
        .expect("a free name")
}

/// The files `pattern` names, each with its path below the pattern's
/// folder (just the file name unless `subfolders`).
fn matching_tree(pattern: &Path, subfolders: bool) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let name = pattern
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (dir, mask) = if pattern.is_dir() && !name.contains(['*', '?']) {
        (pattern.to_path_buf(), "*".to_string())
    } else {
        (
            pattern.parent().unwrap_or(Path::new(".")).to_path_buf(),
            name,
        )
    };
    if !subfolders {
        return Ok(matching(pattern)?
            .into_iter()
            .map(|p| {
                let rel = PathBuf::from(p.file_name().expect("a file"));
                (p, rel)
            })
            .collect());
    }
    let mut out = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if wildcard(&mask, &e.file_name().to_string_lossy()) {
                let rel = p.strip_prefix(&dir).unwrap_or(&p).to_path_buf();
                out.push((p, rel));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The files `pattern` names: one path, or `*` / `?` in its last part.
fn matching(pattern: &Path) -> Result<Vec<PathBuf>, String> {
    let name = pattern
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !name.contains(['*', '?']) && pattern.is_dir() {
        return matching(&pattern.join("*"));
    }
    if !name.contains(['*', '?']) {
        return Ok(if pattern.is_file() {
            vec![pattern.to_path_buf()]
        } else {
            Vec::new()
        });
    }
    let dir = pattern.parent().unwrap_or(Path::new("."));
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(Vec::new()),
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .filter(|e| wildcard(&name, &e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    out.sort();
    Ok(out)
}

pub(crate) fn wildcard(p: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (p.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// Count regular files or their bytes; a direct file ignores the wildcard, as Hop does.
fn file_metrics(
    source: &Path,
    regex: Option<&regex::Regex>,
    subfolders: bool,
    size: bool,
) -> Result<u64, String> {
    let meta =
        std::fs::symlink_metadata(source).map_err(|e| format!("{}: {e}", source.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{}: symbolic links are not supported",
            source.display()
        ));
    }
    if meta.is_file() {
        return Ok(if size { meta.len() } else { 1 });
    }
    if !meta.is_dir() {
        return Err(format!("{} is not a file or folder", source.display()));
    }
    let mut pending = vec![source.to_path_buf()];
    let mut total = 0u64;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{}: symbolic links are not supported",
                    entry.path().display()
                ));
            }
            if kind.is_dir() && subfolders {
                pending.push(entry.path());
            }
            if kind.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if regex.is_none_or(|r| r.is_match(&name)) {
                    let add = if size {
                        entry
                            .metadata()
                            .map_err(|e| format!("{}: {e}", entry.path().display()))?
                            .len()
                    } else {
                        1
                    };
                    total = total
                        .checked_add(add)
                        .ok_or("file-metrics total overflows")?;
                }
            }
        }
    }
    Ok(total)
}

/// Hop's empty-folder check ignores directories and optionally searches below them.
fn folder_has_matching_file(
    folder: &Path,
    regex: Option<&regex::Regex>,
    subfolders: bool,
) -> Result<bool, String> {
    let meta =
        std::fs::symlink_metadata(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a local folder", folder.display()));
    }
    let mut pending = vec![folder.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{}: symbolic links are not supported",
                    entry.path().display()
                ));
            }
            if kind.is_dir() && subfolders {
                pending.push(entry.path());
            }
            if kind.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if regex.is_none_or(|r| r.is_match(&name)) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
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

fn download(
    url: &str,
    file: &std::path::Path,
    headers: &[(String, String)],
    append: bool,
    proxy: Option<&str>,
    insecure: bool,
) -> Result<String, String> {
    let mut cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .http_status_as_error(true);
    if let Some(p) = proxy.filter(|p| !p.trim().is_empty()) {
        let p = ureq::Proxy::new(p).map_err(|e| format!("proxy `{p}`: {e}"))?;
        cfg = cfg.proxy(Some(p));
    }
    if insecure {
        cfg = cfg.tls_config(
            ureq::tls::TlsConfig::builder()
                .disable_verification(true)
                .build(),
        );
    }
    let agent: ureq::Agent = cfg.build().into();
    let mut req = agent
        .get(url)
        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")));
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let mut res = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(code)) => {
            return Err(format!("{url} answered HTTP {code}"));
        }
        Err(e) => {
            return Err(format!(
                "{url} could not be reached ({})",
                match e {
                    ureq::Error::Timeout(_) => "timed out".to_string(),
                    ureq::Error::HostNotFound => "host not found".to_string(),
                    ureq::Error::Io(e) => e.kind().to_string(),
                    other => other.to_string(),
                }
            ));
        }
    };
    if let Some(parent) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(file)
        .map_err(|e| format!("cannot open {}: {e}", file.display()))?;
    let n = std::io::copy(&mut res.body_mut().as_reader(), &mut f)
        .map_err(|e| format!("cannot save {url} to {}: {e}", file.display()))?;
    Ok(format!("{n} bytes saved to {}", file.display()))
}

fn notify(url: &str, text: &str, workflow: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(true)
        .build()
        .into();
    let body = serde_json::json!({ "text": text, "workflow": workflow }).to_string();
    match agent
        .post(url)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
        .send(body.as_str())
    {
        Ok(r) => Ok(format!("sent (HTTP {})", r.status().as_u16())),
        Err(ureq::Error::StatusCode(code)) => Err(format!("the webhook answered HTTP {code}")),
        Err(e) => Err(format!(
            "the webhook could not be reached ({})",
            match e {
                ureq::Error::Timeout(_) => "timed out".to_string(),
                ureq::Error::HostNotFound => "host not found".to_string(),
                ureq::Error::Io(e) => e.kind().to_string(),
                _ => "connection failed".to_string(),
            }
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_child_checks_reject_changed_output_or_copy() {
        let candidate = r#"name = "candidate"
fail-on-rejected = true
[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["1"]]
[[steps]]
name = "output"
type = "csv-output"
file = '${HOPPIN_FALLBACK_OUTPUT}'
min-rows = 1
"#;
        assert!(
            validate_fallback_pipeline(&definition::parse(candidate).unwrap(), "candidate").is_ok()
        );
        for option in [
            "header = false",
            "footer = true",
            "ending-line = 'END'",
            "line-ending = 'none'",
            "enclosure = ''",
            "enclosure = '${CSV_ENCLOSURE}'",
        ] {
            let changed = format!("{candidate}\n{option}\n");
            assert!(
                validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "candidate")
                    .is_err(),
                "{option}"
            );
        }

        let csv_candidate = candidate.replace(
            "type = \"data-grid\"\ncolumns = [\"code\"]\nrows = [[\"1\"]]",
            "type = \"csv-input\"\nfile = \"input.csv\"\nmin-file-rows = 1",
        );
        assert!(
            validate_fallback_pipeline(&definition::parse(&csv_candidate).unwrap(), "candidate")
                .is_ok()
        );
        let unguarded = csv_candidate.replace("min-file-rows = 1", "min-file-rows = 0");
        assert!(
            validate_fallback_pipeline(&definition::parse(&unguarded).unwrap(), "candidate")
                .is_err()
        );
        let changed = candidate.replace("${HOPPIN_FALLBACK_OUTPUT}", "s3://bucket/old.csv");
        assert!(
            validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "candidate").is_err()
        );
        let copy = r#"name = "copy"
[[steps]]
name = "source"
type = "data-grid"
columns = ["trigger"]
rows = [["1"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
query = "COPY INTO T FROM '${HOPPIN_FALLBACK_URI}' PURGE = FALSE"
execute = true
copy-expected-rows = "${HOPPIN_FALLBACK_EXPECTED_ROWS}"
"#;
        assert!(validate_fallback_pipeline(&definition::parse(copy).unwrap(), "copy").is_ok());
        let unguarded_purge = copy.replace(" PURGE = FALSE", "");
        assert!(
            validate_fallback_pipeline(&definition::parse(&unguarded_purge).unwrap(), "copy")
                .is_err()
        );
        let purge_true = copy.replace("PURGE = FALSE", "PURGE = TRUE");
        assert!(
            validate_fallback_pipeline(&definition::parse(&purge_true).unwrap(), "copy").is_err()
        );
        let changed = copy.replace("${HOPPIN_FALLBACK_URI}", "s3://bucket/old.csv");
        assert!(validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "copy").is_err());
        let changed = copy.replace(
            "copy-expected-rows = \"${HOPPIN_FALLBACK_EXPECTED_ROWS}\"\n",
            "",
        );
        assert!(validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "copy").is_err());
    }

    #[test]
    fn live_snowflake_sql_action_reports_success_and_failure() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let definition = parse(
            r#"
[[actions]]
name = "query"
type = "sql"
url = "snowflake://"
sql = """
EXECUTE IMMEDIATE $$
BEGIN
  RETURN 1;
END;
$$
"""
"#,
        )
        .unwrap();
        let result = run(&definition, &RunOptions::default()).unwrap();
        assert!(result.ok, "{:?}", result.actions);
        let invalid = parse(
            r#"
[[actions]]
name = "query"
type = "sql"
url = "snowflake://"
sql = """
EXECUTE IMMEDIATE $$
DECLARE
  expected_failure EXCEPTION (-20001, 'hoppin test');
BEGIN
  RAISE expected_failure;
EXCEPTION
  WHEN OTHER THEN
    RAISE;
END;
$$
"""
"#,
        )
        .unwrap();
        let result = run(&invalid, &RunOptions::default()).unwrap();
        assert!(!result.ok);
        assert!(result.actions[0].message.contains("hoppin test"));
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("売上_*.csv", "売上_202611.csv"));
        assert!(!wildcard("売上_*.csv", "売上_202611.xlsx"));
        assert!(wildcard("a?c", "abc"));
        assert!(wildcard("*", ""));
    }

    #[test]
    fn action_description_round_trips() {
        let src = "[[actions]]\nname='取込'\ntype='success'\nnote=\"一行目\\n二行目\\t注意\"\n";
        let workflow = parse(src).unwrap();
        assert_eq!(
            workflow.actions[0].note.as_deref(),
            Some("一行目\n二行目\t注意")
        );
        let saved = workflow.to_toml();
        assert_eq!(
            parse(&saved).unwrap().actions[0].note,
            workflow.actions[0].note
        );
    }

    #[test]
    fn layout_round_trip() {
        let src = "[[actions]]\nname='取込'\ntype='log'\ntext='x'\n[layout]\n'取込' = [40, 80]\ngone = [1, 2]\n";
        let d = parse(src).unwrap();
        assert!(d.layout.contains(&("取込".to_string(), (40, 80))));
        let text = d.to_toml();
        assert!(text.contains("[layout]\n\"取込\" = [40, 80]"), "{text}");
        assert!(!text.contains("gone"), "{text}");
        assert_eq!(parse(&text).unwrap().layout.len(), 1);
    }

    #[test]
    fn sftp_action_password_must_be_a_reference() {
        let prefix = "format = 1\n[[actions]]\nname = 'send'\ntype = 'sftp-put'\nhost = 'host'\nuser = 'user'\nremote = '/data'\nlocal = 'data'\n";
        let workflow = parse(&format!("{prefix}password = '${{AUTH}}'\n")).unwrap();
        assert_eq!(parse(&workflow.to_toml()).unwrap(), workflow);
        let error = parse(&format!("{prefix}password = 'sensitive-literal'\n")).unwrap_err();
        assert!(error.contains("variable reference"));
        assert!(!error.contains("sensitive-literal"));
    }

    #[test]
    fn parse_and_round_trip() {
        let d = parse(
            r#"
name = "月次"
[parameters]
YM = "202611"
[[actions]]
name = "取込"
type = "pipeline"
file = "load.toml"
params = { YM = "${YM}" }
retries = 2
retry-wait = 5
parallel = true
[[actions]]
name = "通知"
type = "notify"
url = "${HOOK}"
text = "done"
[[actions]]
name = "完了"
type = "log"
text = "done ${YM}"
[[actions]]
name = "失敗"
type = "fail"
[[hops]]
from = "取込"
to = "完了"
[[hops]]
from = "取込"
to = "失敗"
when = "failure"
"#,
        )
        .unwrap();
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        for (src, msg) in [
            (
                "[[actions]]\nname='a'\ntype='pipline'\nfile='x'",
                "did you mean `pipeline`",
            ),
            (
                "[[actions]]\nname='a'\ntype='log'\ntext='x'\n[[hops]]\nfrom='a'\nto='b'",
                "does not exist",
            ),
            (
                "[[actions]]\nname='a'\ntype='log'\ntext='x'\n[[hops]]\nfrom='a'\nto='a'",
                "nowhere to start",
            ),
            (
                "[[actions]]\nname='a'\ntype='log'\ntxt='x'",
                "did you mean `text`",
            ),
        ] {
            let e = parse(src).unwrap_err();
            assert!(e.contains(msg), "{src}: {e}");
        }
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    fn run_toml(dir: &Path, src: &str) -> WorkflowResult {
        let def = parse(src).unwrap();
        let opts = RunOptions {
            base_dir: dir.to_path_buf(),
            ..RunOptions::default()
        };
        run(&def, &opts).unwrap()
    }

    #[test]
    fn empty_folder_checks_files_not_directories_and_matches_whole_names() {
        let dir = std::env::temp_dir().join(format!("hoppin-wf-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/sub")).unwrap();
        let workflow = |extra: &str| {
            format!("[[actions]]\nname='check'\ntype='folder-empty'\nfolder='data'\n{extra}")
        };
        assert!(run_toml(&dir, &workflow("")).ok);
        std::fs::write(dir.join("data/sub/ab"), "x").unwrap();
        assert!(run_toml(&dir, &workflow("")).ok);
        assert!(!run_toml(&dir, &workflow("subfolders=true")).ok);
        std::fs::write(dir.join("data/abc"), "x").unwrap();
        assert!(run_toml(&dir, &workflow("regex='a|ab'")).ok);
        assert!(!run_toml(&dir, &workflow("regex='a|ab'\nsubfolders=true")).ok);
        let def = parse(&workflow("regex='a|ab'\nsubfolders=true")).unwrap();
        assert_eq!(parse(&def.to_toml()).unwrap(), def);
        assert!(parse(&workflow("regex='(?<=x)y'")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("sub", dir.join("data/link")).unwrap();
            let result = run_toml(&dir, &workflow("regex='never'"));
            assert!(!result.ok && result.actions[0].message.contains("symbolic links"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!run_toml(&dir, &workflow("")).ok);
    }

    #[test]
    fn file_metrics_count_size_wildcards_and_direct_files() {
        let dir = std::env::temp_dir().join(format!("hoppin-wf-metrics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/sub")).unwrap();
        std::fs::write(dir.join("data/a.txt"), b"ab").unwrap();
        std::fs::write(dir.join("data/sub/b.txt"), b"abcd").unwrap();
        std::fs::write(dir.join("data/ignore.csv"), b"other").unwrap();
        let action = |rest: &str| format!("[[actions]]\nname='m'\ntype='file-metrics'\n{rest}\n");
        let count = action(
            "source='data'\nregex='.*[.]txt'\nsubfolders=true\nmetric='count'\nis='equal'\nvalue='2'",
        );
        let def = parse(&count).unwrap();
        assert_eq!(parse(&def.to_toml()).unwrap(), def);
        assert!(run_toml(&dir, &count).ok);
        assert!(run_toml(&dir, &count.replace("value='2'", "value='2e0'")).ok);
        assert!(
            !run_toml(
                &dir,
                &count.replace("value='2'", "value='0.00000000000000000000000000001'")
            )
            .ok
        );
        assert!(!run_toml(&dir, &count.replace("value='2'", "value='1_0'")).ok);
        let size = action(
            "source='data'\nregex='.*[.]txt'\nsubfolders=true\nmetric='size'\nscale='kbytes'\nis='equal'\nvalue='0.005859375'",
        );
        assert!(run_toml(&dir, &size).ok);
        assert!(!run_toml(&dir, &size.replace("0.005859375", "1")).ok);
        let single =
            action("source='data/a.txt'\nregex='never'\nmetric='size'\nis='equal'\nvalue='2'");
        assert!(run_toml(&dir, &single).ok);
        assert!(!run_toml(&dir, &single.replace("data/a.txt", "missing")).ok);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("a.txt", dir.join("data/link")).unwrap();
            assert!(!run_toml(&dir, &count).ok);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copy_options() {
        let dir = std::env::temp_dir().join(format!("hoppin-wf-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in/sub")).unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("in/a.csv"), "new").unwrap();
        std::fs::write(dir.join("in/sub/b.csv"), "b").unwrap();
        std::fs::write(dir.join("out/a.csv"), "old").unwrap();
        let wf = |extra: &str| {
            format!(
                "[[actions]]\nname = 'c'\ntype = 'copy-files'\nfiles = 'in/*.csv'\nto = 'out'\n{extra}"
            )
        };
        // Fails by default, and says how to go on.
        let r = run_toml(&dir, &wf(""));
        assert!(
            !r.ok && r.actions[0].message.contains("if-exists"),
            "{:?}",
            r.actions
        );
        let r = run_toml(&dir, &wf("if-exists = 'skip'"));
        assert!(
            r.ok && r.actions[0].message.contains("1 skipped"),
            "{:?}",
            r.actions
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("out/a.csv")).unwrap(),
            "old"
        );
        let r = run_toml(&dir, &wf("if-exists = 'rename'\nsubfolders = true"));
        assert!(r.ok, "{:?}", r.actions);
        assert_eq!(
            std::fs::read_to_string(dir.join("out/a_1.csv")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("out/sub/b.csv")).unwrap(),
            "b"
        );
        let r = run_toml(
            &dir,
            "[[actions]]\nname = 'm'\ntype = 'move-files'\nfiles = 'in/a.csv'\nto = 'done/売上.csv'\nto-file = true\n",
        );
        assert!(r.ok, "{:?}", r.actions);
        assert!(dir.join("done/売上.csv").is_file() && !dir.join("in/a.csv").exists());
        let e = parse("[[actions]]\nname = 'c'\ntype = 'copy-files'\nfiles = 'a'\nto = 'b'\nif-exists = 'skp'\n")
            .unwrap_err();
        assert!(e.contains("did you mean `skip`"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_failures() {
        let dir = std::env::temp_dir().join(format!("hoppin-wf-copyfail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("in/a.csv"), "a").unwrap();
        std::fs::write(dir.join("in/b.csv"), "b").unwrap();
        std::fs::write(dir.join("out/b.csv"), "old").unwrap();
        let act = |ty: &str, files: &str, to: &str, extra: &str| {
            format!(
                "[[actions]]\nname = 'x'\ntype = '{ty}'\nfiles = '{files}'\nto = '{to}'\n{extra}"
            )
        };
        let msg = |r: &WorkflowResult| r.actions[0].message.clone();

        // A conflict found before anything is copied or moved.
        for ty in ["copy-files", "move-files"] {
            let r = run_toml(&dir, &act(ty, "in/*.csv", "out", ""));
            assert!(
                !r.ok && msg(&r).contains("nothing was"),
                "{ty}: {:?}",
                r.actions
            );
            assert!(!dir.join("out/a.csv").exists(), "{ty}");
            assert!(
                dir.join("in/a.csv").is_file() && dir.join("in/b.csv").is_file(),
                "{ty}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("out/b.csv")).unwrap(),
            "old"
        );

        // Onto itself: would empty the file.
        let r = run_toml(
            &dir,
            &act("copy-files", "in/*.csv", "in", "if-exists = 'overwrite'"),
        );
        assert!(!r.ok && msg(&r).contains("onto itself"), "{:?}", r.actions);
        assert_eq!(std::fs::read_to_string(dir.join("in/a.csv")).unwrap(), "a");

        // A file where a folder should be.
        std::fs::write(dir.join("blocked"), "").unwrap();
        let r = run_toml(&dir, &act("copy-files", "in/a.csv", "blocked/sub", ""));
        assert!(
            !r.ok && msg(&r).contains("cannot create"),
            "{:?}",
            r.actions
        );

        // A folder where the file should go.
        std::fs::create_dir_all(dir.join("out2/a.csv")).unwrap();
        let r = run_toml(
            &dir,
            &act("copy-files", "in/a.csv", "out2", "if-exists = 'overwrite'"),
        );
        assert!(!r.ok && msg(&r).contains("is a folder"), "{:?}", r.actions);

        // Several files to one target file.
        let r = run_toml(
            &dir,
            &act("copy-files", "in/*.csv", "one.csv", "to-file = true"),
        );
        assert!(!r.ok && msg(&r).contains("to-file"), "{:?}", r.actions);

        // Nothing matches: nothing to do, as in Hop.
        let r = run_toml(&dir, &act("copy-files", "in/*.xlsx", "out", ""));
        assert!(
            r.ok && msg(&r).contains("0 files copied"),
            "{:?}",
            r.actions
        );
        let r = run_toml(
            &dir,
            "[[actions]]\nname = 'd'\ntype = 'delete-files'\nfiles = 'in/*.xlsx'\n",
        );
        assert!(
            r.ok && msg(&r).contains("0 files deleted"),
            "{:?}",
            r.actions
        );

        // Overwrite after the checks: both files arrive, the old one replaced.
        let r = run_toml(
            &dir,
            &act("move-files", "in/*.csv", "out", "if-exists = 'overwrite'"),
        );
        assert!(r.ok && msg(&r).contains("2 files moved"), "{:?}", r.actions);
        assert_eq!(std::fs::read_to_string(dir.join("out/b.csv")).unwrap(), "b");
        assert!(!dir.join("in/a.csv").exists());

        // Deleting in subfolders too.
        std::fs::create_dir_all(dir.join("del/sub")).unwrap();
        for f in ["del/a.csv", "del/sub/b.csv", "del/sub/c.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let r = run_toml(
            &dir,
            "[[actions]]\nname = 'd'\ntype = 'delete-files'\nfiles = 'del/*.csv'\nsubfolders = true\n",
        );
        assert!(
            r.ok && msg(&r).contains("2 files deleted"),
            "{:?}",
            r.actions
        );
        assert!(dir.join("del/sub/c.txt").exists() && !dir.join("del/sub/b.csv").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod child_wait_tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn detached_returns_before_child_and_child_continues() {
        let (release, released) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let result = child_task(Some(None), None, None, move || {
            released.recv().unwrap();
            done.send(()).unwrap();
            Ok(())
        })
        .unwrap();
        assert!(result.is_none());
        assert!(finished.try_recv().is_err());
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn timeout_stops_child_before_reporting_failure() {
        let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let child_token = token.clone();
        let (done, finished) = mpsc::channel();
        let result = child_task(
            Some(Some(Duration::from_millis(30))),
            Some(token),
            None,
            move || {
                while !child_token.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                done.send(()).unwrap();
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("did not finish"));
        finished.try_recv().unwrap();
    }

    #[test]
    fn parent_cancel_stops_timed_child_without_cancelling_other_runs() {
        let parent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let child = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let child_flag = child.clone();
        let result = child_task(
            Some(Some(Duration::from_secs(2))),
            Some(child.clone()),
            Some(parent),
            move || {
                while !child_flag.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("cancelled"));
        assert!(child.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn waited_children_propagate_results_and_errors() {
        assert_eq!(child_task(None, None, None, || Ok(42)).unwrap(), Some(42));
        assert_eq!(
            child_task(
                Some(Some(Duration::from_secs(2))),
                Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    false
                ))),
                None,
                || Ok(42)
            )
            .unwrap(),
            Some(42)
        );
        assert_eq!(
            child_task(
                Some(Some(Duration::from_secs(2))),
                Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    false
                ))),
                None,
                || Err::<(), _>("failure".into())
            )
            .unwrap_err(),
            "failure"
        );
    }

    #[test]
    fn timed_out_child_cannot_write_after_failure_branch() {
        let dir = std::env::temp_dir().join(format!("hoppin-child-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("child.toml"),
            r#"
[[actions]]
name = "delay"
type = "wait"
seconds = 1
[[actions]]
name = "late"
type = "create-file"
file = "late.txt"
[[hops]]
from = "delay"
to = "late"
"#,
        )
        .unwrap();
        let parent = parse(
            r#"
[[actions]]
name = "child"
type = "workflow"
file = "child.toml"
timeout-ms = 30
[[actions]]
name = "failed"
type = "create-file"
file = "failure.txt"
[[hops]]
from = "child"
to = "failed"
when = "failure"
"#,
        )
        .unwrap();
        let opts = RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = run(&parent, &opts).unwrap();
        assert!(result.ok, "{:?}", result.actions);
        assert!(dir.join("failure.txt").exists());
        assert!(!dir.join("late.txt").exists());
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!dir.join("late.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timed_out_pipeline_does_not_publish_output() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-pipeline-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("input.csv"), "value\n1\n").unwrap();
        std::fs::write(
            dir.join("pipeline.toml"),
            r#"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "delay"
type = "delay"
millis = 1000
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
"#,
        )
        .unwrap();
        let parent = parse(
            r#"
[[actions]]
name = "child"
type = "pipeline"
file = "pipeline.toml"
timeout-ms = 30
[[actions]]
name = "failed"
type = "create-file"
file = "failure.txt"
[[hops]]
from = "child"
to = "failed"
when = "failure"
"#,
        )
        .unwrap();
        let opts = RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = run(&parent, &opts).unwrap();
        assert!(result.ok, "{:?}", result.actions);
        assert!(dir.join("failure.txt").exists());
        assert!(!dir.join("output.csv").exists());
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!dir.join("output.csv").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timed_workflow_cancels_cooperative_detached_grandchild() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-grandchild-timeout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("grand.toml"),
            r#"
[[actions]]
name = "started"
type = "create-file"
file = "started.txt"
[[actions]]
name = "delay"
type = "wait"
seconds = 1
[[actions]]
name = "late"
type = "create-file"
file = "late.txt"
[[hops]]
from = "started"
to = "delay"
[[hops]]
from = "delay"
to = "late"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("middle.toml"),
            r#"
[[actions]]
name = "detached"
type = "workflow"
file = "grand.toml"
wait = false
[[actions]]
name = "delay"
type = "wait"
seconds = 5
[[hops]]
from = "detached"
to = "delay"
"#,
        )
        .unwrap();
        let parent = parse(
            r#"
[[actions]]
name = "timed"
type = "workflow"
file = "middle.toml"
timeout-ms = 500
[[actions]]
name = "after-failure"
type = "wait"
seconds = 2
[[hops]]
from = "timed"
to = "after-failure"
when = "failure"
"#,
        )
        .unwrap();
        let opts = RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        let result = run(&parent, &opts).unwrap();
        assert!(result.ok, "{:?}", result.actions);
        assert!(dir.join("started.txt").exists(), "grandchild did not start");
        assert!(
            !dir.join("late.txt").exists(),
            "cancelled grandchild wrote output"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn workflow_wait_settings_round_trip() {
        let input = r#"name = "wait"
[[actions]]
name = "child"
type = "pipeline"
file = "child.toml"
timeout-ms = "${TIMEOUT}"
"#;
        let parsed = parse(input).unwrap();
        assert!(
            matches!(&parsed.actions[0].kind, ActionKind::Pipeline { wait: ChildWait::Timeout(v), .. } if v == "${TIMEOUT}")
        );
        let encoded = parsed.to_toml();
        assert_eq!(parse(&encoded).unwrap(), parsed);
        let detached = input.replace("timeout-ms = \"${TIMEOUT}\"", "wait = false");
        let parsed = parse(&detached).unwrap();
        assert!(matches!(
            &parsed.actions[0].kind,
            ActionKind::Pipeline {
                wait: ChildWait::Detached,
                ..
            }
        ));
        assert_eq!(parse(&parsed.to_toml()).unwrap(), parsed);
        let invalid = input.replace(
            "timeout-ms = \"${TIMEOUT}\"",
            "wait = false\ntimeout-ms = 20",
        );
        assert!(parse(&invalid).is_err());
    }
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
