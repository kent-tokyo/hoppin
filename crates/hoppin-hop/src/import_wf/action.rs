//! What each Hop action becomes.

use super::*;

/// Where and as whom an SFTP action or transform connects.
pub(crate) struct SftpServer {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: Option<String>,
}

/// The server of `s`, from its named connection or its own settings.
pub(crate) fn sftp_server(
    s: &Step,
    notes: &mut Vec<String>,
    db: &DbCtx,
) -> Result<SftpServer, String> {
    let e = &s.element;
    let metadata = if let Some(name) = e.text_of("connection") {
        let name_path = std::path::Path::new(name);
        if name_path.components().count() != 1
            || name == "."
            || name == ".."
            || name.contains(['/', '\\'])
        {
            return Err("invalid SFTP connection name".into());
        }
        let path = db
            .project
            .metadata_folder
            .join("sftp-connection")
            .join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path)
            .map_err(|_| format!("SFTP connection `{name}` was not found"))?;
        Some(
            serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|_| format!("SFTP connection `{name}` is not valid JSON"))?,
        )
    } else {
        None
    };
    let get = |legacy: &str, key: &str| -> Option<String> {
        match &metadata {
            Some(m) => m
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_string),
            None => e.text_of(legacy).map(str::to_string),
        }
    };
    if metadata
        .as_ref()
        .is_some_and(|m| m.get("userDirIsRoot").and_then(|v| v.as_bool()) == Some(true))
    {
        return Err("SFTP connection userDirIsRoot is not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        m.get("fileNameEncoding")
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("UTF-8"))
    }) {
        return Err("SFTP filename encodings other than UTF-8 are not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        [
            "connectionTimeout",
            "sessionTimeout",
            "preferredAuthentications",
        ]
        .iter()
        .any(|key| {
            m.get(key)
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.is_empty())
        })
    }) {
        notes.push(format!(
            "{}: connection-specific SFTP timeouts and authentication preferences are not applied",
            s.name
        ));
    }
    if metadata
        .as_ref()
        .is_some_and(|m| m.get("useKeyFile").and_then(|v| v.as_bool()) == Some(true))
    {
        return Err(
            "SFTP per-connection key files are not supported yet; use HOPPIN_SFTP_KEY".into(),
        );
    }
    for (legacy, key) in [
        ("proxyHost", "proxyHost"),
        ("proxyCommand", "proxyCommand"),
        ("keyExchangeAlgorithm", "keyExchangeAlgorithm"),
    ] {
        if get(legacy, key).is_some() {
            return Err(format!("SFTP setting {legacy} is not supported yet"));
        }
    }
    if get("proxyType", "proxyType")
        .is_some_and(|v| !matches!(v.to_ascii_lowercase().as_str(), "none" | "no" | "direct"))
    {
        return Err("SFTP proxy is not supported yet".into());
    }
    if get("compression", "compression").is_some_and(|v| !v.eq_ignore_ascii_case("none")) {
        return Err("SFTP compression setting is not supported yet".into());
    }
    if metadata.as_ref().is_some_and(|m| {
        m.get("knownHostsFile")
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty())
    }) {
        notes.push(format!(
            "{}: set HOPPIN_SFTP_KNOWN_HOSTS to the connection's known-hosts file",
            s.name
        ));
    }
    notes.push(format!("{}: Hoppin requires a verified host key in known_hosts; configure HOPPIN_SFTP_KNOWN_HOSTS when needed", s.name));
    let password = match get("password", "password") {
        None => None,
        Some(p) if p == "Encrypted" || p.trim() == "Encrypted" => None,
        Some(p)
            if p.strip_prefix("${")
                .and_then(|v| v.strip_suffix('}'))
                .is_some_and(|v| {
                    !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                }) =>
        {
            Some(p)
        }
        Some(_) => {
            notes.push(format!(
                "{}: the SFTP password is not copied; set HOPPIN_SFTP_PASSWORD or use a key",
                s.name
            ));
            None
        }
    };
    let host = get("servername", "serverName").ok_or("SFTP server is missing")?;
    let user = get("username", "username").ok_or("SFTP user is missing")?;
    let port = get("serverport", "serverPort").unwrap_or_else(|| "22".into());
    Ok(SftpServer {
        host,
        port,
        user,
        password,
    })
}

