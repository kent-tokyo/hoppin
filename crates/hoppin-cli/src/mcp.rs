//! `hoppin mcp`: a Model Context Protocol server on standard input / output.
//!
//! AI clients (Claude Desktop, Claude Code, ...) start `hoppin mcp` and call
//! its tools: inspect files, convert them, and show period replace plans
//! (dry runs). Most tools run this same `hoppin` binary as a child
//! process with checked arguments, so they behave like the command line.
//! Step previews share the Web editor's preview engine.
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

use hoppin_core::paths::canonicalize;
use serde_json::{Value, json};

mod native;
mod tools;

pub use tools::{Deep, Kind, Opt, TOOLS, Tool, Val};

pub const HELP: &str = "\
hoppin mcp: Model Context Protocol server for AI clients (standard input / output)

Usage:
  hoppin mcp [--root DIR]... [--allow-execute] [--review-dir DIR]
  hoppin mcp review DIR PLAN_ID

Tools: doctor, inspect, convert, replace_plan, db_check, db_load_plan,
pipeline_check, pipeline_preview, pipeline_steps, pipeline_validate,
hop_analyze and hop_import. With --review-dir and --allow-execute, use
load_prepare, review the plan in a terminal, then call load_execute.
load_run_status and load_run_history read the saved results.

Options:
  --root DIR        allow only files inside DIR (repeatable); relative paths
                    are resolved against the first DIR. Pipelines, workflows
                    and tests may only name files inside DIR too. Default:
                    any file this user can read; relative paths from the
                    current folder
  --allow-execute   enable execution tools
  --review-dir DIR  existing private directory outside all --root folders;
                    enables reviewed loads and replaces run/test tools

