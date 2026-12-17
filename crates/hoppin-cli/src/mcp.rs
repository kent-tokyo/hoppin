//! `hoppin mcp`: a Model Context Protocol server on standard input / output.
//!
//! AI clients (Claude Desktop, Claude Code, ...) start `hoppin mcp` and call
//! its tools: inspect files, convert them, and show period replace plans
//! (dry runs). Each tool call runs this same `hoppin` binary as a child
//! process with checked arguments, so the tools behave exactly like the
//! command line and nothing they print can reach the protocol stream.
//!
//! Safety:
//! - Tools that change a database (`replace --execute`, `db load --execute`)
//!   are not offered unless the server is started with `--allow-execute`.
//! - Options are checked against a list per tool: a client cannot slip in
//!   `--execute`, `--url` or an option the tool does not know.
//! - `convert` writes only new files: an existing output or reject file is
//!   refused (the command itself never overwrites its input).
//! - `--root DIR` (repeatable) limits every file path to those folders.
//! - Database and Snowflake credentials come only from the environment the
//!   client starts the server with (HOPPIN_DB_URL, HOPPIN_SNOWFLAKE_*), never
//!   from tool arguments, so passwords stay out of the conversation.

use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

pub const HELP: &str = "\
hoppin mcp: Model Context Protocol server for AI clients (standard input / output)

Usage:
  hoppin mcp [--root DIR]... [--allow-execute]

Tools: doctor, inspect, convert, replace_plan, db_check, db_load_plan
(dry runs only). With --allow-execute also replace_execute (Snowflake) and
db_load_execute, which change data.

Options:
  --root DIR        allow only files inside DIR (repeatable); relative paths
                    are resolved against the first DIR. Default: any file
                    this user can read; relative paths from the current folder
  --allow-execute   offer the tools that change data in Snowflake or a database

