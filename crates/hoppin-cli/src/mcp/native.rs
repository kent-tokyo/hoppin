//! The tools that answer inside this process: validating, previewing and
//! checking definitions.

use super::*;

impl Server {
    pub(super) fn native_tool(&self, tool: &Tool, args: &Value) -> Result<(Value, bool), String> {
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

    pub(super) fn pipeline_validate(&self, args: &Value) -> Result<(Value, bool), String> {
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

    pub(super) fn pipeline_preview(&self, tool: &Tool, args: &Value) -> Result<Value, String> {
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
    pub(super) fn check_definitions(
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
                    "{s} runs a program; Hoppin's MCP server does not run shell \
                     actions or external programs (run this file from the command line)"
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
    pub(super) fn check_hop_import(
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
}