pub(super) fn sftp_action(
    s: &Step,
    notes: &mut Vec<String>,
    db: &DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    let put = s.type_id == "SFTPPUT";
    if [
        "copyprevious",
        "copypreviousfiles",
        "remove",
        "usekeyfilename",
    ]
    .iter()
    .any(|k| yes(e, k))
    {
        return Err(
            "SFTP previous-result, source removal, or per-action key files are not supported yet"
                .into(),
        );
    }
    if put
        && e.text_of("aftersftpput")
            .is_some_and(|v| !v.eq_ignore_ascii_case("nothing"))
    {
        return Err("moving or deleting files after SFTP is not supported yet".into());
    }
    let SftpServer {
        host,
        port,
        user,
        password,
    } = sftp_server(s, notes, db)?;
    notes.push(format!(
        "{}: only regular files are transferred; symbolic links and subfolders are skipped",
        s.name
    ));
    if yes(e, "isaddresult") || yes(e, "addFilenameResut") {
        notes.push(format!(
            "{}: transferred file names are not added to the workflow result",
            s.name
        ));
    }
    let spec = Box::new(SftpAction {
        host,
        port,
        user,
        password,
        remote: required(e, "sftpdirectory")?,
        local: required(
            e,
            if put {
                "localdirectory"
            } else {
                "targetdirectory"
            },
        )?,
        pattern: e.text_of("wildcard").unwrap_or(".*").to_string(),
        preserve_time: yes(e, "preserveTargetFileTimestamp"),
        create_target: yes(
            e,
            if put {
                "createRemoteFolder"
            } else {
                "createtargetfolder"
            },
        ),
        fail_if_empty: put && !yes(e, "successWhenNoFile"),
    });
    Ok(if put {
        ActionKind::SftpPut(spec)
    } else {
        ActionKind::SftpGet(spec)
    })
}

/// Without "pass all parameters", Hop gives a child its own default for
/// every parameter that is not listed, never the parent's value. The same
/// is said here by passing those defaults. Says so when the child cannot
/// be read.
fn pass_listed_only(
    name: &str,
    file: &str,
    listed: &[&str],
    params: &mut Vec<(String, String)>,
    notes: &mut Vec<String>,
    db: &DbCtx,
) {
    let child = db
        .project
        .resolve_path(file, db.folder)
        .and_then(|path| HopFile::read(&path).ok());
    let defaults: Option<Vec<(String, String)>> = child.and_then(|child| {
        child
            .parameters
            .into_iter()
            .filter(|p| !listed.contains(&p.name.as_str()))
            .map(|p| {
                let value = p.default.unwrap_or_default();
                // A default with variables would be filled in from the
                // parent's.
                (!value.contains("${")).then_some((p.name, value))
            })
            .collect()
    });
    match defaults {
        Some(defaults) => params.extend(defaults),
        None => notes.push(format!(
            "{name}: Hop passes only the listed parameters; Hoppin also passes the parameters the child declares"
        )),
    }
}

/// Whether the child `file`, or one it runs, names `name`. True when that
/// cannot be told.
fn child_names(db: &DbCtx, folder: &std::path::Path, file: &str, name: &str, depth: u8) -> bool {
    let Some(path) = db.project.resolve_path(file, folder) else {
        return true;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return true;
    };
    if depth > 6 || text.contains(name) {
        return true;
    }
    let folder = path.parent().unwrap_or(folder);
    text.split("<filename>")
        .skip(1)
        .filter_map(|t| t.split_once("</filename>"))
        .map(|(child, _)| child.trim())
        .filter(|child| child.ends_with(".hpl") || child.ends_with(".hwf"))
        .any(|child| child_names(db, folder, child, name, depth + 1))
}

/// Hop sets a parameter the child does not declare as a variable there;
/// Hoppin refuses it, so one the child never names is left out.
fn drop_unused(db: &DbCtx, file: &str, params: &mut Vec<(String, String)>) {
    params.retain(|(name, _)| child_names(db, db.folder, file, name, 0));
}