Connection settings come from the environment only: HOPPIN_DB_URL,
HOPPIN_SNOWFLAKE_* (set them in the client's server configuration).

Example (Claude Desktop, claude_desktop_config.json):
  { \"mcpServers\": { \"hoppin\": { \"command\": \"hoppin\",
      \"args\": [\"mcp\", \"--root\", \"/Users/me/data\"] } } }";

/// Protocol versions this server speaks, newest first.
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Longest text kept from one output stream of a tool run.
const MAX_OUTPUT: usize = 200_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub roots: Vec<PathBuf>,
    pub allow_execute: bool,
}

pub fn parse(args: &[String]) -> Result<Option<Config>, String> {
    let mut c = Config::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--allow-execute" => c.allow_execute = true,
            "--root" => {
                let dir = it.next().ok_or("--root needs a folder")?;
                let canon =
                    canonicalize(Path::new(dir)).map_err(|e| format!("--root {dir}: {e}"))?;
                if !canon.is_dir() {
                    return Err(format!("--root {dir}: not a folder"));
                }
                c.roots.push(canon);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    Ok(Some(c))
}

/// Runs the server until standard input closes. Returns the exit status.
pub fn run(args: &[String]) -> Result<u8, String> {
    let Some(config) = parse(args)? else {
        println!("{HELP}");
        return Ok(0);
    };
    let exe = std::env::current_exe().map_err(|e| format!("cannot find hoppin itself: {e}"))?;
    let server = Server {
        config,
        exe,
        cwd: std::env::current_dir().unwrap_or_default(),
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line) {
            writeln!(stdout, "{reply}").map_err(|e| e.to_string())?;
            stdout.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(0)
}

pub struct Server {
    pub config: Config,
    /// The `hoppin` binary that runs the tools.
    pub exe: PathBuf,
    /// Base of relative paths when no --root is given.
    pub cwd: PathBuf,
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

impl Server {
    /// Handles one JSON-RPC message; `None` for notifications.
    pub fn handle_line(&self, line: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(
                    rpc_error(Value::Null, -32700, &format!("parse error: {e}")).to_string(),
                );
            }
        };
        self.handle(&msg).map(|v| v.to_string())
    }

    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "expected a JSON-RPC object"));
        };
        let method = obj.get("method").and_then(Value::as_str);
        let Some(id) = obj.get("id").cloned() else {
            // Notification (initialized, cancelled, ...): no reply.
            return None;
        };
        let Some(method) = method else {
            // A response to a request we never sent; ignore it.
            return None;
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools()})),
            "tools/call" => self.call(&params),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => rpc_error(id, code, &m),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        let version = asked
            .filter(|v| PROTOCOL_VERSIONS.contains(v))
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        let mut instructions = String::from(
            "Hoppin reads CSV / TSV / Excel files (Japanese, Chinese and Korean encodings \
             detected), converts them, and plans period replace loads into Snowflake or \
             PostgreSQL / MySQL / MariaDB / SQLite. Start with `inspect` to see how a file \
             is read (encoding, header, column types, invalid rows). `replace_plan` and \
             `db_load_plan` are dry runs: they show the SQL and checks without changing data.",
        );
        if self.config.allow_execute {
            instructions.push_str(
                " `replace_execute` and `db_load_execute` change data: show the user the plan \
                 first and run them only when the user asks.",
            );
        } else {
            instructions.push_str(
                " Loads that change data are not available here (the server was started \
                 without --allow-execute); give the user the `hoppin replace ... --execute` \
                 command to run instead.",
            );
        }
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "hoppin", "title": "Hoppin", "version": hoppin_core::VERSION},
            "instructions": instructions,
        })
    }

    pub fn tools(&self) -> Vec<Value> {
        TOOLS
            .iter()
            .filter(|t| self.config.allow_execute || !t.execute)
            .map(Tool::describe)
            .collect()
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((-32602, "tools/call needs a tool name".to_string()))?;
        let tool = TOOLS
            .iter()
            .find(|t| t.name == name && (self.config.allow_execute || !t.execute))
            .ok_or_else(|| (-32602, format!("unknown tool: {name}")))?;
        let empty = json!({});
        let args = match params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(a) if a.is_object() => a,
            Some(_) => return Err((-32602, "arguments must be an object".into())),
        };
        Ok(match self.command_line(tool, args) {
            Ok(argv) => self.run_tool(&argv),
            Err(e) => tool_result(format!("error: {e}"), true),
        })
    }

    /// The `hoppin` arguments for a tool call, after every check.
    pub fn command_line(&self, tool: &Tool, args: &Value) -> Result<Vec<String>, String> {
        let known: Vec<&str> = tool.params.iter().map(|p| p.name).collect();
        for key in args.as_object().into_iter().flatten().map(|(k, _)| k) {
            if !known.contains(&key.as_str()) {
                return Err(format!("unknown argument `{key}`"));
            }
        }
        let mut argv: Vec<String> = tool.command.iter().map(|s| s.to_string()).collect();
        let mut positional = Vec::new();
        for p in tool.params {
            let v = args.get(p.name).filter(|v| !v.is_null());
            let Some(v) = v else {
                if p.required {
                    return Err(format!("`{}` is required", p.name));
                }
                continue;
            };
            match p.kind {
                Kind::Files => {
                    let list = string_list(p.name, v)?;
                    if list.is_empty() {
                        return Err(format!("`{}` needs at least one file", p.name));
                    }
                    for f in list {
                        positional.extend(self.files(&f)?);
                    }
                }
                Kind::InputFile => positional.push(self.path(&string(p.name, v)?, false)?),
                Kind::OutputFile => positional.push(self.path(&string(p.name, v)?, true)?),
                Kind::Flag(flag) => {
                    argv.push(flag.into());
                    argv.push(plain_value(p.name, &string(p.name, v)?)?);
                }
                Kind::ListFlag(flag) => {
                    let list = string_list(p.name, v)?;
                    if list.is_empty() {
                        return Err(format!("`{}` is empty", p.name));
                    }
                    for item in &list {
                        if item.contains(',') {
                            return Err(format!("`{}`: `{item}` contains a comma", p.name));
                        }
                    }
                    argv.push(flag.into());
                    argv.push(plain_value(p.name, &list.join(","))?);
                }
                Kind::Options => {
                    let list = string_list(p.name, v)?;
                    argv.extend(self.options(tool.options, &list)?);
                }
            }
        }
        if let Some(one_of) = tool.one_of {
            let given = one_of
                .iter()
                .filter(|k| args.get(**k).is_some_and(|v| !v.is_null()));
            if given.count() != 1 {
                return Err(format!("give exactly one of `{}`", one_of.join("`, `")));
            }
        }
        argv.extend(tool.fixed.iter().map(|s| s.to_string()));
        argv.extend(positional);
        Ok(argv)
    }

    /// Checks `--option [value]` items against the tool's list.
    fn options(&self, allowed: &[Opt], items: &[String]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let mut it = items.iter();
        while let Some(item) = it.next() {
            let (flag, inline) = match item.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
                _ => (item.as_str(), None),
            };
            let Some(opt) = allowed.iter().find(|o| o.flag == flag) else {
                return Err(if flag.starts_with('-') {
                    format!("option `{flag}` is not available here")
                } else {
                    format!("`{item}` is not an option (files go in their own argument)")
                });
            };
            out.push(flag.to_string());
            match opt.value {
                Val::None => {
                    if inline.is_some() {
                        return Err(format!("`{flag}` takes no value"));
                    }
                }
                Val::Text | Val::NewFile => {
                    let v = match inline {
                        Some(v) => v,
                        None => it
                            .next()
                            .cloned()
                            .ok_or_else(|| format!("`{flag}` needs a value"))?,
                    };
                    if opt.value == Val::NewFile {
                        out.push(self.path(&v, true)?);
                    } else {
                        out.push(plain_value(flag, &v)?);
                    }
                }
            }
        }
        Ok(out)
    }

    /// A file or a pattern, expanded here (there is no shell to do it), each
    /// match checked against --root.
    fn files(&self, raw: &str) -> Result<Vec<String>, String> {
        let first = self.path(raw, false)?;
        if !raw.contains(['*', '?', '[']) || Path::new(&first).is_file() {
            return Ok(vec![first]);
        }
        let mut out = Vec::new();
        for entry in glob::glob(&first).map_err(|e| format!("{raw}: {e}"))? {
            let m = entry.map_err(|e| format!("{raw}: {e}"))?;
            if m.is_file() {
                out.push(self.path(&m.to_string_lossy(), false)?);
            }
        }
        if out.is_empty() {
            return Err(format!("{raw}: no file matches"));
        }
        out.sort();
        Ok(out)
    }

    /// An absolute path, checked against --root. `new_file`: must not exist yet.
    pub fn path(&self, raw: &str, new_file: bool) -> Result<String, String> {
        if raw.is_empty() {
            return Err("empty path".into());
        }
        let p = Path::new(raw);
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.config.roots.first().unwrap_or(&self.cwd).join(p)
        };
        let has_glob = abs.components().any(|c| is_pattern(&c));
        if new_file && has_glob {
            return Err(format!("{raw}: an output file cannot be a pattern"));
        }
        if !self.config.roots.is_empty() {
            if abs.components().any(|c| c == Component::ParentDir) {
                return Err(format!("{raw}: `..` is not allowed with --root"));
            }
            // The part before the first pattern character must be inside a root.
            let mut fixed = PathBuf::new();
            for c in abs.components() {
                if is_pattern(&c) {
                    break;
                }
                fixed.push(c);
            }
            let real = canonical_prefix(&fixed)
                .ok_or_else(|| format!("{raw}: cannot resolve the path"))?;
            if !self.config.roots.iter().any(|r| real.starts_with(r)) {
                return Err(format!("{raw}: outside the allowed folders (--root)"));
            }
        }
        if new_file && std::fs::symlink_metadata(&abs).is_ok() {
            return Err(format!(
                "{raw}: the file exists; Hoppin's MCP server only writes new files"
            ));
        }
        Ok(abs.to_string_lossy().into_owned())
    }

    fn run_tool(&self, argv: &[String]) -> Value {
        let out = Command::new(&self.exe)
            .args(argv)
            .stdin(Stdio::null())
            .output();
        let out = match out {
            Ok(o) => o,
            Err(e) => return tool_result(format!("error: cannot run hoppin: {e}"), true),
        };
        let code = out.status.code();
        let mut text = clip(&String::from_utf8_lossy(&out.stdout));
        let stderr = clip(&String::from_utf8_lossy(&out.stderr));
        if !stderr.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&stderr);
        }
        match code {
            Some(0) => {}
            Some(2) => text
                .push_str("\n(exit status 2: some rows were rejected or look invalid; see above)"),
            Some(c) => text.push_str(&format!("\n(exit status {c})")),
            None => text.push_str("\n(stopped by a signal)"),
        }
        tool_result(text, !matches!(code, Some(0) | Some(2)))
    }
}

