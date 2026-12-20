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
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--allow-execute" => c.allow_execute = true,
            "--review-dir" => {
                let dir = it.next().ok_or("--review-dir needs a folder")?;
                c.reviews = Some(
                    canonicalize(Path::new(dir)).map_err(|e| format!("--review-dir {dir}: {e}"))?,
                );
            }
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

    fn native_tool(&self, tool: &Tool, args: &Value) -> Result<(Value, bool), String> {
        tool.check_arguments(args)?;
        match tool.name {
            "pipeline_steps" => {
                return Ok((
                    json!({
                        "format":1, "steps":hoppin_server::pipeline::step_types()
                    }),
                    false,
                ));
            }
            "pipeline_validate" => return self.pipeline_validate(args),
            _ => {}
        }
        let root = self
            .config
            .reviews
            .as_deref()
            .ok_or("reviewed loads are disabled")?;
        let value = match tool.name {
            "load_prepare" => {
                let (kind, command, prefix) = match string("kind", &args["kind"])?.as_str() {
                    "database" => (crate::mcp_load::Kind::Database, "db_load_plan", 2),
                    "snowflake" => (crate::mcp_load::Kind::Snowflake, "replace_plan", 1),
                    _ => return Err("kind must be database or snowflake".into()),
                };
                let plan = TOOLS
                    .iter()
                    .find(|t| t.name == command)
                    .expect("load plan tool");
                if !args["arguments"].is_object() {
                    return Err("arguments must be an object".into());
                }
                let (argv, files_at) = self.command_parts(plan, &args["arguments"])?;
                let args = argv.into_iter().skip(prefix).collect();
                crate::mcp_load::prepare(root, &self.config.roots, kind, args, files_at - prefix)?
            }
            "load_execute" => crate::mcp_load::start(
                root,
                &self.config.roots,
                &string("plan_id", &args["plan_id"])?,
                &self.exe,
            )?,
            "load_run_status" => {
                crate::mcp_load::status(root, &string("run_id", &args["run_id"])?)?
            }
            "load_run_history" => crate::mcp_load::history(root)?,
            _ => return Err("unknown native tool".into()),
        };
        let failed = tool.name == "load_execute" && value["status"] == "failed";
        Ok((value, failed))
    }

    fn pipeline_validate(&self, args: &Value) -> Result<(Value, bool), String> {
        use hoppin_server::pipeline::{Pipeline, compose, parse_text};
        let (model, validated) = match (&args["source"], &args["pipeline"]) {
            (Value::String(text), Value::Null) => {
                let result = parse_text(text);
                (result.pipeline.clone(), result)
            }
            (Value::Null, model) if model.is_object() => {
                let model: Pipeline =
                    serde_json::from_value(model.clone()).map_err(|e| e.to_string())?;
                if !matches!(model.kind.as_str(), "" | "pipeline" | "workflow") {
                    return Err("pipeline.kind must be pipeline or workflow".into());
                }
                let validated = compose(&model);
                (Some(model), validated)
            }
            _ => return Err("give exactly one of source (TOML text) or pipeline (object)".into()),
        };
        if let Some(problem) = validated.problem {
            return Ok((
                json!({"valid":false, "diagnostics":[{"severity":"error","problem":problem}]}),
                true,
            ));
        }
        let mut diagnostics = Vec::new();
        let mut counts = Vec::new();
        let check_rows = !args["step"].is_null();
        if check_rows {
            let step = string("step", &args["step"])?;
            let model = model.ok_or("expected a pipeline definition")?;
            let base = if args["base_dir"].is_null() {
                self.config.roots.first().unwrap_or(&self.cwd).clone()
            } else {
                let raw = self.path(&string("base_dir", &args["base_dir"])?, false)?;
                let base = canonicalize(Path::new(&raw)).map_err(|e| e.to_string())?;
                if !base.is_dir()
                    || (!self.config.roots.is_empty()
                        && !self.config.roots.iter().any(|root| base.starts_with(root)))
                {
                    return Err("base_dir must be a directory inside --root".into());
                }
                base
            };
            let params = if args["params"].is_null() {
                vec![]
            } else {
                params("params", &args["params"])?
            };
            let answer = hoppin_server::run::preview_local(
                &model,
                &step,
                &params,
                &base,
                &self.config.roots,
            );
            if answer.problem.is_some() || answer.blocked.is_some() {
                return Ok((
                    json!({"valid":false,"diagnostics":[{
                        "severity":"error","problem":answer.problem,"blocked":answer.blocked
                    }]}),
                    true,
                ));
            }
            for count in &answer.counts {
                let rejected = count.rejected + count.to_error;
                if rejected > 0 {
                    diagnostics.push(json!({"severity":"warning","code":"rejected_rows",
                        "step":count.step,"rejected_rows":rejected,"routed_to_error":count.to_error}));
                }
            }
            counts = answer.counts;
        } else if !args["base_dir"].is_null() || !args["params"].is_null() {
            return Err("base_dir and params require a step to check".into());
        }
        Ok((
            json!({"valid":true,"validation":if check_rows {"local_step"} else {"definition"},
            "definition":validated.toml,"diagnostics":diagnostics,"counts":counts}),
            false,
        ))
    }

    fn pipeline_preview(&self, tool: &Tool, args: &Value) -> Result<Value, String> {
        tool.check_arguments(args)?;
        let path = self.path(&string("definition", &args["definition"])?, false)?;
        let path = Path::new(&path);
        let real = canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if !self.config.roots.is_empty()
            && !self.config.roots.iter().any(|root| real.starts_with(root))
        {
            return Err("definition is outside the allowed folders (--root)".into());
        }
        if !real.is_file() {
            return Err("definition must be a regular file".into());
        }
        let step = string("step", &args["step"])?;
        let given = args
            .get("params")
            .filter(|v| !v.is_null())
            .map(|v| params("params", v))
            .transpose()?
            .unwrap_or_default();
        let source =
            std::fs::read_to_string(real).map_err(|e| format!("{}: {e}", path.display()))?;
        let parsed = hoppin_server::pipeline::parse_text(&source);
        if let Some(problem) = parsed.problem {
            return Err(problem.message);
        }
        let pipeline = parsed.pipeline.ok_or("expected a pipeline definition")?;
        let base = path.parent().unwrap_or(&self.cwd);
        let answer =
            hoppin_server::run::preview_local(&pipeline, &step, &given, base, &self.config.roots);
        let is_error = answer.problem.is_some() || answer.blocked.is_some();
        let text = serde_json::to_string(&answer).map_err(|e| e.to_string())?;
        if text.len() > MAX_OUTPUT {
            return Err("preview exceeds the response size limit; select fewer columns or preview a smaller input".into());
        }
        Ok(tool_result(text, is_error))
    }

    /// The files the definitions read and write, and the definitions they
    /// run, must be inside --root too; `shell` actions are refused.
    fn check_definitions(
        &self,
        files: &[String],
        given: &[(String, String)],
        env_files: &[String],
    ) -> Result<(), String> {
        let mut env_file = Vec::new();
        for f in env_files {
            env_file.extend(hoppin_engine::runner::read_env_file(Path::new(f))?);
        }
        let mut defs = Vec::new();
        for f in files {
            let p = Path::new(f);
            if p.is_dir() {
                crate::test_cmd::collect(p, &mut defs)?;
            } else {
                defs.push(p.to_path_buf());
            }
        }
        for d in &defs {
            let refs = crate::mcp_refs::walk(d, given, &env_file);
            if let Some(s) = refs.shell.first() {
                return Err(format!(
                    "{s} runs a shell command; Hoppin's MCP server does not run shell \
                     actions (run this workflow from the command line)"
                ));
            }
            if self.config.roots.is_empty() {
                continue;
            }
            if let Some(u) = refs.unresolved.first() {
                return Err(format!(
                    "{u}: the path cannot be checked against --root; give the value \
                     with `params` or run it from the command line"
                ));
            }
            for p in &refs.paths {
                self.inside_roots(p)
                    .map_err(|e| format!("{} refers to {e}", d.display()))?;
            }
        }
        Ok(())
    }

    /// `hop import` of a workflow or unit test also imports the files it
    /// runs, each next to its Hop file: all of them must be inside --root.
    fn check_hop_import(
        &self,
        file: &Path,
        out: Option<&Path>,
        env: &[PathBuf],
    ) -> Result<(), String> {
        use hoppin_hop::{import_test, import_wf, model};
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        let top_out = out
            .map(Path::to_path_buf)
            .unwrap_or_else(|| crate::hop_cmd::default_output(file));
        if out.is_none() && std::fs::symlink_metadata(&top_out).is_ok() {
            return Err(format!(
                "{} exists; Hoppin's MCP server keeps existing definitions: give `output` \
                 for a new file",
                top_out.display()
            ));
        }
        let is_test = import_test::is_unit_test(file);
        let mut queue = vec![(file.to_path_buf(), top_out)];
        let mut done: Vec<PathBuf> = Vec::new();
        while let Some((src, dst)) = queue.pop() {
            if done.contains(&src) || done.len() > 1000 {
                continue;
            }
            done.push(src.clone());
            let runs = if src.extension().is_some_and(|e| e == "json") {
                if !is_test && src == file {
                    Vec::new()
                } else {
                    import_test::import_test(&src)
                        .map(|i| i.runs)
                        .unwrap_or_default()
                }
            } else {
                match model::HopFile::read(&src).map(|f| f.kind) {
                    Ok(model::Kind::Workflow) => import_wf::import_workflow(&src, env)
                        .map(|i| i.runs)
                        .unwrap_or_default(),
                    _ => Vec::new(),
                }
            };
            for r in runs {
                let d = crate::hop_cmd::default_output(&r);
                queue.push((r, d));
            }
            pairs.push((src, dst));
        }
        for (src, dst) in &pairs {
            if src.as_path() == file && out.is_some() {
                // -o was checked as a new file already.
            } else if std::fs::symlink_metadata(dst).is_ok() && !dst.exists() {
                return Err(format!(
                    "{}: a link to a missing file; Hoppin's MCP server does not write through it",
                    dst.display()
                ));
            }
            if self.config.roots.is_empty() {
                continue;
            }
            self.inside_roots(src)
                .map_err(|e| format!("{} imports {e}", file.display()))?;
            self.inside_roots(dst)
                .map_err(|e| format!("{} would write {e}", file.display()))?;
        }
        Ok(())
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
    Text,
    Object,
    Files,
    InputFile,
    OutputFile,
    Flag(&'static str),
    ListFlag(&'static str),
    /// A file read through an option (`--env-file FILE`); a list repeats it.
    InputFlag(&'static str),
    /// A new file written through an option (`-o FILE`).
    OutputFlag(&'static str),
    /// `--param NAME=VALUE` for each entry of an object (or `NAME=VALUE` list).
    Params,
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
    /// Files named inside the files the tool is given, checked too.
    deep: Deep,
}

/// What the files a tool is given refer to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Deep {
    None,
    /// Pipeline, workflow or test definitions: the files they read and
    /// write, and the definitions they run.
    Definitions,
    /// An Apache Hop file: the files `hop import` writes, and the
    /// pipelines and workflows it imports with it.
    HopImport,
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
    o("--range", Val::Text),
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
    o("--range", Val::Text),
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
    o("--range", Val::Text),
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

const DEFINITION: Param = p(
    "definition",
    Kind::InputFile,
    true,
    "Pipeline or workflow definition (.hoppin.toml / .toml).",
);
const RUN_PARAMS: Param = p(
    "params",
    Kind::Params,
    false,
    "Parameter values, e.g. {\"YM\": \"202611\"} (as --param NAME=VALUE).",
);
const ENV_FILE: Param = p(
    "env_file",
    Kind::InputFlag("--env-file"),
    false,
    "A file of NAME=VALUE lines for the parameters (as --env-file).",
);
const HOP_ENV: Param = p(
    "env",
    Kind::InputFlag("--env"),
    false,
    "Apache Hop environment files (JSON with \"variables\").",
);
const RUN_OPTS: &[Opt] = &[o("--full", Val::None)];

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
        deep: Deep::None,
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
            --fail-on-invalid, --sheet, --header-row, --header-rows, --data-start, --range, --merged, \
            --skip-hidden, --xls-codepage, --max-cells, --max-memory, --password-env VAR.",
        command: &["inspect"],
        fixed: &["--json"],
        params: &[FILES, p("options", Kind::Options, false, OPTIONS_DOC)],
        options: INSPECT_OPTS,
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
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
        deep: Deep::None,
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
        deep: Deep::None,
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
        deep: Deep::None,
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
        deep: Deep::None,
    },
    Tool {
        name: "pipeline_check",
        title: "Check a pipeline or workflow (dry run)",
        description: "Dry run of `hoppin run --check`: reads a pipeline definition, opens its \
            inputs and checks every step's columns, then lists the columns after each step. \
            For a workflow, checks that the pipelines and workflows it runs read correctly. \
            Nothing is written or run. The files the definition names (and the definitions \
            it runs) must be inside --root too; workflows with `shell` actions are refused.",
        command: &["run", "--check"],
        fixed: &[],
        params: &[DEFINITION, RUN_PARAMS, ENV_FILE],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::Definitions,
    },
    Tool {
        name: "pipeline_preview",
        title: "Preview a local pipeline step",
        description: "Show up to 100 sample rows per route, column types and counts for a step \
            in a pipeline using local files or inline rows. Runs only the needed steps and \
            leaves pipeline destinations untouched. Uses explicit params and definition defaults.",
        command: &[],
        fixed: &[],
        params: &[
            DEFINITION,
            p("step", Kind::Text, true, "Exact name of the pipeline step."),
            RUN_PARAMS,
        ],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "hop_analyze",
        title: "Analyze an Apache Hop project",
        description: "Runs `hoppin hop analyze --json` on an Apache Hop project folder or a \
            .hpl / .hwf file: transform and action types with Hoppin's support (Ready, \
            Partial, Planned, Unsupported), how many files each roadmap phase covers, and \
            settings to check (undefined variables, missing connections, pipelines that are \
            run but do not exist). Reads only.",
        command: &["hop", "analyze", "--json"],
        fixed: &[],
        params: &[
            p(
                "path",
                Kind::InputFile,
                true,
                "Hop project folder, .hpl or .hwf file.",
            ),
            HOP_ENV,
        ],
        options: &[],
        one_of: None,
        read_only: true,
        execute: false,
        deep: Deep::None,
    },
    Tool {
        name: "hop_import",
        title: "Import an Apache Hop pipeline or workflow",
        description: "Runs `hoppin hop import`: converts a .hpl pipeline, a .hwf workflow (with \
            every pipeline and workflow it runs) or a Hop unit test (metadata/unit-test/*.json) \
            to Hoppin definitions, written next to each Hop file as <name>.hoppin.toml \
            (<name>.test.toml for a test), or to `output`. Only writes new files: existing \
            definitions are kept, never replaced. Settings that are not carried over are \
            listed. Then check the result with pipeline_check.",
        command: &["hop", "import"],
        fixed: &[],
        params: &[
            p(
                "file",
                Kind::InputFile,
                true,
                ".hpl, .hwf or unit test .json file.",
            ),
            p(
                "output",
                Kind::OutputFlag("-o"),
                false,
                "New file for the top definition (default: next to the Hop file).",
            ),
            HOP_ENV,
        ],
        options: &[],
        one_of: None,
        read_only: false,
        execute: false,
        deep: Deep::HopImport,
    },
    Tool {
        name: "run_execute",
        title: "Run a pipeline or workflow",
        description: "CHANGES DATA. Runs `hoppin run --json`: a pipeline writes its outputs \
            (files, database tables; all-or-nothing) and a workflow runs its actions (which \
            may copy, move or delete files and run SQL). Show the user pipeline_check first \
            and run this only when the user asks. The files the definition names must be \
            inside --root; `shell` actions are refused. Options: --full (incremental inputs \
            read every row).",
        command: &["run", "--json"],
        fixed: &[],
        params: &[
            DEFINITION,
            RUN_PARAMS,
            ENV_FILE,
            p("options", Kind::Options, false, OPTIONS_DOC),
        ],
        options: RUN_OPTS,
        one_of: None,
        read_only: false,
        execute: true,
        deep: Deep::Definitions,
    },
    Tool {
        name: "test_execute",
        title: "Run pipeline tests",
        description: "CHANGES DATA. Runs `hoppin test --json` on test files (*.test.toml) or \
            folders of them: each test runs its pipeline (its outputs are written) and \
            compares the rows of the expected steps with CSV files. Run it only when the \
            user asks. The files the tests and pipelines name must be inside --root.",
        command: &["test", "--json"],
        fixed: &[],
        params: &[
            p(
                "tests",
                Kind::Files,
                true,
                "Test files (*.test.toml) or folders of them.",
            ),
            RUN_PARAMS,
            ENV_FILE,
        ],
        options: &[],
        one_of: None,
        read_only: false,
        execute: true,
        deep: Deep::Definitions,
    },
    native(
        "pipeline_steps",
        "List definition steps and actions",
        "List pipeline and workflow step types, roles and accepted settings.",
        &[],
        true,
        false,
    ),
    native(
        "pipeline_validate",
        "Validate an unsaved definition",
        "Check inline TOML or an editor pipeline object and return the canonical TOML and diagnostics. To check an actual local pipeline step, also give step and optionally base_dir and params. Does not save or change the pipeline's destinations.",
        &[
            p(
                "source",
                Kind::Text,
                false,
                "Unsaved pipeline or workflow TOML.",
            ),
            p(
                "pipeline",
                Kind::Object,
                false,
                "Editor model with kind, name, steps, and hops. Each step has name, type and fields (key and inline TOML value).",
            ),
            p(
                "step",
                Kind::Text,
                false,
                "Exact local pipeline step to check with data.",
            ),
            p(
                "base_dir",
                Kind::Text,
                false,
                "Base directory for the step's input paths.",
            ),
            RUN_PARAMS,
        ],
        true,
        false,
    ),
    native(
        "load_prepare",
        "Prepare a database load for operator review",
        "Save a dry-run plan for terminal approval. Use the same arguments as db_load_plan (database) or replace_plan (snowflake).",
        &[
            p("kind", Kind::Text, true, "database or snowflake."),
            p(
                "arguments",
                Kind::Object,
                true,
                "Arguments for the corresponding dry-run tool.",
            ),
        ],
        false,
        false,
    ),
    native(
        "load_execute",
        "Start an approved load",
        "Start the exact saved plan approved in the operator's terminal. Returns a run ID. An approval is consumed once.",
        &[p(
            "plan_id",
            Kind::Text,
            true,
            "The approved plan ID from load_prepare.",
        )],
        false,
        true,
    ),
    native(
        "load_run_status",
        "Read the status of a reviewed load",
        "Fetch the phase, outcome, failure and available row counts for one run.",
        &[p("run_id", Kind::Text, true, "Run ID from load_execute.")],
        true,
        false,
    ),
    native(
        "load_run_history",
        "List recent reviewed loads",
        "Read the 20 most recent reviewed loads, including running and failed loads.",
        &[],
        true,
        false,
    ),
];

const fn native(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    params: &'static [Param],
    read_only: bool,
    execute: bool,
) -> Tool {
    Tool {
        name,
        title,
        description,
        params,
        read_only,
        execute,
        command: &[],
        fixed: &[],
        options: &[],
        one_of: None,
        deep: Deep::None,
    }
}

impl Tool {
    fn check_arguments(&self, args: &Value) -> Result<(), String> {
        for key in args.as_object().into_iter().flatten().map(|(k, _)| k) {
            if !self.params.iter().any(|p| p.name == key) {
                return Err(format!("unknown argument `{key}`"));
            }
        }
        Ok(())
    }

    fn describe(&self) -> Value {
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let schema = match p.kind {
                Kind::Files | Kind::ListFlag(_) | Kind::Options | Kind::InputFlag("--env") => {
                    json!({
                        "type": "array", "items": {"type": "string"}, "description": p.description
                    })
                }
                Kind::Object => json!({"type":"object","description":p.description}),
                Kind::Params => json!({
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": p.description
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
                reviews: None,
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
                "db_load_plan",
                "pipeline_check",
                "pipeline_preview",
                "hop_analyze",
                "hop_import",
                "pipeline_steps",
                "pipeline_validate"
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
        assert!(!names.contains(&"load_execute".to_string()));
        assert!(names.contains(&"run_execute".to_string()));
        assert!(names.contains(&"test_execute".to_string()));
        let s = server(vec![], false);
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"run_execute","arguments":{"definition":"p.toml"}}}))
            .unwrap();
        assert_eq!(r["error"]["code"], -32602);
        let mut s = server(vec![], true);
        s.config.reviews = Some(PathBuf::from("reviews"));
        let tools = s.tools();
        let t = tools.iter().find(|t| t["name"] == "load_execute").unwrap();
        assert_eq!(t["annotations"]["destructiveHint"], true);
        assert!(
            tools
                .iter()
                .all(|t| t["name"] != "run_execute" && t["name"] != "test_execute")
        );
        s.config.allow_execute = false;
        assert!(s.tools().iter().all(|t| t["name"] != "load_execute"));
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

    const PIPELINE: &str = "name = \"p\"
[parameters]
YM = \"202611\"
[[steps]]
name = \"in\"
type = \"csv-input\"
file = \"sales_${YM}.csv\"
[[steps]]
name = \"out\"
type = \"csv-output\"
file = \"${OUT:-out}/sales.csv\"
[[hops]]
from = \"in\"
to = \"out\"
";

    #[test]
    fn run_and_test_commands() {
        let root = tmpdir("run");
        let other = tmpdir("run-other");
        std::fs::write(root.join("p.hoppin.toml"), PIPELINE).unwrap();
        std::fs::write(root.join("vars.env"), "YM=202612\n").unwrap();
        let s = server(vec![root.clone()], true);
        let def = root.join("p.hoppin.toml").to_string_lossy().into_owned();
        let env = root.join("vars.env").to_string_lossy().into_owned();
        let args = json!({"definition": "p.hoppin.toml", "params": {"YM": "202611"},
            "env_file": "vars.env"});
        let argv = s.command_line(tool("pipeline_check"), &args).unwrap();
        assert_eq!(
            argv,
            [
                "run",
                "--check",
                "--param",
                "YM=202611",
                "--env-file",
                env.as_str(),
                def.as_str()
            ]
        );
        let args = json!({"definition": "p.hoppin.toml", "params": ["YM=202611"],
            "options": ["--full"]});
        let argv = s.command_line(tool("run_execute"), &args).unwrap();
        assert_eq!(
            argv,
            [
                "run",
                "--json",
                "--param",
                "YM=202611",
                "--full",
                def.as_str()
            ]
        );
        // Parameter names cannot smuggle options.
        for bad in [
            json!({"--execute": "1"}),
            json!(["=x"]),
            json!({"A B": "1"}),
        ] {
            let args = json!({"definition": "p.hoppin.toml", "params": bad});
            assert!(s.command_line(tool("run_execute"), &args).is_err(), "{bad}");
        }
        // A value that sends an output outside the root.
        let out = other.to_string_lossy().into_owned();
        let args = json!({"definition": "p.hoppin.toml", "params": {"OUT": out}});
        let e = s.command_line(tool("pipeline_check"), &args).unwrap_err();
        assert!(e.contains("outside the allowed folders"), "{e}");
        // A path only known at run time cannot be checked.
        std::fs::write(
            root.join("q.hoppin.toml"),
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"${HOPPIN_MCP_TEST_NOPE}\"\n",
        )
        .unwrap();
        let e = s
            .command_line(tool("run_execute"), &json!({"definition": "q.hoppin.toml"}))
            .unwrap_err();
        assert!(e.contains("cannot be checked"), "{e}");
        // Workflows with shell actions are refused, with or without --root.
        std::fs::write(
            root.join("wf.toml"),
            "[[actions]]\nname = \"sh\"\ntype = \"shell\"\ncommand = \"echo hi\"\n",
        )
        .unwrap();
        let e = s
            .command_line(tool("run_execute"), &json!({"definition": "wf.toml"}))
            .unwrap_err();
        assert!(e.contains("shell"), "{e}");
        let open = server(vec![], true);
        let wf = root.join("wf.toml").to_string_lossy().into_owned();
        assert!(
            open.command_line(tool("pipeline_check"), &json!({"definition": wf}))
                .is_err()
        );
        // Tests: a folder of *.test.toml files.
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(
            root.join("tests/p.test.toml"),
            format!(
                "pipeline = \"../p.hoppin.toml\"\n[[expect]]\nstep = \"in\"\nfile = \"{}/x.csv\"\n",
                // `/` also on Windows: `\` starts an escape in a TOML string.
                other.display().to_string().replace('\\', "/")
            ),
        )
        .unwrap();
        let e = s
            .command_line(tool("test_execute"), &json!({"tests": ["tests"]}))
            .unwrap_err();
        assert!(e.contains("outside the allowed folders"), "{e}");
        std::fs::write(
            root.join("tests/p.test.toml"),
            "pipeline = \"../p.hoppin.toml\"\n[[expect]]\nstep = \"in\"\nfile = \"x.csv\"\n",
        )
        .unwrap();
        let argv = s
            .command_line(tool("test_execute"), &json!({"tests": ["tests"]}))
            .unwrap();
        assert_eq!(argv[..2], ["test", "--json"]);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn hop_commands() {
        let root = tmpdir("hop");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert");
        for f in ["月次処理.hwf", "売上変換.hpl"] {
            std::fs::copy(fixtures.join(f), root.join(f)).unwrap();
        }
        let s = server(vec![root.clone()], false);
        let argv = s
            .command_line(
                tool("hop_analyze"),
                &json!({"path": ".", "env": ["dev.json"]}),
            )
            .unwrap();
        assert_eq!(
            argv[..5],
            [
                "hop",
                "analyze",
                "--json",
                "--env",
                &root.join("dev.json").to_string_lossy()
            ]
        );
        let argv = s
            .command_line(tool("hop_import"), &json!({"file": "月次処理.hwf"}))
            .unwrap();
        assert_eq!(
            argv,
            [
                "hop",
                "import",
                &root.join("月次処理.hwf").to_string_lossy()
            ]
        );
        let args = json!({"file": "月次処理.hwf", "output": "月次処理.hwf"});
        assert!(s.command_line(tool("hop_import"), &args).is_err());
        assert!(
            s.command_line(tool("hop_import"), &json!({"file": "x.hwf", "force": true}))
                .is_err()
        );
        #[cfg(unix)]
        {
            // The workflow runs a pipeline that is really outside the root.
            let other = tmpdir("hop-other");
            std::fs::rename(root.join("売上変換.hpl"), other.join("売上変換.hpl")).unwrap();
            std::os::unix::fs::symlink(other.join("売上変換.hpl"), root.join("売上変換.hpl"))
                .unwrap();
            let e = s
                .command_line(tool("hop_import"), &json!({"file": "月次処理.hwf"}))
                .unwrap_err();
            assert!(e.contains("outside the allowed folders"), "{e}");
            let _ = std::fs::remove_dir_all(&other);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clip_long_output() {
        let s = "あ".repeat(MAX_OUTPUT);
        let c = clip(&s);
        assert!(c.len() < s.len());
        assert!(c.ends_with("bytes)"));
    }
}
