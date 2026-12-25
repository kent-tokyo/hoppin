//! Writing a workflow definition as TOML.

use super::*;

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
                ActionKind::PipelineEachRow {
                    file,
                    params: p,
                    row_params,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    params(&mut o, p);
                    if !row_params.is_empty() {
                        let items: Vec<String> = row_params
                            .iter()
                            .map(|(a, b)| format!("{} = {}", q(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "row-params = {{ {} }}", items.join(", "));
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
                ActionKind::FileFresh {
                    file,
                    max_age,
                    allow_missing,
                } => {
                    let _ = writeln!(o, "file = {}\nmax-age = {}", q(file), q(max_age));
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
                ActionKind::CheckSite(c) => {
                    if let [u] = c.urls.as_slice() {
                        let _ = writeln!(o, "url = {}", q(u));
                    } else {
                        let items: Vec<String> = c.urls.iter().map(|u| q(u)).collect();
                        let _ = writeln!(o, "urls = [{}]", items.join(", "));
                    }
                    match c.status.as_slice() {
                        [] => {}
                        [one] => {
                            let _ = writeln!(o, "status = {one}");
                        }
                        many => {
                            let many: Vec<String> = many.iter().map(u16::to_string).collect();
                            let _ = writeln!(o, "status = {}", q(&many.join(", ")));
                        }
                    }
                    if let Some(n) = c.cert_days {
                        let _ = writeln!(o, "cert-days = {n}");
                    }
                    if let Some(n) = c.timeout {
                        let _ = writeln!(o, "timeout = {n}");
                    }
                    if let Some(name) = &c.result_variable {
                        let _ = writeln!(o, "result-variable = {}", q(name));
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
                ActionKind::CheckSystem(c) => {
                    for (key, value) in [
                        ("max-cpu", &c.max_cpu),
                        ("max-memory", &c.max_memory),
                        ("max-disk", &c.max_disk),
                        ("folder", &c.folder),
                        ("seconds", &c.seconds),
                        ("result-variable", &c.result_variable),
                    ] {
                        if let Some(v) = value {
                            let _ = writeln!(o, "{key} = {}", q(v));
                        }
                    }
                }
                ActionKind::Shell {
                    command,
                    program,
                    arguments,
                    folder,
                    timeout,
                    encoding,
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
                    if let Some(t) = timeout {
                        let _ = match t.parse::<u32>() {
                            Ok(n) => writeln!(o, "timeout = {n}"),
                            Err(_) => writeln!(o, "timeout = {}", q(t)),
                        };
                    }
                    if let Some(e) = encoding {
                        let _ = writeln!(o, "encoding = {}", q(e.name()));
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