pub(super) fn action(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    let name = &s.name;
    Ok(vec![match s.type_id.as_str() {
        "PIPELINE" | "WORKFLOW" => pipeline_step(s, notes, db)?,
        "SQL" => sql_step(s, notes, db)?,
        "SFTP" | "SFTPPUT" => sftp_action(s, notes, db)?,
        "NEO4J_CYPHER_SCRIPT" | "NEO4J_INDEX" | "NEO4J_CONSTRAINT" => {
            neo4_j_cypher_script_step(s, notes, db)?
        }
        "NEO4J_CHECK_CONNECTIONS" => neo4_j_check_connections_step(s, notes, db)?,
        "FILE_EXISTS" => ActionKind::FileExists {
            nonempty: false,
            allow_missing: false,
            file: required(e, "filename")?,
        },
        "EVAL_FILES_METRICS" => eval_files_metrics_step(s, notes)?,
        "FOLDER_IS_EMPTY" => folder_is_empty_step(s, notes)?,
        "COPY_FILES" | "MOVE_FILES" => return copy_files_step(s, notes),
        "DELETE_FILE" => {
            if yes(e, "fail_if_file_not_exists") {
                notes.push(format!("{name}: a missing file is not an error in Hoppin"));
            }
            ActionKind::DeleteFiles {
                files: required(e, "filename")?,
                subfolders: false,
            }
        }
        "DELETE_FILES" => return delete_files_step(s),
        "CREATE_FOLDER" => {
            if yes(e, "fail_of_folder_exists") {
                notes.push(format!(
                    "{name}: an existing folder is not an error in Hoppin"
                ));
            }
            ActionKind::CreateFolder {
                folder: required(e, "foldername")?,
            }
        }
        "WRITE_TO_LOG" => {
            let subject = text(e, "logsubject");
            let message = text(e, "logmessage");
            ActionKind::Log {
                text: if subject.is_empty() {
                    message
                } else {
                    format!("{subject}: {message}")
                },
            }
        }
        "DUMMY" => ActionKind::Log {
            text: String::new(),
        },
        "DELAY" => {
            let n: u64 = text(e, "maximumTimeout")
                .parse()
                .map_err(|_| "the wait time is not a number".to_string())?;
            let scale = match e.text_of("scaletime").unwrap_or("0") {
                "1" => 60,
                "2" => 3600,
                _ => 1,
            };
            ActionKind::Wait { seconds: n * scale }
        }
        "SUCCESS" => ActionKind::Success,
        "JOIN" => ActionKind::Join,
        "DELETE_FOLDERS" => return delete_folders_step(s, notes),
        "FILES_EXIST" => return files_exist_step(s),
        "FILE_COMPARE" => ActionKind::CompareFiles {
            file: required(e, "filename1")?,
            other: required(e, "filename2")?,
        },
        "CREATE_FILE" => ActionKind::CreateFile {
            file: required(e, "filename")?,
            fail_if_exists: yes(e, "fail_if_file_exists"),
        },
        "Repeat" => repeat_step(s, notes, db)?,
        "EndRepeat" => ActionKind::EndRepeat,
        "HTTP" => http_step(s, notes)?,
        "WRITE_TO_FILE" => {
            if let Some(enc) = e.text_of("encoding")
                && !enc.trim().is_empty()
                && !enc.eq_ignore_ascii_case("UTF-8")
            {
                notes.push(format!("{name}: written as UTF-8, not {enc}"));
            }
            ActionKind::WriteFile {
                file: required(e, "filename")?,
                text: text(e, "content"),
                append: yes(e, "appendFile"),
            }
        }
        "SET_VARIABLES" => set_variables_step(s, notes)?,
        "SIMPLE_EVAL" => return simple_eval(e),
        "EVAL_TABLE_CONTENT" => eval_table_content_step(s, notes, db)?,
        "TABLE_EXISTS" | "COLUMNS_EXIST" => table_exists_step(s, notes, db)?,
        "CHECK_DB_CONNECTIONS" => check_db_connections_step(s, notes, db)?,
        "RunPipelineTests" => run_pipeline_tests_step(s, notes)?,
        "SHELL" => shell_step(s, notes)?,
        "MAIL" => mail_step(s, notes)?,
        "ABORT" => ActionKind::Fail {
            message: e.text_of("message").map(str::to_string),
        },
        other => {
            return Err(match crate::catalog::action(other) {
                crate::catalog::Support::Planned { phase } => {
                    format!("not supported yet (roadmap Phase {phase})")
                }
                s => s.label(),
            });
        }
    }])
}

fn pipeline_step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        let file = required(e, "filename")?;
        // Pentaho child jobs are normalized to these action types after their
        // own wait checks; Hop serializes absent wait flags as non-waiting.
        let kettle_child = file.ends_with(".ktr") || file.ends_with(".kjb");
        if !kettle_child && !yes(e, "wait_until_finished") {
            notes.push(format!("{name}: {ASYNC_CHILD_NOTE}"));
        }
        if e.text_of("wait_timeout").is_some_and(|timeout| {
            !timeout.trim().is_empty() && timeout.trim().parse::<u64>() != Ok(0)
        }) {
            notes.push(format!("{name}: {CHILD_TIMEOUT_NOTE}"));
        }
        let each_row = yes(e, "exec_per_row");
        if !each_row && yes(e, "params_from_previous") {
            return Err("runs once per result row; not supported yet".into());
        }
        let mut row_params = Vec::new();
        if let Some(rc) = e.text_of("run_configuration")
            && !db.project.runs_locally(rc)
        {
            notes.push(format!(
                "{name}: run configuration `{rc}` is not carried over; Hoppin runs locally"
            ));
        }
        let mut params = Vec::new();
        if let Some(p) = e.child("parameters") {
            for x in p.children_named("parameter") {
                let Some(n) = x.text_of("name") else { continue };
                if let Some(field) = x.text_of("stream_name").filter(|f| !f.is_empty()) {
                    if each_row {
                        row_params.push((n.to_string(), field.to_string()));
                        continue;
                    }
                    return Err(format!(
                        "parameter {n} comes from the result field {field}; not supported yet"
                    ));
                }
                params.push((n.to_string(), text(x, "value")));
            }
            if p.text_of("pass_all_parameters") == Some("N") {
                let listed: Vec<&str> = p
                    .children_named("parameter")
                    .filter_map(|x| x.text_of("name"))
                    .collect();
                pass_listed_only(name, &file, &listed, &mut params, notes, db);
            }
        }
        drop_unused(db, &file, &mut params);
        let wait = if kettle_child || yes(e, "wait_until_finished") {
            match e.text_of("wait_timeout") {
                Some(value) if !value.trim().is_empty() => ChildWait::Timeout(value.to_string()),
                _ => ChildWait::UntilFinished,
            }
        } else {
            ChildWait::Detached
        };
        if each_row {
            ActionKind::PipelineEachRow {
                file,
                params,
                row_params,
            }
        } else if s.type_id == "PIPELINE" {
            ActionKind::Pipeline {
                file,
                params,
                wait,
                fail_on_rejected: false,
                output_count_variable: None,
                fallback_check: None,
            }
        } else {
            ActionKind::Workflow { file, params, wait }
        }
    })
}