fn tool_result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn clip(s: &str) -> String {
    if s.len() <= MAX_OUTPUT {
        return s.to_string();
    }
    let mut end = MAX_OUTPUT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… (output cut at {MAX_OUTPUT} bytes)", &s[..end])
}

/// Whether a path component holds a pattern character. Only file and
/// folder names count: Windows' `\\?\` prefix is not a pattern.
fn is_pattern(c: &Component) -> bool {
    matches!(c, Component::Normal(n) if n.to_string_lossy().contains(['*', '?', '[']))
}

/// `std::fs::canonicalize` without Windows' verbatim prefix (`\\?\C:\x`
/// becomes `C:\x`, `\\?\UNC\srv\x` becomes `\\srv\x`), so paths compare
/// with, and print like, the paths users and clients write.
fn canonicalize(p: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    if cfg!(windows) {
        let s = c.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(c)
}

/// The canonical form of the longest existing ancestor, with the rest appended.
fn canonical_prefix(p: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = canonicalize(&cur) {
            let mut out = c;
            for r in rest.iter().rev() {
                out.push(r);
            }
            return Some(out);
        }
        rest.push(cur.file_name()?.to_os_string());
        cur = cur.parent()?.to_path_buf();
    }
}

fn string(name: &str, v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(format!("`{name}` must be a string")),
    }
}

