//! Reading a workflow definition from TOML.

use super::files::parse_age;
use super::*;

mod action;
pub(super) use action::action;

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
        "description",
        "tags",
        "accept-findings",
        "parameters",
        "actions",
        "hops",
        "layout",
        "canvas_notes",
        "setting_notes",
        "source_comments",
        "keep-failures",
    ];
    // Before the keys: a newer file may well have keys this release lacks.
    if let Some(f) = root.get("format")
        && f.as_integer() != Some(1)
    {
        return Err("this file needs a newer Hoppin (`format` is not 1)".into());
    }
    for k in root.keys() {
        if !TOP.contains(&k.as_str()) {
            return Err(unknown_key(k, TOP, "the workflow"));
        }
    }
    let mut def = WorkflowDef {
        name: match root.get("name") {
            Some(v) => text(v, "name")?,
            None => String::new(),
        },
        description: root
            .get("description")
            .map(|v| text(v, "description"))
            .transpose()?,
        tags: root
            .get("tags")
            .map(definition::parse_tags)
            .transpose()?
            .unwrap_or_default(),
        accept_findings: root
            .get("accept-findings")
            .map(definition::parse_accept_findings)
            .transpose()?
            .unwrap_or_default(),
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
        "snowflake-replace-staged" => &["file", "retain-failure", "manifest-sha256", "connection"],
        "snowflake-warehouse" => &["warehouse", "operation", "size", "connection"],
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
        "mail" => &[
            "server",
            "port",
            "security",
            "user",
            "password",
            "from",
            "from-name",
            "to",
            "cc",
            "bcc",
            "reply-to",
            "subject",
            "body",
            "html",
            "date",
        ],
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
        "check-table" => &[
            "url",
            "table",
            "query",
            "where",
            "min-rows",
            "max-rows",
            "max-decrease",
            "max-increase",
            "column",
            "max-age",
            "time-zone",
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