fn sql_step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<ActionKind, String> {
    let e = &s.element;
    Ok({
        let conn = s
            .connection
            .as_deref()
            .ok_or("the action has no database connection")?;
        let variables =
            matches!(e.text_of("useVariableSubstitution"), Some("F" | "N")).then(Vec::new);
        if yes(e, "sqlfromfile") {
            ActionKind::Sql {
                url: db.url(conn, notes)?,
                sql: String::new(),
                file: Some(required(e, "sqlfilename")?),
                variables,
            }
        } else {
            ActionKind::Sql {
                url: db.url(conn, notes)?,
                sql: required(e, "sql")?,
                file: None,
                variables,
            }
        }
    })
}

fn neo4_j_cypher_script_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    Ok({
        let conn = s
            .connection
            .as_deref()
            .ok_or("the action has no Neo4j connection")?;
        let url = db.neo4j_url(conn, notes)?;
        let (sql, variables) = if s.type_id == "NEO4J_CYPHER_SCRIPT" {
            let replace = matches!(e.text_of("replace_variables"), Some("Y" | "y"));
            (required(e, "script")?, (!replace).then(Vec::new))
        } else {
            let constraint = s.type_id == "NEO4J_CONSTRAINT";
            (
                crate::import::graph::schema_script(e, constraint, &url)?,
                None,
            )
        };
        ActionKind::Sql {
            url,
            sql,
            file: None,
            variables,
        }
    })
}

fn neo4_j_check_connections_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    Ok({
        let names: Vec<String> = e
            .child("connections")
            .map(|c| {
                c.children_named("connection")
                    .map(|c| c.text.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return Err("no connection to check".into());
        }
        let mut urls = Vec::new();
        for n in &names {
            urls.push(db.neo4j_url(n, notes)?);
        }
        ActionKind::CheckDb { urls }
    })
}

fn eval_files_metrics_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        if e.text_of("source_files").is_some_and(|v| v != "files") {
            return Err(
                "file metrics from result rows or result filenames are not supported yet".into(),
            );
        }
        let sources = fields(e);
        let [source] = sources.as_slice() else {
            return Err("file metrics need exactly one explicit file or folder".into());
        };
        let source_path = required(source, "source_filefolder")?;
        if source_path.contains("://") {
            return Err("file metrics support local files only".into());
        }
        let regex = source
            .text_of("wildcard")
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        if let Some(pattern) = &regex
            && !pattern.contains("${")
        {
            regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
                .map_err(|err| format!("unsupported file wildcard `{pattern}`: {err}"))?;
        }
        let size = match e.text_of("evaluation_type").unwrap_or("size") {
            "size" => true,
            "count" => false,
            other => return Err(format!("file metric `{other}` is not supported")),
        };
        let scale = if size {
            match e.text_of("scale").unwrap_or("bytes") {
                "bytes" => 1,
                "kbytes" => 1024,
                "mbytes" => 1024 * 1024,
                "gbytes" => 1024 * 1024 * 1024,
                other => return Err(format!("file metric scale `{other}` is not supported")),
            }
        } else {
            1
        };
        let is = match e.text_of("successnumbercondition").unwrap_or("equal") {
            "equal" => Compare::Equal,
            "different" => Compare::NotEqual,
            "smaller" => Compare::Less,
            "smallequal" => Compare::LessOrEqual,
            "greater" => Compare::Greater,
            "greaterequal" => Compare::GreaterOrEqual,
            other => {
                return Err(format!(
                    "file metric condition `{other}` is not supported yet"
                ));
            }
        };
        notes.push(format!("{name}: file metrics support one local source only; symbolic links are unsupported, missing files fail, and comparison precision is limited"));
        if regex.is_some() {
            notes.push(format!(
                "{name}: Java and Rust regex matching can differ for Unicode; verify the wildcard"
            ));
        }
        ActionKind::FileMetrics {
            source: source_path,
            regex,
            subfolders: yes(source, "include_subFolders"),
            size,
            scale,
            is,
            value: required(e, "comparevalue")?,
        }
    })
}

fn folder_is_empty_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        let folder = required(e, "foldername")?;
        if folder.contains("://") {
            return Err("folder-empty supports local folders only".into());
        }
        let regex = if yes(e, "specify_wildcard") {
            e.text_of("wildcard")
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        if let Some(pattern) = &regex
            && !pattern.contains("${")
        {
            regex::Regex::new(&format!(r"\A(?:{pattern})\z"))
                .map_err(|err| format!("unsupported folder wildcard `{pattern}`: {err}"))?;
        }
        notes.push(format!(
                "{name}: folder-empty supports local folders only; symbolic links are not supported and Hop result folder counts are not propagated"
            ));
        if regex.is_some() {
            notes.push(format!(
                "{name}: Java and Rust regex matching can differ for Unicode; verify the wildcard"
            ));
        }
        ActionKind::FolderEmpty {
            folder,
            regex,
            subfolders: yes(e, "include_subfolders"),
        }
    })
}