fn string_list(name: &str, v: &Value) -> Result<Vec<String>, String> {
    match v {
        Value::Array(items) => items.iter().map(|i| string(name, i)).collect(),
        Value::String(s) => Ok(vec![s.clone()]),
        _ => Err(format!("`{name}` must be a list of strings")),
    }
}

/// A value must not be read as another option by the command line parser.
fn plain_value(name: &str, v: &str) -> Result<String, String> {
    if v.starts_with('-') && v.parse::<f64>().is_err() {
        return Err(format!("`{name}`: value `{v}` looks like an option"));
    }
    Ok(v.to_string())
}

// ---------------------------------------------------------------------------
// Tool table

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Val {
    None,
    Text,
    /// A file the command writes: checked like `output`.
    NewFile,
}

pub struct Opt {
    flag: &'static str,
    value: Val,
}

const fn o(flag: &'static str, value: Val) -> Opt {
    Opt { flag, value }
}

#[derive(Clone, Copy)]
pub enum Kind {
    Files,
    InputFile,
    OutputFile,
    Flag(&'static str),
    ListFlag(&'static str),
    Options,
}

pub struct Param {
    name: &'static str,
    kind: Kind,
    required: bool,
    description: &'static str,
}

const fn p(name: &'static str, kind: Kind, required: bool, description: &'static str) -> Param {
    Param {
        name,
        kind,
        required,
        description,
    }
}

pub struct Tool {
    pub name: &'static str,
    title: &'static str,
    description: &'static str,
    command: &'static [&'static str],
    /// Arguments always added (after the options, before the files).
    fixed: &'static [&'static str],
    params: &'static [Param],
    options: &'static [Opt],
    one_of: Option<&'static [&'static str]>,
    read_only: bool,
    /// Changes data; offered only with --allow-execute.
    pub execute: bool,
}

const INSPECT_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--lang", Val::Text),
    o("--delimiter", Val::Text),
    o("--header", Val::Text),
    o("--null", Val::Text),
    o("--decimal", Val::Text),
    o("--date-order", Val::Text),
    o("--locale", Val::Text),
    o("--empty-is-text", Val::None),
    o("--normalize-width", Val::None),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--type", Val::Text),
    o("--allow-no-match", Val::None),
    o("--fail-on-invalid", Val::None),
];

const CONVERT_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--lang", Val::Text),
    o("--delimiter", Val::Text),
    o("--header", Val::Text),
    o("--null", Val::Text),
    o("--empty-is-text", Val::None),
    o("--normalize-width", Val::None),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--to", Val::Text),
    o("--out-delimiter", Val::Text),
    o("--reject", Val::NewFile),
    o("--cp932-compat", Val::None),
    o("--crlf", Val::None),
    o("--sheet-column", Val::Text),
];

const PLAN_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--null", Val::Text),
    o("--decimal", Val::Text),
    o("--date-order", Val::Text),
    o("--locale", Val::Text),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--sum-columns", Val::Text),
    o("--max-change", Val::Text),
    o("--skip-rows", Val::Text),
    o("--skip-total-rows", Val::None),
    o("--unpivot", Val::Text),
    o("--unpivot-to", Val::Text),
    o("--unpivot-keep-empty", Val::None),
    o("--history-table", Val::Text),
    o("--tz-offset", Val::Text),
    o("--today", Val::Text),
    o("--load-id", Val::Text),
    o("--add-column", Val::Text),
    o("--match-columns", Val::Text),
    o("--period-from-name", Val::Text),
    o("--skip-unrecognized", Val::None),
    o("--allow-delete-all", Val::None),
    o("--on-missing", Val::Text),
    o("--same-month", Val::Text),
];

