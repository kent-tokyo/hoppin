//! Reading a workflow definition from TOML.

use super::files::parse_age;
use super::*;

pub(super) fn text(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Boolean(b) => Ok(b.to_string()),
        _ => Err(format!("{what} must be text, for example \"value\"")),
    }
}

pub(super) fn unknown_key(k: &str, allowed: &[&str], what: &str) -> String {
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
        "pipeline-each-row" => &["file", "params", "row-params"],
        "workflow" => &["file", "params", "wait", "timeout-ms"],
        "sql" => &["url", "sql", "file", "variables"],
        "publish-s3" => &["file", "to", "result-variable"],
        "snowflake-replace-staged" => &["file", "retain-failure", "manifest-sha256"],
        "snowflake-warehouse" => &["warehouse", "operation", "size"],
        "file-exists" => &["file", "nonempty", "allow-missing"],
        "file-fresh" => &["file", "max-age", "allow-missing"],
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
        "check-site" => &[
            "url",
            "urls",
            "status",
            "cert-days",
            "timeout",
            "result-variable",
        ],
        "repeat" => &["file", "params", "until", "until-value", "wait", "max"],
        "end-repeat" => &[],
        "set-variables" => &["values"],
        "check" => &["value", "is", "to", "as"],
        "row-count" => &["url", "table", "query", "is", "to"],
        "check-db" => &["url", "urls"],
        "check-system" => &[
            "max-cpu",
            "max-memory",
            "max-disk",
            "folder",
            "seconds",
            "result-variable",
        ],
        "run-tests" => &["file", "files"],
        "shell" => &[
            "command",
            "program",
            "arguments",
            "folder",
            "timeout",
            "encoding",
        ],
        _ => return None,
    })
}

/// The time limit of a `shell` action.
pub(super) fn shell_timeout(text: &str) -> Result<Duration, String> {
    match text.trim().parse::<u64>() {
        Ok(n) if n > 0 => Ok(Duration::from_secs(n)),
        _ => Err(format!(
            "`timeout` is a whole number of seconds, 1 or more, not `{text}` \
             (for example timeout = 1800; leave it out for no limit)"
        )),
    }
}

pub(super) fn action(t: &Table, i: usize) -> Result<ActionDef, String> {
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
        "pipeline-each-row" => ActionKind::PipelineEachRow {
            file: req("file")?,
            params: params()?,
            row_params: match get("row-params") {
                None => Vec::new(),
                Some(Value::Table(p)) => p
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), text(v, &format!("row-params.{k}"))?)))
                    .collect::<Result<_, String>>()
                    .map_err(|e| format!("{what}: {e}"))?,
                Some(_) => {
                    return Err(format!(
                        "{what}: row-params must be a table, for example row-params = {{ YM = \"month\" }}"
                    ));
                }
            },
        },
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
        "file-fresh" => {
            let max_age = req("max-age")?;
            if !max_age.contains("${") {
                parse_age(&max_age).map_err(|e| format!("{what}: {e}"))?;
            }
            ActionKind::FileFresh {
                file: req("file")?,
                max_age,
                allow_missing: flag("allow-missing")?,
            }
        }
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
        "check-site" => {
            let mut urls: Vec<String> = opt("url")?.into_iter().collect();
            match get("urls") {
                None => {}
                Some(Value::Array(a)) => {
                    for v in a {
                        urls.push(text(v, "urls").map_err(|e| format!("{what}: {e}"))?);
                    }
                }
                Some(_) => {
                    return Err(format!(
                        "{what}: `urls` is a list, for example urls = [\"https://example.com\"]"
                    ));
                }
            }
            if urls.is_empty() {
                return Err(format!("{what}: a check-site action needs `url` or `urls`"));
            }
            let mut status = Vec::new();
            for s in opt("status")?.iter().flat_map(|s| s.split(',')) {
                match s.trim().parse::<u16>() {
                    Ok(n) if (100..=599).contains(&n) => status.push(n),
                    _ => {
                        return Err(format!(
                            "{what}: `status` takes HTTP statuses, for example status = 200 or status = \"200, 401\""
                        ));
                    }
                }
            }
            let cert_days = opt("cert-days")?
                .map(|v| {
                    v.trim().parse::<u32>().map_err(|_| {
                        format!(
                            "{what}: `cert-days` is a whole number of days, for example cert-days = 30"
                        )
                    })
                })
                .transpose()?;
            let timeout = opt("timeout")?
                .map(|v| match v.trim().parse::<u64>() {
                    Ok(n) if n > 0 => Ok(n),
                    _ => Err(format!(
                        "{what}: `timeout` is a number of seconds from 1, for example timeout = 30"
                    )),
                })
                .transpose()?;
            ActionKind::CheckSite(CheckSite {
                urls,
                status,
                cert_days,
                timeout,
                result_variable: opt("result-variable")?,
            })
        }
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
        "check-system" => {
            let check = SystemCheck {
                max_cpu: opt("max-cpu")?,
                max_memory: opt("max-memory")?,
                max_disk: opt("max-disk")?,
                folder: opt("folder")?,
                seconds: opt("seconds")?,
                result_variable: opt("result-variable")?,
            };
            check.validate().map_err(|e| format!("{what}: {e}"))?;
            ActionKind::CheckSystem(check)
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
            let timeout = opt("timeout")?;
            if let Some(t) = timeout.as_deref().filter(|t| !t.contains("${")) {
                shell_timeout(t).map_err(|e| format!("{what}: {e}"))?;
            }
            let encoding = opt("encoding")?
                .map(|e| e.parse())
                .transpose()
                .map_err(|e| format!("{what}: {e}"))?;
            ActionKind::Shell {
                command: command.unwrap_or_default(),
                program,
                arguments,
                folder: opt("folder")?,
                timeout,
                encoding,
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

pub(super) fn check(def: &WorkflowDef) -> Result<(), String> {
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
pub(super) fn starts(def: &WorkflowDef) -> Vec<usize> {
    (0..def.actions.len())
        .filter(|&i| !def.hops.iter().any(|h| h.to == def.actions[i].name))
        .collect()
}