fn copy_files_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    let name = &s.name;
    let fields: Vec<&Element> = e
        .child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default();
    if fields.is_empty() {
        return Err("no source folder or file".into());
    }
    if yes(e, "arg_from_previous") {
        return Err("takes the files from the previous result; not supported yet".into());
    }
    let moving = s.type_id == "MOVE_FILES" || yes(e, "remove_source_files");
    let if_exists = if s.type_id == "MOVE_FILES" {
        match e.text_of("if_file_exists").unwrap_or("do_nothing") {
            "overwrite_file" => IfExists::Overwrite,
            "unique_name" => IfExists::Rename,
            "fail" => IfExists::Fail,
            "do_nothing" => IfExists::Skip,
            other => {
                let what = match other {
                    "delete_file" => "deletes the source file".to_string(),
                    "move_file" => format!(
                        "moves the source file to {}",
                        e.text_of("destinationFolder").unwrap_or("another folder")
                    ),
                    o => format!("does `{o}`"),
                };
                notes.push(format!(
                            "{name}: when the target file exists Hop {what}; Hoppin leaves it where it is (if-exists = \"skip\")"
                        ));
                IfExists::Skip
            }
        }
    } else if yes(e, "overwrite_files") {
        IfExists::Overwrite
    } else {
        IfExists::Skip
    };
    let subfolders = yes(e, "include_subfolders");
    let to_file = yes(e, "destination_is_a_file");
    if subfolders && to_file {
        return Err("copies subfolders into one destination file; not supported".into());
    }
    let mut out = Vec::new();
    for field in fields {
        let src = required(field, "source_filefolder")?;
        let to = required(field, "destination_filefolder")?;
        let files = with_wildcard(&src, field.text_of("wildcard"))?;
        out.push(if moving {
            ActionKind::MoveFiles {
                files,
                to,
                if_exists,
                subfolders,
                to_file,
            }
        } else {
            ActionKind::CopyFiles {
                files,
                to,
                if_exists,
                subfolders,
                to_file,
            }
        });
    }
    Ok(out)
}

fn delete_files_step(s: &Step) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    if yes(e, "arg_from_previous") {
        return Err("takes the files from the previous result; not supported yet".into());
    }
    let fields: Vec<&Element> = e
        .child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default();
    if fields.is_empty() {
        return Err("no file or folder to delete".into());
    }
    let subfolders = yes(e, "include_subfolders");
    let mut out = Vec::new();
    for field in fields {
        out.push(ActionKind::DeleteFiles {
            files: with_wildcard(&required(field, "name")?, field.text_of("filemask"))?,
            subfolders,
        });
    }
    Ok(out)
}

fn delete_folders_step(s: &Step, notes: &mut Vec<String>) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    let name = &s.name;
    if yes(e, "arg_from_previous") {
        return Err("takes the folders from the previous result; not supported yet".into());
    }
    if e.text_of("success_condition")
        .is_some_and(|c| c != "success_if_no_errors")
    {
        notes.push(format!(
                    "{name}: succeeds only when every folder is deleted (Hop's success condition is not carried over)"
                ));
    }
    let out = fields(e)
        .into_iter()
        .map(|f| {
            Ok(ActionKind::DeleteFolder {
                folder: required(f, "name")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if out.is_empty() {
        return Err("no folder to delete".into());
    }
    Ok(out)
}

fn files_exist_step(s: &Step) -> Result<Vec<ActionKind>, String> {
    let e = &s.element;
    let mut out: Vec<ActionKind> = fields(e)
        .into_iter()
        .map(|f| {
            Ok(ActionKind::FileExists {
                nonempty: false,
                allow_missing: false,
                file: required(f, "name")?,
            })
        })
        .collect::<Result<_, String>>()?;
    if let Some(f) = e.text_of("filename").filter(|f| !f.trim().is_empty()) {
        out.push(ActionKind::FileExists {
            nonempty: false,
            allow_missing: false,
            file: f.to_string(),
        });
    }
    if out.is_empty() {
        return Err("no file to check".into());
    }
    Ok(out)
}

fn repeat_step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        let file = required(e, "filename")?;
        if let Some(rc) = e.text_of("run_configuration")
            && !db.project.runs_locally(rc)
        {
            notes.push(format!(
                "{name}: run configuration `{rc}` is not carried over; Hoppin runs locally"
            ));
        }
        if yes(e, "keep_values") {
            notes.push(format!(
                "{name}: values set by one run are not kept for the next"
            ));
        }
        if yes(e, "logfile_enabled") {
            notes.push(format!("{name}: the log file is not written"));
        }
        let mut params = Vec::new();
        if let Some(p) = e.child("parameters") {
            for x in p.children_named("parameter") {
                let Some(n) = x.text_of("name") else { continue };
                params.push((n.to_string(), text(x, "value")));
            }
        }
        if e.text_of("pass_all_parameters") == Some("N") {
            let listed: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
            let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
            pass_listed_only(name, &file, &listed, &mut params, notes, db);
        }
        drop_unused(db, &file, &mut params);
        let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
        let wait = match t("delay") {
            None => 0,
            Some(d) => d
                .parse::<u64>()
                .map_err(|_| format!("the delay `{d}` is not a whole number of seconds"))?,
        };
        ActionKind::Repeat(Box::new(hoppin_engine::workflow::Repeat {
            file,
            params,
            until: t("variable_name").map(str::to_string),
            until_value: t("variable_name")
                .and(t("variable_value"))
                .map(str::to_string),
            wait,
            max: None,
        }))
    })
}