const EXECUTE_OPTS: &[Opt] = &[
    o("--encoding", Val::Text),
    o("--null", Val::Text),
    o("--decimal", Val::Text),
    o("--date-order", Val::Text),
    o("--locale", Val::Text),
    o("--sheet", Val::Text),
    o("--header-row", Val::Text),
    o("--header-rows", Val::Text),
    o("--data-start", Val::Text),
    o("--merged", Val::Text),
    o("--skip-hidden", Val::None),
    o("--xls-codepage", Val::Text),
    o("--max-cells", Val::Text),
    o("--max-memory", Val::Text),
    o("--password-env", Val::Text),
    o("--sum-columns", Val::Text),
    o("--max-change", Val::Text),
    o("--skip-rows", Val::Text),
    o("--skip-total-rows", Val::None),
    o("--unpivot", Val::Text),
    o("--unpivot-to", Val::Text),
    o("--unpivot-keep-empty", Val::None),
    o("--history-table", Val::Text),
    o("--tz-offset", Val::Text),
    o("--today", Val::Text),
    o("--load-id", Val::Text),
    o("--add-column", Val::Text),
    o("--match-columns", Val::Text),
    o("--period-from-name", Val::Text),
    o("--skip-unrecognized", Val::None),
    o("--allow-delete-all", Val::None),
    o("--on-missing", Val::Text),
    o("--same-month", Val::Text),
    o("--skip-unchanged", Val::None),
    o("--job", Val::Text),
    o("--notify", Val::Text),
    o("--notify-success", Val::Text),
    o("--notify-failure", Val::Text),
];

const FILES: Param = p(
    "files",
    Kind::Files,
    true,
    "Files or patterns (data/*.csv). CSV / TSV (.gz too) or Excel (.xlsx .xlsm .xlsb .xls .ods).",
);
const OPTIONS_DOC: &str = "More command line options, e.g. [\"--encoding\", \"cp932\"]. Only the options listed in the tool description are accepted.";

const REPLACE_PARAMS: &[Param] = &[
    FILES,
    p(
        "table",
        Kind::Flag("--table"),
        true,
        "Target table (Snowflake: DB.SCHEMA.TABLE).",
    ),
    p(
        "columns",
        Kind::ListFlag("--columns"),
        true,
        "Target columns, in file column order.",
    ),
    p(
        "period",
        Kind::Flag("--period"),
        true,
        "Months to replace: 202611, 2026-11, 2026, this-month, last-month, this-year, last-year, last-N-months; comma-separated.",
    ),
    p(
        "month_column",
        Kind::Flag("--month-column"),
        false,
        "Column holding the month (YYYYMM). Give this or date_column.",
    ),
    p(
        "date_column",
        Kind::Flag("--date-column"),
        false,
        "Date column used to select the months. Give this or month_column.",
    ),
    p("options", Kind::Options, false, OPTIONS_DOC),
];