Connection settings come from the environment only: HOPPIN_DB_URL,
HOPPIN_SNOWFLAKE_* (set them in the client's server configuration).

Example (Claude Desktop, claude_desktop_config.json):
  { \"mcpServers\": { \"hoppin\": { \"command\": \"hoppin\",
      \"args\": [\"mcp\", \"--root\", \"/Users/me/data\"] } } }";

/// Protocol versions this server speaks, newest first.
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Longest text kept from one output stream of a tool run.
pub(crate) const MAX_OUTPUT: usize = 200_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub roots: Vec<PathBuf>,
    pub allow_execute: bool,
    pub reviews: Option<PathBuf>,
}

pub fn parse(args: &[String]) -> Result<Option<Config>, String> {
    let mut c = Config::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        // Clients that install from the MCP registry may join a flag and its
        // value: `--root=DIR` is the same as `--root DIR`.
        let (name, joined) = match arg.split_once('=') {
            Some((name @ ("--root" | "--review-dir"), dir)) => (name, Some(dir)),
            _ => (arg.as_str(), None),
        };
        let mut folder = || {
            joined
                .or_else(|| it.next().map(String::as_str))
                .filter(|dir| !dir.is_empty())
        };
        match name {
            "-h" | "--help" => return Ok(None),
            "--allow-execute" => c.allow_execute = true,
            "--review-dir" => {
                let dir = folder().ok_or("--review-dir needs a folder")?;
                c.reviews = Some(
                    canonicalize(Path::new(dir)).map_err(|e| format!("--review-dir {dir}: {e}"))?,
                );
            }
            "--root" => {
                let dir = folder().ok_or("--root needs a folder")?;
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
    if let Some(dir) = &c.reviews {
        crate::mcp_load::check_directory(dir, &c.roots)?;
    }
    Ok(Some(c))
}

/// Runs the server until standard input closes. Returns the exit status.
pub fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("review") => return crate::mcp_load::review(&args[1..]),
        Some("load-worker") => return crate::mcp_load::worker(&args[1..]),
        _ => {}
    }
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
             `db_load_plan` are dry runs: they show the SQL and checks without changing data. \
             Pipelines and workflows (.hoppin.toml): `pipeline_check` checks one without \
             running it. `pipeline_preview` shows sample rows from one step of a local pipeline \
             without writing to its destinations. Apache Hop projects: `hop_analyze` reports what moves to Hoppin, \
             `hop_import` writes Hoppin definitions (new files only).",
        );
        instructions.push_str(" Use pipeline_steps and pipeline_validate to author and check a definition before saving it.");
        if self.config.reviews.is_some() {
            instructions.push_str(" Reviewed database loads use load_prepare. Ask the user to approve the saved plan using hoppin mcp review in their terminal. When execution is enabled, call load_execute with the plan ID and poll load_run_status.");
        } else if self.config.allow_execute {
            instructions.push_str(
                " run_execute and test_execute change data. Use them only when the user asks.",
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
            .filter(|t| self.offers(t))
            .map(Tool::describe)
            .collect()
    }

    fn offers(&self, tool: &Tool) -> bool {
        match tool.name {
            "load_prepare" | "load_run_status" | "load_run_history" => {
                self.config.reviews.is_some()
            }
            "load_execute" => self.config.reviews.is_some() && self.config.allow_execute,
            "run_execute" | "test_execute" => {
                self.config.reviews.is_none() && self.config.allow_execute
            }
            _ => true,
        }
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((-32602, "tools/call needs a tool name".to_string()))?;
        let tool = TOOLS
            .iter()
            .find(|t| t.name == name && self.offers(t))
            .ok_or_else(|| (-32602, format!("unknown tool: {name}")))?;
        let empty = json!({});
        let args = match params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(a) if a.is_object() => a,
            Some(_) => return Err((-32602, "arguments must be an object".into())),
        };
        if tool.name == "pipeline_preview" {
            return Ok(self
                .pipeline_preview(tool, args)
                .unwrap_or_else(|e| tool_result(format!("error: {e}"), true)));
        }
        if tool.command.is_empty() {
            return Ok(match self.native_tool(tool, args) {
                Ok((value, is_error)) => structured_result(value, is_error),
                Err(message) => structured_result(json!({"ok":false,"error":message}), true),
            });
        }
        Ok(match self.command_line(tool, args) {
            Ok(argv) => self.run_tool(&argv),
            Err(e) => tool_result(format!("error: {e}"), true),
        })
    }

    /// The `hoppin` arguments for a tool call, after every check.
    pub fn command_line(&self, tool: &Tool, args: &Value) -> Result<Vec<String>, String> {
        self.command_parts(tool, args).map(|(argv, _)| argv)
    }

    fn command_parts(&self, tool: &Tool, args: &Value) -> Result<(Vec<String>, usize), String> {
        tool.check_arguments(args)?;
        let mut argv: Vec<String> = tool.command.iter().map(|s| s.to_string()).collect();
        let mut positional = Vec::new();
        // For the deep check: --param values and --env-file files.
        let mut given: Vec<(String, String)> = Vec::new();
        let mut env_files: Vec<String> = Vec::new();
        for p in tool.params {
            let v = args.get(p.name).filter(|v| !v.is_null());
            let Some(v) = v else {
                if p.required {
                    return Err(format!("`{}` is required", p.name));
                }
                continue;
            };
            match p.kind {
                Kind::Text | Kind::Object => {
                    return Err("this tool does not run a CLI command".into());
                }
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
                Kind::InputFlag(flag) => {
                    for f in string_list(p.name, v)? {
                        let path = self.path(&f, false)?;
                        if flag == "--env-file" {
                            env_files.push(path.clone());
                        }
                        argv.push(flag.into());
                        argv.push(path);
                    }
                }
                Kind::OutputFlag(flag) => {
                    argv.push(flag.into());
                    argv.push(self.path(&string(p.name, v)?, true)?);
                }
                Kind::Params => {
                    for (k, val) in params(p.name, v)? {
                        argv.push("--param".into());
                        argv.push(format!("{k}={val}"));
                        given.push((k, val));
                    }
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
        match tool.deep {
            Deep::None => {}
            Deep::Definitions => self.check_definitions(&positional, &given, &env_files)?,
            Deep::HopImport => {
                let out = argv
                    .iter()
                    .position(|a| a == "-o")
                    .map(|i| PathBuf::from(&argv[i + 1]));
                let env: Vec<PathBuf> = argv
                    .windows(2)
                    .filter(|w| w[0] == "--env")
                    .map(|w| PathBuf::from(&w[1]))
                    .collect();
                for f in &positional {
                    self.check_hop_import(Path::new(f), out.as_deref(), &env)?;
                }
            }
        }
        argv.extend(tool.fixed.iter().map(|s| s.to_string()));
        let files_at = argv.len();
        argv.extend(positional);
        Ok((argv, files_at))
    }

    /// Whether an absolute path (a pattern allowed in its last parts) is
    /// inside one of the --root folders, links followed.
    fn inside_roots(&self, abs: &Path) -> Result<(), String> {
        if self.config.roots.is_empty() {
            return Ok(());
        }
        let mut fixed = PathBuf::new();
        for c in abs.components() {
            if is_pattern(&c) {
                break;
            }
            fixed.push(c);
        }
        let real = canonical_prefix(&fixed)
            .ok_or_else(|| format!("{}: cannot resolve the path", abs.display()))?;
        if real.components().any(|c| c == Component::ParentDir)
            || !self.config.roots.iter().any(|r| real.starts_with(r))
        {
            return Err(format!(
                "{}: outside the allowed folders (--root)",
                abs.display()
            ));
        }
        Ok(())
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
            self.inside_roots(&abs).map_err(|e| {
                if e.ends_with("(--root)") {
                    format!("{raw}: outside the allowed folders (--root)")
                } else {
                    format!("{raw}: cannot resolve the path")
                }
            })?;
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

fn structured_result(value: Value, is_error: bool) -> Value {
    let text = value.to_string();
    if text.len() > MAX_OUTPUT {
        return tool_result("result exceeds the MCP response size limit".into(), true);
    }
    json!({"content":[{"type":"text","text":text}],"structuredContent":value,"isError":is_error})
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

/// `{"YM": "202611"}` or `["YM=202611"]` as name / value pairs.
fn params(name: &str, v: &Value) -> Result<Vec<(String, String)>, String> {
    let pairs: Vec<(String, String)> = match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| Ok((k.clone(), string(name, v)?)))
            .collect::<Result<_, String>>()?,
        _ => string_list(name, v)?
            .iter()
            .map(|s| crate::run_cmd::split_param(s))
            .collect::<Result<_, String>>()?,
    };
    for (k, _) in &pairs {
        let ok = k
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
            && !k.is_empty()
            && !k.starts_with('-');
        if !ok {
            return Err(format!("`{name}`: `{k}` is not a parameter name"));
        }
    }
    Ok(pairs)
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

#[cfg(test)]
#[path = "../tests/unit/mcp_tests.rs"]
mod tests;