fn http_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
        if yes(e, "run_every_row") {
            return Err("runs once per result row; not supported yet".into());
        }
        if t("uploadfilename").is_some() || t("upload_fieldname").is_some() {
            return Err("uploads a file; not supported yet".into());
        }
        if t("connection_name").is_some() {
            return Err("uses a REST connection; not supported yet (write the full URL)".into());
        }
        if yes(e, "date_time_added") || t("targetfilename_extension").is_some() {
            notes.push(format!(
                "{name}: the date and time are not added to the file name"
            ));
        }
        if t("username").is_some() {
            notes.push(format!(
                "{name}: the login is not carried over; add an Authorization header"
            ));
        }
        let mut headers = Vec::new();
        if let Some(h) = e.child("headers") {
            for x in h.children_named("header") {
                if let Some(n) = x
                    .text_of("header_name")
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                {
                    headers.push((n.to_string(), text(x, "header_value")));
                }
            }
        }
        // A login written as ${VARIABLES} goes into the proxy URL; a
        // password written out is never copied.
        let login = match (t("proxy_username"), t("proxy_password")) {
            (Some(u), Some(p)) if p.starts_with("${") && p.ends_with('}') => {
                format!("{u}:{p}@")
            }
            (Some(_), _) => {
                notes.push(format!(
                        "{name}: the proxy login is not carried over; write it into `proxy` (http://user:${{PASSWORD}}@host:port)"
                    ));
                String::new()
            }
            _ => String::new(),
        };
        let proxy = t("proxy_host").map(|h| match t("proxy_port") {
            Some(p) => format!("http://{login}{h}:{p}"),
            None => format!("http://{login}{h}"),
        });
        ActionKind::Download(Box::new(hoppin_engine::workflow::Download {
            url: required(e, "url")?,
            file: required(e, "targetfilename")?,
            headers,
            append: yes(e, "file_appended"),
            proxy,
            insecure: yes(e, "ignore_ssl"),
        }))
    })
}

fn set_variables_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        if e.text_of("filename").is_some_and(|f| !f.trim().is_empty()) {
            return Err("reads variables from a properties file; not supported yet (write them in the action)".into());
        }
        if e.text_of("replacevars") == Some("N") {
            notes.push(format!(
                "{name}: Hoppin replaces ${{...}} in the values (Hop did not for this action)"
            ));
        }
        let mut values = Vec::new();
        for f in fields(e) {
            let n = required(f, "variable_name")?;
            if f.text_of("variable_type")
                .is_some_and(|t| t != "CURRENT_WORKFLOW")
            {
                notes.push(format!(
                        "{name}: {n} is set for this workflow and what it runs, not for the workflows that run it"
                    ));
            }
            // Hop keeps the spaces of a value.
            let value = f.raw_text_of("variable_value").unwrap_or_default();
            values.push((n, value.to_string()));
        }
        if values.is_empty() {
            return Err("no variable to set".into());
        }
        ActionKind::SetVariables { values }
    })
}

fn eval_table_content_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        let conn = s
            .connection
            .as_deref()
            .ok_or("the action has no database connection")?;
        if yes(e, "add_rows_result") {
            notes.push(format!(
                "{name}: the rows are not passed on as a result; only the count is checked"
            ));
        }
        let (table, query) = if yes(e, "is_custom_sql") {
            (None, Some(required(e, "custom_sql")?))
        } else {
            let t = required(e, "tablename")?;
            (
                Some(match e.text_of("schemaname").map(str::trim) {
                    Some(sc) if !sc.is_empty() => format!("{sc}.{t}"),
                    _ => t,
                }),
                None,
            )
        };
        let is = match e
            .text_of("success_condition")
            .unwrap_or("rows_count_greater")
        {
            "rows_count_equal" => Compare::Equal,
            "rows_count_different" => Compare::NotEqual,
            "rows_count_smaller" => Compare::Less,
            "rows_count_smaller_equal" => Compare::LessOrEqual,
            "rows_count_greater" => Compare::Greater,
            "rows_count_greater_equal" => Compare::GreaterOrEqual,
            other => return Err(format!("success condition {other} is not supported")),
        };
        let limit = text(e, "limit");
        ActionKind::RowCount {
            url: db.url(conn, notes)?,
            table,
            query,
            is,
            to: if limit.trim().is_empty() {
                0
            } else {
                limit.trim().parse().map_err(|_| {
                        format!("the row limit `{limit}` is not a whole number (variables are not supported here yet)")
                    })?
            },
        }
    })
}