const DB_LOAD_PARAMS: &[Param] = &[
    FILES,
    p("table", Kind::Flag("--table"), true, "Target table."),
    p(
        "columns",
        Kind::ListFlag("--columns"),
        true,
        "Target columns, in file column order.",
    ),
    p(
        "mode",
        Kind::Flag("--mode"),
        false,
        "replace (default: delete the selected months, insert the files) or append.",
    ),
    p(
        "period",
        Kind::Flag("--period"),
        false,
        "Months to replace (replace mode): 202611, 2026, this-month, last-N-months, ...",
    ),
    p(
        "month_column",
        Kind::Flag("--month-column"),
        false,
        "Column holding the month (replace mode).",
    ),
    p(
        "date_column",
        Kind::Flag("--date-column"),
        false,
        "Date column used to select the months (replace mode).",
    ),
    p("options", Kind::Options, false, OPTIONS_DOC),
];

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "doctor",
        title: "Hoppin environment",
        description: "Hoppin version, OS, supported encodings and connectors.",
        command: &["doctor"],
        fixed: &[],
        params: &[],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
    },
    Tool {
        name: "inspect",
        title: "Inspect files",
        description: "Show how Hoppin reads CSV / TSV / Excel files, as JSON: encoding (CP932, \
            EUC-JP, GBK, GB18030, Big5, CP949 and European Windows / ISO code pages detected), delimiter, header, row and column \
            counts, invalid rows, suspected mojibake, the period in the file name and each \
            column's inferred type. Excel: real format, sheets, header row, error cells. \
            Options: --encoding, --lang (ja, zh-Hans, zh-Hant, ko, hu, pl, de, fr, ru, ...), --delimiter, --header, \
            --null, --empty-is-text, --normalize-width, --decimal, --date-order, --locale, --type COL=TYPE, --allow-no-match, \
            --fail-on-invalid, --sheet, --header-row, --header-rows, --data-start, --merged, \
            --skip-hidden, --xls-codepage, --max-cells, --max-memory, --password-env VAR.",
        command: &["inspect"],
        fixed: &["--json"],
        params: &[FILES, p("options", Kind::Options, false, OPTIONS_DOC)],
        options: INSPECT_OPTS,
        one_of: None,
        read_only: true,
        execute: false,
    },
    Tool {
        name: "convert",
        title: "Convert a file",
        description: "Write a CSV / TSV or Excel file as a new CSV (any supported encoding, \
            e.g. CP932 to UTF-8) or .xlsx file. Rows that don't fit are counted and written \
            to the reject file (--reject FILE), never dropped silently. Only writes new \
            files: an existing output or reject file is refused. Options: the read options \
            of inspect, --to ENCODING, --out-delimiter, --reject FILE, --cp932-compat, \
            --crlf, --sheet NAME|N|all, --sheet-column NAME.",
        command: &["convert"],
        fixed: &[],
        params: &[
            p("input", Kind::InputFile, true, "File to read."),
            p(
                "output",
                Kind::OutputFile,
                true,
                "New file to write (.csv, .tsv or .xlsx).",
            ),
            p("options", Kind::Options, false, OPTIONS_DOC),
        ],
        options: CONVERT_OPTS,
        one_of: None,
        read_only: false,
        execute: false,
    },
    Tool {
        name: "replace_plan",
        title: "Plan a period replace (dry run)",
        description: "Dry run of a Snowflake period replace load: which files feed which \
            months, months without a file, and the SQL (DELETE the selected months and \
            INSERT the rows in one transaction, with row-count and total checks and load \
            history). Changes nothing and does not connect. Options: --encoding, --null, --decimal, --date-order, --locale, \
            --sum-columns A,B, --history-table, --tz-offset, --today YYYYMM, --load-id, \
            --period-from-name, --skip-unrecognized, --allow-delete-all, --on-missing \
            skip|error|delete, --same-month all|error, and the Excel read options.",
        command: &["replace-plan"],
        fixed: &[],
        params: REPLACE_PARAMS,
        options: PLAN_OPTS,
        one_of: Some(&["month_column", "date_column"]),
        read_only: true,
        execute: false,
    },
    Tool {
        name: "db_check",
        title: "Check a database",
        description: "Connect to the database in HOPPIN_DB_URL (PostgreSQL, MySQL, MariaDB, \
            SQLite) and report settings that lose or confuse Japanese, Chinese and Korean \
            text: non-UTF-8 encodings, MySQL utf8mb3 columns, loose collations, non-InnoDB \
            tables. Reads only.",
        command: &["db", "check"],
        fixed: &[],
        params: &[p(
            "table",
            Kind::Flag("--table"),
            false,
            "Also check this table's columns.",
        )],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
    },
    Tool {
        name: "db_load_plan",
        title: "Plan a database load (dry run)",
        description: "Dry run of `hoppin db load` into the database in HOPPIN_DB_URL: period \
            replace (default) or append, with the SQL, checks and load history it would \
            use. Changes nothing. Options as replace_plan.",
        command: &["db", "load"],
        fixed: &[],
        params: DB_LOAD_PARAMS,
        options: PLAN_OPTS,
        one_of: None,
        read_only: true,
        execute: false,
    },
    Tool {
        name: "replace_execute",
        title: "Run a period replace in Snowflake",
        description: "CHANGES DATA. Runs a Snowflake period replace load: deletes the \
            selected months from the table and inserts the files' rows in one transaction, \
            with checks and load history. Connection from HOPPIN_SNOWFLAKE_* variables. \
            Show the user replace_plan first and run this only when the user asks. Options \
            as replace_plan, plus --skip-unchanged, --job, --notify URL, --notify-success, \
            --notify-failure.",
        command: &["replace"],
        fixed: &["--execute"],
        params: REPLACE_PARAMS,
        options: EXECUTE_OPTS,
        one_of: Some(&["month_column", "date_column"]),
        read_only: false,
        execute: true,
    },
    Tool {
        name: "db_load_execute",
        title: "Run a database load",
        description: "CHANGES DATA. Runs `hoppin db load --execute` into the database in \
            HOPPIN_DB_URL: period replace (delete the selected months, insert the files) or \
            append, in one transaction with checks and load history. Show the user \
            db_load_plan first and run this only when the user asks. Options as \
            replace_execute.",
        command: &["db", "load"],
        fixed: &["--execute"],
        params: DB_LOAD_PARAMS,
        options: EXECUTE_OPTS,
        one_of: None,
        read_only: false,
        execute: true,
    },
];

