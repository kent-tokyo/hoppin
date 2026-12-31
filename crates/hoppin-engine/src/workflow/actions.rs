//! What each kind of action does.

use super::files::*;
use super::run::*;
use super::*;

impl Ctx<'_> {
    pub(super) fn act(&mut self, k: &ActionKind) -> Result<String, String> {
        match k {
            ActionKind::Pipeline {
                file,
                params,
                wait,
                fail_on_rejected,
                output_count_variable,
                fallback_check,
            } => self.pipeline_action(
                file,
                params,
                wait,
                fail_on_rejected,
                output_count_variable,
                fallback_check,
                &[],
            ),
            ActionKind::PipelineEachRow {
                file,
                params,
                row_params,
            } => self.each_row_action(file, params, row_params),
            ActionKind::Workflow { file, params, wait } => {
                self.workflow_action(file, params, wait, &[])
            }
            ActionKind::Sql {
                url,
                sql,
                file,
                variables,
            } => self.sql_action(url, sql, file, variables),
            ActionKind::SnowflakeReplaceStaged {
                file,
                manifest_sha256,
                connection,
                ..
            } => self.snowflake_replace_staged_action(file, manifest_sha256, connection),
            ActionKind::SnowflakeWarehouse {
                warehouse,
                operation,
                size,
                connection,
            } => self.snowflake_warehouse_action(warehouse, operation, size, connection),
            ActionKind::PublishS3 {
                file,
                to,
                result_variable,
            } => self.publish_s3_action(file, to, result_variable),
            ActionKind::FileExists {
                file,
                nonempty,
                allow_missing,
            } => self.file_exists_action(file, nonempty, allow_missing),
            ActionKind::FileFresh {
                file,
                max_age,
                allow_missing,
            } => self.file_fresh_action(file, max_age, *allow_missing),
            ActionKind::FolderEmpty {
                folder,
                regex,
                subfolders,
            } => self.folder_empty_action(folder, regex, subfolders),
            ActionKind::FileMetrics {
                source,
                regex,
                subfolders,
                size,
                scale,
                is,
                value,
            } => self.file_metrics_action(source, regex, subfolders, size, scale, is, value),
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
            ActionKind::Mail(spec) => {
                let mut spec = spec.clone();
                for (_, value) in spec.texts() {
                    if let Some(value) = value {
                        *value = self.sub(value)?;
                    }
                }
                let now = chrono::Local::now()
                    .format("%Y/%m/%d %H:%M:%S%.3f")
                    .to_string();
                super::mail::send(&spec, &now)
            }
            ActionKind::Wait { seconds } => self.wait_action(seconds),
            ActionKind::Success | ActionKind::Join => Ok(String::new()),
            ActionKind::Fail { message } => Err(match message {
                Some(m) => self.sub(m)?,
                None => "the workflow was ended as failed".into(),
            }),
            ActionKind::DeleteFolder { folder } => self.delete_folder_action(folder),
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
            } => self.create_file_action(file, fail_if_exists),
            ActionKind::EndRepeat => {
                self.end_repeat = true;
                Ok(String::new())
            }
            ActionKind::Repeat(r) => self.repeat_action(r),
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
            ActionKind::CheckSite(c) => self.check_site_action(c),
            ActionKind::WriteFile { file, text, append } => {
                self.write_file_action(file, text, append)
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
            } => self.check_action(value, is, to, numbers),
            ActionKind::RowCount {
                url,
                table,
                query,
                is,
                to,
            } => self.row_count_action(url, table, query, is, to),
            ActionKind::RunTests { files } => self.run_tests_action(files),
            ActionKind::CheckDb { urls } => self.check_db_action(urls),
            ActionKind::CheckSystem(check) => self.check_system_action(check),
            ActionKind::CheckTable(check) => self.check_table_action(check),
            ActionKind::Shell {
                command,
                program,
                arguments,
                folder,
                timeout,
                encoding,
            } => self.shell_action(command, program, arguments, folder, timeout, *encoding),
        }
    }

    fn each_row_action(
        &mut self,
        file: &str,
        params: &[(String, String)],
        row_params: &[(String, String)],
    ) -> Result<String, String> {
        let (columns, rows) = self.rows.clone().unwrap_or_default();
        let mut handed: Option<crate::flow::ResultRows> = None;
        let mut total = PipelineCounts::default();
        // The file may be a workflow, which hands no rows of its own on.
        let child_workflow = std::fs::read_to_string(self.path(file)?)
            .is_ok_and(|src| crate::workflow::is_workflow(&src));
        for (n, row) in rows.iter().enumerate() {
            if self
                .opts
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
            {
                return Err("cancelled".into());
            }
            let mut values = Vec::new();
            for (param, column) in row_params {
                let value = columns
                    .iter()
                    .position(|c| c == column)
                    .and_then(|i| row.get(i))
                    .ok_or_else(|| format!("the result rows have no column `{column}`"))?;
                values.push((param.clone(), value.clone()));
            }
            self.rows = Some((columns.clone(), vec![row.clone()]));
            if child_workflow {
                self.workflow_action(file, params, &ChildWait::UntilFinished, &values)
            } else {
                self.pipeline_action(
                    file,
                    params,
                    &ChildWait::UntilFinished,
                    &false,
                    &None,
                    &None,
                    &values,
                )
            }
            .map_err(|e| format!("row {}: {e}", n + 1))?;
            if let Some((c, r)) = self.rows.take() {
                handed.get_or_insert_with(|| (c, Vec::new())).1.extend(r);
            }
            if let Some(counts) = self.counts.take() {
                total.read += counts.read;
                total.output_rows += counts.output_rows;
                total.excluded += counts.excluded;
                total.rejected += counts.rejected;
            }
        }
        // After workflows, the rows stay the ones that were run over.
        self.rows = if child_workflow {
            Some((columns, rows.clone()))
        } else {
            handed
        };
        self.counts = Some(total);
        Ok(format!(
            "ran {} times, once for each result row",
            rows.len()
        ))
    }

    #[allow(clippy::too_many_arguments)] // the settings of one action
    fn pipeline_action(
        &mut self,
        file: &str,
        params: &[(String, String)],
        wait: &ChildWait,
        fail_on_rejected: &bool,
        output_count_variable: &Option<String>,
        fallback_check: &Option<String>,
        // Parameter values that are data: no `${NAME}` is filled in.
        values: &[(String, String)],
    ) -> Result<String, String> {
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
        for (name, value) in values {
            opts.params.retain(|(k, _)| k != name);
            opts.params.push((name.clone(), value.clone()));
        }
        let progress = std::sync::Arc::new(runner::Progress::new());
        opts.progress = Some(progress.clone());
        let wait = self.child_wait(wait)?;
        let parent_cancel = opts.cancel.clone();
        let child_cancel = matches!(wait, Some(Some(_)))
            .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        if let Some(token) = &child_cancel {
            opts.cancel = Some(token.clone());
        }
        let Some((def, result)) = child_task(wait, child_cancel, parent_cancel, move || {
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

    fn workflow_action(
        &mut self,
        file: &str,
        params: &[(String, String)],
        wait: &ChildWait,
        // Parameter values that are data: no `${NAME}` is filled in.
        values: &[(String, String)],
    ) -> Result<String, String> {
        if self.depth + 1 >= MAX_DEPTH {
            return Err(format!(
                "workflows nested more than {MAX_DEPTH} deep; does a workflow run itself?"
            ));
        }
        let path = self.path(file)?;
        let def = read(&path)?;
        let mut opts = self.child_opts(&path, params, &def.parameters)?;
        for (name, value) in values {
            opts.params.retain(|(k, _)| k != name);
            opts.params.push((name.clone(), value.clone()));
        }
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

    fn sql_action(
        &mut self,
        url: &str,
        sql: &str,
        file: &Option<String>,
        variables: &Option<Vec<String>>,
    ) -> Result<String, String> {
        let sql = match file {
            Some(f) => {
                let p = self.path(f)?;
                std::fs::read_to_string(&p)
                    .map_err(|e| format!("cannot read {}: {e}", p.display()))?
            }
            None => sql.to_string(),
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
        if crate::neo4j::is_url(&url) {
            let n = crate::neo4j::run_script(&url, &sql)?;
            return Ok(format!("{n} Cypher statements ran"));
        }
        std::thread::spawn(move || -> Result<(), String> {
            crate::db_step::runtime()?.block_on(async move {
                if hoppin_snowflake::is_url(&url) {
                    use hoppin_snowflake::Executor;
                    let config = hoppin_snowflake::SnowflakeConfig::from_url(&url)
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

    fn snowflake_replace_staged_action(
        &mut self,
        file: &str,
        manifest_sha256: &Option<String>,
        connection: &Option<String>,
    ) -> Result<String, String> {
        let path = self.path(file)?;
        let source = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if let Some(hash) = manifest_sha256 {
            use sha2::Digest;
            let expected = definition::parse_sha256(hash)?;
            if sha2::Sha256::digest(source.as_bytes()).as_slice() != expected {
                return Err(
                    "staged replacement manifest fingerprint changed; review and import again"
                        .into(),
                );
            }
        }
        let mut manifest: snowflake_staged_replace::Manifest =
            toml::from_str(&source).map_err(|e| format!("{}: {e}", path.display()))?;
        manifest.resolve(|value| self.sub(value))?;
        let connection = self.connection(connection)?;
        std::thread::spawn(move || {
            crate::db_step::runtime()?.block_on(manifest.execute(connection.as_deref()))
        })
        .join()
        .map_err(|_| "the Snowflake side crashed".to_string())?
    }

    /// The `connection` key with its variables expanded.
    fn connection(&mut self, connection: &Option<String>) -> Result<Option<String>, String> {
        connection.as_deref().map(|c| self.sub(c)).transpose()
    }

    fn snowflake_warehouse_action(
        &mut self,
        warehouse: &str,
        operation: &str,
        size: &Option<String>,
        connection: &Option<String>,
    ) -> Result<String, String> {
        let connection = self.connection(connection)?;
        let warehouse = self.sub(warehouse)?;
        let size = size.as_deref().map(|s| self.sub(s)).transpose()?;
        let (sql, status) = snowflake_warehouse_sql(&warehouse, operation, size.as_deref())?;
        let operation = operation.to_string();
        std::thread::spawn(move || -> Result<String, String> {
            use hoppin_snowflake::Executor;
            crate::db_step::runtime()?.block_on(async move {
                let config =
                    hoppin_snowflake::SnowflakeConfig::from_connection(connection.as_deref())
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
                        format!("warehouse {warehouse:?} not found or not visible to this role")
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

    fn publish_s3_action(
        &mut self,
        file: &str,
        to: &str,
        result_variable: &Option<String>,
    ) -> Result<String, String> {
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

    fn file_exists_action(
        &mut self,
        file: &str,
        nonempty: &bool,
        allow_missing: &bool,
    ) -> Result<String, String> {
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

    fn file_fresh_action(
        &mut self,
        file: &str,
        max_age: &str,
        allow_missing: bool,
    ) -> Result<String, String> {
        let file = self.sub(file)?;
        if file.contains("://") {
            return Err("file-fresh supports local files only".into());
        }
        let limit = parse_age(&self.sub(max_age)?)?;
        let path = definition::resolve_path(&file, self.base);
        let Some((newest, changed)) = newest_file(&path)? else {
            return if allow_missing {
                self.missing = true;
                Ok(format!("{} did not arrive", path.display()))
            } else {
                Err(format!("{} does not exist", path.display()))
            };
        };
        // A time in the future (another machine's clock) counts as new.
        let age = std::time::SystemTime::now()
            .duration_since(changed)
            .unwrap_or_default();
        let said = format!(
            "{} was last changed {} ago",
            newest.display(),
            age_text(age)
        );
        if age < limit {
            Ok(said)
        } else {
            Err(format!("{said} (max-age {})", age_text(limit)))
        }
    }

    fn folder_empty_action(
        &mut self,
        folder: &str,
        regex: &Option<String>,
        subfolders: &bool,
    ) -> Result<String, String> {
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

    #[allow(clippy::too_many_arguments)]
    fn file_metrics_action(
        &mut self,
        source: &str,
        regex: &Option<String>,
        subfolders: &bool,
        size: &bool,
        scale: &u64,
        is: &Compare,
        value: &str,
    ) -> Result<String, String> {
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
        let target = rust_decimal::Decimal::try_from_i128_with_scale(mantissa, target.scale())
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

    pub(super) fn wait_action(&mut self, seconds: &u64) -> Result<String, String> {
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

    fn delete_folder_action(&mut self, folder: &str) -> Result<String, String> {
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
        std::fs::remove_dir_all(&p).map_err(|e| format!("cannot delete {}: {e}", p.display()))?;
        Ok(format!("{} deleted", p.display()))
    }

    fn create_file_action(&mut self, file: &str, fail_if_exists: &bool) -> Result<String, String> {
        let p = self.path(file)?;
        if p.exists() {
            return if *fail_if_exists {
                Err(format!("{} already exists", p.display()))
            } else {
                Ok(format!("{} already exists", p.display()))
            };
        }
        std::fs::File::create(&p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
        Ok(String::new())
    }

    fn check_site_action(&mut self, c: &CheckSite) -> Result<String, String> {
        let urls = c
            .urls
            .iter()
            .map(|u| self.sub(u))
            .collect::<Result<Vec<_>, _>>()?;
        let result = crate::site::check(
            &urls,
            &crate::site::Expect {
                status: c.status.clone(),
                cert_days: c.cert_days,
                timeout: Duration::from_secs(c.timeout.unwrap_or(30)),
            },
        );
        if let Some(name) = &c.result_variable {
            let (Ok(message) | Err(message)) = &result;
            match self.values.iter_mut().find(|(key, _)| key == name) {
                Some((_, value)) => *value = message.clone(),
                None => self.values.push((name.clone(), message.clone())),
            }
        }
        result
    }

    fn repeat_action(&mut self, r: &Repeat) -> Result<String, String> {
        let path = self.path(&r.file)?;
        let src = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let child = if crate::workflow::is_workflow(&src) {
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

    fn write_file_action(
        &mut self,
        file: &str,
        text: &str,
        append: &bool,
    ) -> Result<String, String> {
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

    fn check_action(
        &mut self,
        value: &str,
        is: &Compare,
        to: &Option<String>,
        numbers: &bool,
    ) -> Result<String, String> {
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

    fn row_count_action(
        &mut self,
        url: &str,
        table: &Option<String>,
        query: &Option<String>,
        is: &Compare,
        to: &i64,
    ) -> Result<String, String> {
        let url = self.sub(url)?;
        let table = table.as_deref().map(|t| self.sub(t)).transpose()?;
        let query = query.as_deref().map(|t| self.sub(t)).transpose()?;
        let n = std::thread::spawn(move || -> Result<i64, String> {
            if hoppin_snowflake::is_url(&url) {
                let found =
                    super::table::measure(&url, table.as_deref(), query.as_deref(), None, None)?;
                return i64::try_from(found.rows).map_err(|e| e.to_string());
            }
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

    fn run_tests_action(&mut self, files: &[String]) -> Result<String, String> {
        let mut failed = Vec::new();
        for f in files {
            let p = self.path(f)?;
            // The workflow's values reach the pipeline under test, as
            // Hop's variables do; the test's own parameters come first.
            let own = crate::unit_test::read(&p).map(|t| t.parameters);
            let own = own.unwrap_or_default();
            let values: Vec<(String, String)> = self
                .values
                .iter()
                .filter(|(k, _)| !own.iter().any(|(o, _)| o == k))
                .cloned()
                .collect();
            let r = crate::unit_test::run_file(&p, &values, &self.opts.env_file);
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

    fn check_db_action(&mut self, urls: &[String]) -> Result<String, String> {
        let urls = urls
            .iter()
            .map(|u| self.sub(u))
            .collect::<Result<Vec<_>, _>>()?;
        let n = urls.len();
        let (graphs, urls): (Vec<_>, Vec<_>) =
            urls.into_iter().partition(|u| crate::neo4j::is_url(u));
        for u in &graphs {
            crate::neo4j::run_script(u, "RETURN 1")?;
        }
        std::thread::spawn(move || -> Result<(), String> {
            crate::db_step::runtime()?.block_on(async move {
                for u in &urls {
                    if hoppin_snowflake::is_url(u) {
                        use hoppin_snowflake::Executor;
                        let config = hoppin_snowflake::SnowflakeConfig::from_url(u)
                            .map_err(|e| e.to_string())?;
                        let mut session = hoppin_snowflake::connect(&config)
                            .await
                            .map_err(|e| e.to_string())?;
                        session
                            .execute("SELECT 1")
                            .await
                            .map_err(|e| e.to_string())?;
                        continue;
                    }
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

    fn shell_action(
        &mut self,
        command: &str,
        program: &Option<String>,
        arguments: &[String],
        folder: &Option<String>,
        timeout: &Option<String>,
        encoding: Option<hoppin_encoding::TextEncoding>,
    ) -> Result<String, String> {
        let timeout = match timeout {
            Some(t) => Some(parse::shell_timeout(&self.sub(t)?)?),
            None => None,
        };
        let dir = match folder {
            Some(f) => self.path(f)?,
            None => self.base.to_path_buf(),
        };
        let (program, args) = if let Some(program) = program {
            let program = self.sub(program)?;
            let program_path = Path::new(&program);
            let executable = if program_path.is_relative() && program_path.components().count() > 1
            {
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
            .unwrap_or_else(|_| command.to_string());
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
        cmd.current_dir(&dir);
        let out = shell::run(cmd, timeout, self.opts.cancel.as_deref())?;
        // The last lines say what went wrong.
        let last_lines = |b: &[u8]| {
            let text = shell::text(b, encoding);
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(20)..].join("\n")
        };
        let with = |message: String, lines: String| {
            if lines.is_empty() {
                message
            } else {
                format!("{message}: {lines}")
            }
        };
        match out.end {
            shell::End::Exited(status) if status.success() => {
                Ok(shell::text(&out.stdout, encoding))
            }
            shell::End::Exited(status) => {
                let code = status
                    .code()
                    .map(|c| format!("exit code {c}"))
                    .unwrap_or_else(|| "stopped by a signal".into());
                Err(with(
                    format!("the command failed ({code})"),
                    last_lines(&out.stderr),
                ))
            }
            shell::End::Cancelled => Err("the command was stopped: the run was cancelled".into()),
            shell::End::TimedOut => {
                // Where it got to; a prompt it waited at is on standard output.
                let mut lines = last_lines(&out.stderr);
                if lines.is_empty() {
                    lines = last_lines(&out.stdout);
                }
                Err(with(
                    format!(
                        "the command was stopped: it did not finish within {} seconds (`timeout`)",
                        timeout.unwrap_or_default().as_secs()
                    ),
                    lines,
                ))
            }
        }
    }
}