/// Hop's Table exists and Columns exist: reading the table (or the columns
/// of it) fails when one is missing.
fn table_exists_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    let conn = s
        .connection
        .as_deref()
        .ok_or("the action has no database connection")?;
    let t = required(e, "tablename")?;
    let table = match e.text_of("schemaname").map(str::trim) {
        Some(sc) if !sc.is_empty() => format!("{sc}.{t}"),
        _ => t,
    };
    let url = db.url(conn, notes)?;
    let columns: Vec<String> = e
        .child("fields")
        .map(|f| {
            f.children_named("field")
                .filter_map(|f| f.text_of("name").map(|n| n.trim().to_string()))
                .filter(|n| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let columns = if s.type_id == "TABLE_EXISTS" {
        vec!["*".to_string()]
    } else {
        columns
    };
    if columns.is_empty() {
        return Err("no column to look for".into());
    }
    // Names are written as they are, so anything but a plain name is refused.
    let plain = |n: &str| {
        n.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    };
    if !plain(&table) || !columns.iter().all(|c| c == "*" || plain(c)) {
        return Err("table or column names that need quoting are not supported yet".into());
    }
    Ok(ActionKind::RowCount {
        url,
        table: None,
        query: Some(format!(
            "SELECT {} FROM {table} WHERE 1 = 0",
            columns.join(", ")
        )),
        is: Compare::Equal,
        to: 0,
    })
}

fn check_db_connections_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<ActionKind, String> {
    let e = &s.element;
    Ok({
        let names: Vec<String> = e
            .child("connections")
            .map(|c| {
                c.children_named("connection")
                    .filter_map(|c| c.text_of("name").map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return Err("no connection to check".into());
        }
        let mut urls = Vec::new();
        for n in &names {
            urls.push(db.url(n, notes)?);
        }
        ActionKind::CheckDb { urls }
    })
}

fn run_pipeline_tests_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    Ok({
        let names: Vec<String> = e
            .child("test_names")
            .map(|t| {
                t.children_named("test_name")
                    .filter_map(|n| n.text_of("name").map(|s| s.trim().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return Err("no test is selected".into());
        }
        if yes(e, "parallel") {
            notes.push("the tests run one after another, not in parallel".into());
        }
        // Test names for now; the import turns them into file names.
        ActionKind::RunTests { files: names }
    })
}

/// Hop's Mail: the comment (and date) over SMTP. The run report Hop adds
/// to the body unless only the comment is sent cannot be reproduced.
fn mail_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    let t = |k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    if t("connectionName").or_else(|| t("connection")).is_some() {
        return Err("uses a mail server connection; not supported yet".into());
    }
    if yes(e, "usexoauth2") {
        return Err("XOAUTH2 login is not supported".into());
    }
    // Hop attaches the result files of the chosen types. Nothing in Hop
    // makes a file of the type "error", so a choice of those alone attaches
    // nothing.
    let chooses_no_file = e.child("filetypes").is_some_and(|types| {
        types
            .children_named("filetype")
            .all(|t| matches!(t.text.trim(), "ERROR" | "ERRORLINE"))
    }) && !yes(e, "zip_files");
    if yes(e, "include_files") && !chooses_no_file {
        return Err("attaches the result files; not supported yet".into());
    }
    let security = match (yes(e, "use_secure_auth"), t("secureconnectiontype")) {
        (false, _) => "none",
        (true, Some(kind)) if kind.starts_with("TLS") => "starttls",
        (true, _) => "tls",
    };
    // Java's own port for each kind of connection.
    let port = t("port").unwrap_or_else(|| if security == "tls" { "465" } else { "25" }.into());
    let (user, password) = if yes(e, "use_auth") {
        let password = match t("auth_password") {
            Some(p) if p.starts_with("${") => p,
            _ => {
                notes.push(format!(
                    "{name}: the mail password is not copied; set MAIL_PASSWORD"
                ));
                "${MAIL_PASSWORD}".into()
            }
        };
        (t("auth_user"), Some(password))
    } else {
        (None, None)
    };
    if !yes(e, "only_comment") {
        notes.push(format!(
            "{name}: the run report Hop writes into the message (workflow, counts, path) is not sent; the comment and date are"
        ));
    }
    if yes(e, "use_Priority") {
        notes.push(format!("{name}: the priority headers are not set"));
    }
    Ok(ActionKind::Mail(Box::new(
        hoppin_engine::workflow::MailSpec {
            server: t("server").ok_or("no mail server is set")?,
            port,
            security: security.into(),
            user,
            password,
            from: t("replyto").ok_or("no sender address is set")?,
            from_name: t("replytoname"),
            to: t("destination").ok_or("no recipient is set")?,
            cc: t("destinationCc"),
            bcc: t("destinationBCc"),
            reply_to: t("replyToAddresses"),
            subject: t("subject").unwrap_or_default(),
            body: e.raw_text_of("comment").unwrap_or("").to_string(),
            html: yes(e, "use_HTML"),
            date: yes(e, "include_date"),
        },
    )))
}

fn shell_step(s: &Step, notes: &mut Vec<String>) -> Result<ActionKind, String> {
    let e = &s.element;
    let name = &s.name;
    Ok({
        if yes(e, "arg_from_previous") || yes(e, "exec_per_row") {
            return Err("runs once per result row; not supported yet".into());
        }
        if yes(e, "set_logfile") {
            notes.push(format!(
                "{name}: the log file is not written; the output goes to the run's log"
            ));
        }
        let (command, program, arguments) = if yes(e, "insertScript") {
            notes.push(format!("{name}: the inline script uses sh or cmd"));
            (required(e, "script")?, None, Vec::new())
        } else {
            let arguments = e
                .child("arguments")
                .map(|items| {
                    items
                        .children_named("argument")
                        .map(|item| item.text.clone())
                        .collect()
                })
                .unwrap_or_default();
            (String::new(), Some(required(e, "filename")?), arguments)
        };
        ActionKind::Shell {
            command,
            program,
            arguments,
            folder: e
                .text_of("work_directory")
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_string),
            timeout: None,
            encoding: None,
        }
    })
}

pub(super) fn fields(e: &Element) -> Vec<&Element> {
    e.child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default()
}

/// Simple evaluation of a variable as `check` actions.
pub(super) fn simple_eval(e: &Element) -> Result<Vec<ActionKind>, String> {
    if e.text_of("valuetype") == Some("field") {
        return Err("evaluates a field of the previous result; not supported yet".into());
    }
    let var = required(e, "variablename")?;
    let var = var.trim();
    let value = if var.contains("${") {
        var.to_string()
    } else {
        format!("${{{var}}}")
    };
    if yes(e, "successwhenvarset") {
        let name = value.trim_start_matches("${").trim_end_matches('}');
        return Ok(vec![ActionKind::Check {
            value: format!("${{{name}:-}}"),
            is: Compare::NotEmpty,
            to: None,
            numbers: false,
        }]);
    }
    let to = Some(
        e.raw_text_of("comparevalue")
            .unwrap_or_default()
            .to_string(),
    );
    let check = |is: Compare, to: Option<String>, numbers: bool| ActionKind::Check {
        value: value.clone(),
        is,
        to,
        numbers,
    };
    let field_type = e.text_of("fieldtype").unwrap_or("string");
    if field_type == "boolean" {
        let truthy = "Y,y,yes,Yes,YES,true,True,TRUE,1".to_string();
        let is = if e.text_of("successbooleancondition") == Some("true") {
            Compare::In
        } else {
            Compare::NotIn
        };
        return Ok(vec![check(is, Some(truthy), false)]);
    }
    let numbers = field_type == "number";
    if field_type == "string" {
        let is = match e.text_of("successcondition").unwrap_or("equal") {
            "equal" => Compare::Equal,
            "different" => Compare::NotEqual,
            "contains" => Compare::Contains,
            "notcontains" => Compare::NotContains,
            "startswith" => Compare::StartsWith,
            "endswith" => Compare::EndsWith,
            "inlist" => Compare::In,
            "notinlist" => Compare::NotIn,
            other => return Err(format!("the condition {other} is not supported yet")),
        };
        return Ok(vec![check(is, to, false)]);
    }
    // Numbers and dates (ISO dates compare as text).
    let is = match e.text_of("successnumbercondition").unwrap_or("equal") {
        "equal" => Compare::Equal,
        "different" => Compare::NotEqual,
        "smaller" => Compare::Less,
        "smallequal" => Compare::LessOrEqual,
        "greater" => Compare::Greater,
        "greaterequal" => Compare::GreaterOrEqual,
        "inlist" => Compare::In,
        "notinlist" => Compare::NotIn,
        "between" => {
            check_date_order(e, field_type, Compare::Less)?;
            return Ok(vec![
                check(Compare::GreaterOrEqual, Some(text(e, "minvalue")), numbers),
                check(Compare::LessOrEqual, Some(text(e, "maxvalue")), numbers),
            ]);
        }
        other => return Err(format!("the condition {other} is not supported yet")),
    };
    check_date_order(e, field_type, is)?;
    Ok(vec![check(is, to, numbers)])
}

/// Dates are compared as text, which puts them in order only when the mask
/// lists year, month, day, hour, minute and second in that order.
fn check_date_order(e: &Element, field_type: &str, is: Compare) -> Result<(), String> {
    let ordering = matches!(
        is,
        Compare::Less | Compare::LessOrEqual | Compare::Greater | Compare::GreaterOrEqual
    );
    let Some(mask) = e
        .text_of("mask")
        .filter(|_| field_type == "datetime" && ordering)
    else {
        return Ok(());
    };
    let letters: String = mask.chars().filter(char::is_ascii_alphabetic).collect();
    if "yyyyMMddHHmmss".starts_with(&letters) {
        Ok(())
    } else {
        Err(format!(
            "comparing dates written as `{mask}` is not supported yet; write them year first (yyyy/MM/dd)"
        ))
    }
}

/// `folder` + Hop's wildcard (a regular expression) as a Hoppin file
/// pattern (`*` and `?`).
pub(super) fn with_wildcard(folder: &str, wildcard: Option<&str>) -> Result<String, String> {
    let Some(w) = wildcard else {
        return Ok(folder.to_string());
    };
    let glob = regex_to_glob(w).ok_or_else(|| {
        format!(
            "the wildcard `{w}` is a regular expression Hoppin cannot turn into `*` and `?`; write the pattern with `*` and `?`"
        )
    })?;
    Ok(format!("{}/{glob}", folder.trim_end_matches(['/', '\\'])))
}