impl Tool {
    fn describe(&self) -> Value {
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let schema = match p.kind {
                Kind::Files | Kind::ListFlag(_) | Kind::Options => json!({
                    "type": "array", "items": {"type": "string"}, "description": p.description
                }),
                _ => json!({"type": "string", "description": p.description}),
            };
            props.insert(p.name.into(), schema);
            if p.required {
                required.push(p.name);
            }
        }
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": {
                "type": "object",
                "properties": props,
                "required": required,
                "additionalProperties": false,
            },
            "annotations": {
                "title": self.title,
                "readOnlyHint": self.read_only,
                "destructiveHint": self.execute,
                "idempotentHint": self.read_only,
                "openWorldHint": self.execute || self.name.starts_with("db_"),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(roots: Vec<PathBuf>, allow_execute: bool) -> Server {
        Server {
            config: Config {
                roots,
                allow_execute,
            },
            exe: PathBuf::from("hoppin"),
            cwd: std::env::temp_dir(),
        }
    }

    fn tool(name: &str) -> &'static Tool {
        TOOLS.iter().find(|t| t.name == name).unwrap()
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hoppin-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        canonicalize(&d).unwrap()
    }

    /// An absolute path on this OS (`/tmp/a.csv`, `C:/tmp/a.csv` on Windows).
    fn abs(p: &str) -> String {
        if cfg!(windows) {
            format!("C:{p}")
        } else {
            p.to_string()
        }
    }

    #[test]
    fn initialize_and_list() {
        let s = server(vec![], false);
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize",
                "params":{"protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"t","version":"1"}}}))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["serverInfo"]["name"], "hoppin");
        // Unknown versions get ours.
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":2,"method":"initialize",
                "params":{"protocolVersion":"1999-01-01"}}))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
        assert!(
            s.handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .is_none()
        );
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}))
            .unwrap();
        let names: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "doctor",
                "inspect",
                "convert",
                "replace_plan",
                "db_check",
                "db_load_plan"
            ]
        );
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":4,"method":"nope"}))
            .unwrap();
        assert_eq!(r["error"]["code"], -32601);
        assert!(s.handle_line("{oops").unwrap().contains("-32700"));
    }

    #[test]
    fn execute_tools_need_the_flag() {
        let s = server(vec![], false);
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"replace_execute","arguments":{}}}))
            .unwrap();
        assert_eq!(r["error"]["code"], -32602);
        let s = server(vec![], true);
        let names: Vec<String> = s
            .tools()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.contains(&"replace_execute".to_string()));
        assert!(names.contains(&"db_load_execute".to_string()));
        let t = s
            .tools()
            .into_iter()
            .find(|t| t["name"] == "replace_execute")
            .unwrap();
        assert_eq!(t["annotations"]["destructiveHint"], true);
    }

    #[test]
    fn options_are_checked() {
        let s = server(vec![], false);
        let args =
            json!({"files": [abs("/tmp/a.csv")], "options": ["--encoding", "cp932", "--lang=ja"]});
        let argv = s.command_line(tool("inspect"), &args).unwrap();
        assert_eq!(
            argv,
            [
                "inspect",
                "--encoding",
                "cp932",
                "--lang",
                "ja",
                "--json",
                &abs("/tmp/a.csv")
            ]
        );
        for bad in [
            json!(["--execute"]),
            json!(["--url", "postgres://x"]),
            json!(["--notify", "https://x"]),
            json!(["extra.csv"]),
            json!(["--encoding"]),
            json!(["--encoding", "--execute"]),
            json!(["--crlf=1"]),
        ] {
            let args = json!({"files": [abs("/tmp/a.csv")], "options": bad});
            assert!(s.command_line(tool("inspect"), &args).is_err(), "{bad}");
        }
        // The plan tool never gets --execute, even as a value.
        let args = json!({"files": [abs("/tmp/a.csv")], "table": "DB.S.T", "columns": ["A", "B"],
            "period": "202611", "month_column": "YM", "options": ["--execute"]});
        assert!(s.command_line(tool("replace_plan"), &args).is_err());
        let args = json!({"files": [abs("/tmp/a.csv")], "table": "--execute", "columns": ["A"],
            "period": "202611", "month_column": "YM"});
        assert!(s.command_line(tool("replace_plan"), &args).is_err());
        // Unknown arguments and missing ones.
        assert!(
            s.command_line(tool("inspect"), &json!({"files": ["a"], "url": "x"}))
                .is_err()
        );
        assert!(s.command_line(tool("inspect"), &json!({})).is_err());
        assert!(
            s.command_line(tool("inspect"), &json!({"files": ["-rf"]}))
                .is_ok_and(|a| a.last().unwrap().ends_with("-rf"))
        );
    }

    #[test]
    fn replace_plan_command() {
        let s = server(vec![], false);
        let args = json!({"files": [abs("/d/売上_202611.xlsx")], "table": "DB.S.SALES",
            "columns": ["YM", "STORE", "AMOUNT"], "period": "last-2-months",
            "month_column": "YM", "options": ["--sum-columns", "AMOUNT", "--today", "202612"]});
        let argv = s.command_line(tool("replace_plan"), &args).unwrap();
        assert_eq!(
            argv,
            [
                "replace-plan",
                "--table",
                "DB.S.SALES",
                "--columns",
                "YM,STORE,AMOUNT",
                "--period",
                "last-2-months",
                "--month-column",
                "YM",
                "--sum-columns",
                "AMOUNT",
                "--today",
                "202612",
                &abs("/d/売上_202611.xlsx")
            ]
        );
        let both = json!({"files": [abs("/d/a.csv")], "table": "T", "columns": ["A"], "period": "2026",
            "month_column": "YM", "date_column": "D"});
        assert!(s.command_line(tool("replace_plan"), &both).is_err());
        let s = server(vec![], true);
        let argv = s.command_line(tool("replace_execute"), &args).unwrap();
        assert_eq!(argv[0], "replace");
        assert!(argv.contains(&"--execute".to_string()));
    }

    #[test]
    fn roots_and_new_files() {
        let root = tmpdir("root");
        let other = tmpdir("other");
        std::fs::write(root.join("a.csv"), "x\n1\n").unwrap();
        std::fs::write(other.join("b.csv"), "x\n1\n").unwrap();
        let s = server(vec![root.clone()], false);
        assert_eq!(
            s.path("a.csv", false).unwrap(),
            root.join("a.csv").to_string_lossy()
        );
        assert!(s.path("data/*.csv", false).is_ok());
        assert_eq!(
            s.files("*.csv").unwrap(),
            [root.join("a.csv").to_string_lossy()]
        );
        assert!(s.files("*.tsv").is_err());
        assert!(
            s.path(&other.join("b.csv").to_string_lossy(), false)
                .is_err()
        );
        assert!(s.path("../x.csv", false).is_err());
        assert!(
            s.path(&format!("{}/*.csv", other.display()), false)
                .is_err()
        );
        // Output files must be new.
        assert!(s.path("a.csv", true).is_err());
        assert!(s.path("new/out.csv", true).is_ok());
        assert!(s.path("out*.csv", true).is_err());
        let args = json!({"input": "a.csv", "output": "b.csv", "options": ["--reject", "a.csv"]});
        assert!(s.command_line(tool("convert"), &args).is_err());
        let args = json!({"input": "a.csv", "output": "b.csv", "options": ["--reject", "r.csv", "--to", "cp932"]});
        let argv = s.command_line(tool("convert"), &args).unwrap();
        assert_eq!(argv[0], "convert");
        assert!(argv.last().unwrap().ends_with("b.csv"));
        #[cfg(unix)]
        {
            // A link inside the root that points outside it.
            std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
            assert!(s.path("link/b.csv", false).is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn clip_long_output() {
        let s = "あ".repeat(MAX_OUTPUT);
        let c = clip(&s);
        assert!(c.len() < s.len());
        assert!(c.ends_with("bytes)"));
    }
}
