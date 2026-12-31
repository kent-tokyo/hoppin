//! Writing databases, services and other pipelines.

use super::*;

pub(super) fn step(o: &mut String, kind: &StepKind) {
    match kind {
        StepKind::RestInput {
            url,
            method,
            headers,
            body,
            path,
            columns,
            explode,
            next,
            cursor_param,
            page_param,
            page_start,
            max_pages,
        } => {
            let _ = writeln!(o, "url = {}", q(url));
            opt(o, "method", method);
            if !headers.is_empty() {
                let items: Vec<String> = headers
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "headers = {{ {} }}", items.join(", "));
            }
            opt(o, "body", body);
            opt(o, "path", path);
            if !columns.is_empty() {
                arr(o, columns);
            }
            write_explode(o, explode);
            opt(o, "next", next);
            opt(o, "cursor-param", cursor_param);
            opt(o, "page-param", page_param);
            if let Some(n) = page_start {
                let _ = writeln!(o, "page-start = {n}");
            }
            if let Some(n) = max_pages {
                let _ = writeln!(o, "max-pages = {n}");
            }
        }
        StepKind::DbInput {
            url,
            query,
            table,
            incremental,
            incremental_key,
            lookback,
            nulls_every_run,
        } => {
            let _ = writeln!(o, "url = {}", q(url));
            opt(o, "query", query);
            opt(o, "table", table);
            opt(o, "incremental", incremental);
            if !incremental_key.is_empty() {
                let keys: Vec<String> = incremental_key.iter().map(|k| q(k)).collect();
                let _ = writeln!(o, "incremental-key = [{}]", keys.join(", "));
            }
            opt(o, "lookback", lookback);
            if *nulls_every_run {
                let _ = writeln!(o, "incremental-nulls = \"every-run\"");
            }
        }
        StepKind::DbOutput {
            sum_columns,
            url,
            table,
            truncate,
            min_rows,
            work_table,
            mode,
            keys,
            update,
            replace_by,
            stage,
            stage_url,
        } => {
            let _ = writeln!(o, "url = {}", q(url));
            let _ = writeln!(o, "table = {}", q(table));
            if !sum_columns.is_empty() {
                let _ = writeln!(
                    o,
                    "sum-columns = [{}]",
                    sum_columns
                        .iter()
                        .map(|v| q(v))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            opt(o, "stage", stage);
            opt(o, "stage-url", stage_url);
            opt(o, "work-table", work_table);
            if !replace_by.is_empty() {
                let columns: Vec<String> = replace_by.iter().map(|c| q(c)).collect();
                let _ = writeln!(o, "replace-by = [{}]", columns.join(", "));
            }
            if *truncate {
                let _ = writeln!(o, "truncate = true");
            }
            if *min_rows > 0 {
                let _ = writeln!(o, "min-rows = {min_rows}");
            }
            if let Some(m) = mode {
                let _ = writeln!(o, "mode = {}", q(m.name()));
                let list = |v: &[String]| -> String {
                    v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                };
                if !keys.is_empty() {
                    let _ = writeln!(o, "keys = [{}]", list(keys));
                }
                if !update.is_empty() {
                    let _ = writeln!(o, "update = [{}]", list(update));
                }
            }
        }
        StepKind::DbSync {
            url,
            table,
            keys,
            update,
            flag,
            insert_when,
            update_when,
            delete_when,
        } => {
            let list =
                |v: &[String]| -> String { v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ") };
            let _ = writeln!(o, "url = {}", q(url));
            let _ = writeln!(o, "table = {}", q(table));
            if !keys.is_empty() {
                let _ = writeln!(o, "keys = [{}]", list(keys));
            }
            if !update.is_empty() {
                let _ = writeln!(o, "update = [{}]", list(update));
            }
            for (k, v, d) in [
                ("flag", flag, "flag"),
                ("insert-when", insert_when, "new"),
                ("update-when", update_when, "changed"),
                ("delete-when", delete_when, "deleted"),
            ] {
                if v != d {
                    let _ = writeln!(o, "{k} = {}", q(v));
                }
            }
        }
        StepKind::Dimension(d) => {
            let _ = writeln!(o, "url = {}\ntable = {}", q(&d.url), q(&d.table));
            let mut named = |k: &str, v: &[(String, String)]| {
                if v.is_empty() {
                    return;
                }
                if v.iter().all(|(a, b)| a == b) {
                    let items: Vec<String> = v.iter().map(|(a, _)| q(a)).collect();
                    let _ = writeln!(o, "{k} = [{}]", items.join(", "));
                } else {
                    let items: Vec<String> = v
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                }
            };
            named("keys", &d.keys);
            named("fields", &d.fields);
            named("update", &d.update);
            named("update-all", &d.update_all);
            let _ = writeln!(o, "key = {}", q(&d.key));
            match &d.new_key {
                crate::dimension::NewKey::TableMax => {}
                crate::dimension::NewKey::Uuid => {
                    let _ = writeln!(o, "technical-key = \"uuid\"");
                }
                crate::dimension::NewKey::Column(c) => {
                    let _ = writeln!(o, "key-from = {}", q(c));
                }
            }
            opt(o, "output", &d.output);
            opt(o, "version", &d.version);
            if d.valid_from != "date_from" {
                let _ = writeln!(o, "valid-from = {}", q(&d.valid_from));
            }
            if d.valid_to != "date_to" {
                let _ = writeln!(o, "valid-to = {}", q(&d.valid_to));
            }
            opt(o, "date", &d.date);
            if d.start != crate::dimension::START {
                let _ = writeln!(o, "start = {}", q(&d.start));
            }
            if d.end != crate::dimension::END {
                let _ = writeln!(o, "end = {}", q(&d.end));
            }
        }
        StepKind::Diff {
            reference,
            compare,
            keys,
            values,
            flag,
            changes,
            keep,
            align,
            memory,
        } => {
            let list =
                |v: &[String]| -> String { v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ") };
            let _ = writeln!(o, "reference = {}\ncompare = {}", q(reference), q(compare));
            let _ = writeln!(o, "keys = [{}]", list(keys));
            if !values.is_empty() {
                let _ = writeln!(o, "values = [{}]", list(values));
            }
            if flag != "flag" {
                let _ = writeln!(o, "flag = {}", q(flag));
            }
            opt(o, "changes", changes);
            if !keep.is_empty() {
                let _ = writeln!(
                    o,
                    "keep = {{ {} }}",
                    keep.iter()
                        .map(|(a, b)| format!("{} = {}", q(a), q(b)))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            if *align {
                let _ = writeln!(o, "align = true");
            }
            opt(o, "memory", memory);
        }
        StepKind::KafkaInput(k) => {
            let _ = writeln!(o, "servers = {}\ntopic = {}", q(&k.servers), q(&k.topic));
            if k.latest {
                let _ = writeln!(o, "from = \"latest\"");
            }
            if k.idle_ms != 5_000 {
                let _ = writeln!(o, "idle-ms = {}", k.idle_ms);
            }
            if let Some(m) = k.max_ms {
                let _ = writeln!(o, "max-ms = {m}");
            }
            if let Some(m) = k.max_rows {
                let _ = writeln!(o, "max-rows = {m}");
            }
        }
        StepKind::KafkaOutput(k) => {
            let _ = writeln!(o, "servers = {}", q(&k.servers));
            match &k.topic_column {
                Some(c) => {
                    let _ = writeln!(o, "topic-column = {}", q(c));
                }
                None => {
                    let _ = writeln!(o, "topic = {}", q(&k.topic));
                }
            }
            if let Some(key) = &k.key {
                let _ = writeln!(o, "key = {}", q(key));
            }
            let _ = writeln!(o, "message = {}", q(&k.message));
        }
        StepKind::DbQuery(d) => {
            let _ = writeln!(o, "url = {}", q(&d.url));
            match &d.query_column {
                Some(c) => {
                    let _ = writeln!(o, "query-column = {}", q(c));
                }
                None => {
                    let _ = writeln!(o, "query = {}", q(&d.query));
                }
            }
            if !d.params.is_empty() {
                let items: Vec<String> = d.params.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "params = [{}]", items.join(", "));
            }
            if d.outer {
                let _ = writeln!(o, "outer = true");
            }
            if d.first_row {
                let _ = writeln!(o, "first-row = true");
            }
            if d.execute {
                let _ = writeln!(o, "execute = true");
            }
            if d.transaction {
                let _ = writeln!(o, "transaction = true");
            }
            if d.batch_size > 0 {
                let _ = writeln!(o, "batch-size = {}", d.batch_size);
            }
            if d.single_statement {
                let _ = writeln!(o, "single-statement = true");
            }
            if d.literal_sql {
                let _ = writeln!(o, "literal-sql = true");
            }
            opt(o, "copy-expected-rows", &d.copy_expected_rows);
            if d.drop_input {
                let _ = writeln!(o, "keep-input = false");
            }
            for (k, c) in [
                ("inserted", &d.inserted),
                ("updated", &d.updated),
                ("deleted", &d.deleted),
                ("read", &d.read),
            ] {
                if let Some(c) = c {
                    let _ = writeln!(o, "{k} = {}", q(c));
                }
            }
        }
        StepKind::LdapInput(l) => {
            login(o, &l.url, &l.user, &l.password);
            let _ = writeln!(o, "base = {}", q(&l.base));
            if !l.filter.is_empty() {
                let _ = writeln!(o, "filter = {}", q(&l.filter));
            }
            let _ = writeln!(o, "scope = {}", q(&l.scope));
            attributes(o, &l.attributes);
            list(o, "hex", &l.hex);
            if l.separator != ";" {
                let _ = writeln!(o, "separator = {}", q(&l.separator));
            }
            for (key, n) in [
                ("page-size", l.page_size),
                ("limit", l.limit),
                ("time-limit", l.time_limit),
            ] {
                if n > 0 {
                    let _ = writeln!(o, "{key} = {n}");
                }
            }
        }
        StepKind::Neo4jCsv(c) => {
            if let Ok(toml::Value::Table(table)) = toml::Value::try_from(&**c) {
                for (key, value) in table {
                    let _ = writeln!(o, "{key} = {value}");
                }
            }
        }
        StepKind::LdapOutput(l) => {
            login(o, &l.url, &l.user, &l.password);
            let _ = writeln!(o, "operation = {}", q(l.operation.name()));
            let _ = writeln!(o, "dn = {}", q(&l.dn));
            if !l.new_dn.is_empty() {
                let _ = writeln!(o, "new-dn = {}", q(&l.new_dn));
            }
            attributes(o, &l.attributes);
            list(o, "update", &l.update);
            if l.separator != ";" {
                let _ = writeln!(o, "separator = {}", q(&l.separator));
            }
            if l.delete_old_rdn {
                let _ = writeln!(o, "delete-old-rdn = true");
            }
            if l.fail_if_missing {
                let _ = writeln!(o, "fail-if-missing = true");
            }
        }
        StepKind::ClickHouseInput(c) | StepKind::ClickHouseOutput(c) => {
            let _ = writeln!(o, "url = {}", q(&c.url));
            if let Some(v) = &c.query {
                let _ = writeln!(o, "query = {}", q(v));
            }
            if let Some(v) = &c.table {
                let _ = writeln!(o, "table = {}", q(v));
            }
        }
        StepKind::FirebirdInput(c) | StepKind::FirebirdOutput(c) => {
            let _ = writeln!(o, "url = {}", q(&c.url));
            if let Some(v) = &c.query {
                let _ = writeln!(o, "query = {}", q(v));
            }
            if let Some(v) = &c.table {
                let _ = writeln!(o, "table = {}", q(v));
            }
        }
        StepKind::CassandraInput(c) | StepKind::CassandraOutput(c) => {
            let _ = writeln!(o, "url = {}", q(&c.url));
            if let Some(v) = &c.query {
                let _ = writeln!(o, "query = {}", q(v));
            }
            if let Some(v) = &c.table {
                let _ = writeln!(o, "table = {}", q(v));
            }
        }
        StepKind::DynamoInput(c) | StepKind::DynamoOutput(c) => {
            let _ = writeln!(o, "url = {}", q(&c.url));
            if let Some(v) = &c.table {
                let _ = writeln!(o, "table = {}", q(v));
            }
        }
        StepKind::ElasticInput(e) | StepKind::ElasticOutput(e) => {
            let _ = writeln!(o, "url = {}", q(&e.url));
            let _ = writeln!(o, "index = {}", q(&e.index));
            if let Some(v) = &e.query {
                let _ = writeln!(o, "query = {}", q(v));
            }
            if !e.columns.is_empty() {
                list(o, "columns", &e.columns);
            }
            if let Some(v) = &e.id_column {
                let _ = writeln!(o, "id-column = {}", q(v));
            }
        }
        StepKind::TrinoInput(t) => {
            let _ = writeln!(o, "url = {}", q(&t.url));
            if let Some(v) = &t.query {
                let _ = writeln!(o, "query = {}", q(v));
            }
            if let Some(v) = &t.table {
                let _ = writeln!(o, "table = {}", q(v));
            }
        }
        StepKind::MongoInput(m) => {
            mongo_target(o, &m.target);
            for (key, v) in [("query", &m.query), ("projection", &m.projection)] {
                if !v.is_empty() {
                    let _ = writeln!(o, "{key} = {}", q(v));
                }
            }
            if m.pipeline {
                let _ = writeln!(o, "pipeline = true");
            }
            if !m.columns.is_empty() {
                let items: Vec<String> = m
                    .columns
                    .iter()
                    .map(|(a, b)| format!("{} = {}", q(a), q(b)))
                    .collect();
                let _ = writeln!(o, "columns = {{ {} }}", items.join(", "));
            }
            if !m.document.is_empty() {
                let _ = writeln!(o, "document = {}", q(&m.document));
            }
        }
        StepKind::MongoOutput(m) => {
            mongo_target(o, &m.target);
            for (key, on) in [
                ("truncate", m.truncate),
                ("update", m.update),
                ("upsert", m.upsert),
                ("multi", m.multi),
            ] {
                if on {
                    let _ = writeln!(o, "{key} = true");
                }
            }
            let _ = writeln!(o, "batch-size = {}", m.batch_size);
            let _ = writeln!(o, "fields = [");
            for f in &m.fields {
                let mut items = vec![format!("column = {}", q(&f.column))];
                if !f.path.is_empty() {
                    items.push(format!("path = {}", q(&f.path)));
                }
                if f.matching {
                    items.push("match = true".into());
                }
                if !f.operator.is_empty() {
                    items.push(format!("operator = {}", q(&f.operator)));
                }
                if f.when != crate::mongo::When::Always {
                    items.push(format!("when = {}", q(f.when.name())));
                }
                if f.json {
                    items.push("json = true".into());
                }
                if f.null {
                    items.push("null = true".into());
                }
                let _ = writeln!(o, "  {{ {} }},", items.join(", "));
            }
            let _ = writeln!(o, "]");
        }
        StepKind::MongoDelete(m) => {
            mongo_target(o, &m.target);
            if !m.query.is_empty() {
                let _ = writeln!(o, "query = {}", q(&m.query));
            }
            if !m.conditions.is_empty() {
                let _ = writeln!(o, "conditions = [");
                for c in &m.conditions {
                    let mut items = vec![
                        format!("path = {}", q(&c.path)),
                        format!("operator = {}", q(&c.operator)),
                    ];
                    for (key, v) in [("column", &c.column), ("column2", &c.column2)] {
                        if !v.is_empty() {
                            items.push(format!("{key} = {}", q(v)));
                        }
                    }
                    if c.json {
                        items.push("json = true".into());
                    }
                    let _ = writeln!(o, "  {{ {} }},", items.join(", "));
                }
                let _ = writeln!(o, "]");
            }
        }
        StepKind::Cypher(c) => {
            let _ = writeln!(o, "url = {}", q(&c.url));
            match &c.query_column {
                Some(column) => {
                    let _ = writeln!(o, "query-column = {}", q(column));
                }
                None => {
                    let _ = writeln!(o, "query = {}", q(&c.query));
                }
            }
            for (key, pairs) in [
                ("params", &c.params),
                ("param-types", &c.param_types),
                ("name-columns", &c.name_columns),
                ("returns", &c.returns),
            ] {
                if !pairs.is_empty() {
                    let items: Vec<String> = pairs
                        .iter()
                        .map(|(a, b)| format!("{} = {}", q(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "{key} = {{ {} }}", items.join(", "));
                }
            }
            if c.keep_unmatched {
                let _ = writeln!(o, "keep-unmatched = true");
            }
            if let Some(name) = &c.unwind {
                let _ = writeln!(o, "unwind = {}", q(name));
                let _ = writeln!(o, "batch-size = {}", c.batch_size);
                if c.keep_input {
                    let _ = writeln!(o, "keep-input = true");
                }
            }
        }
        StepKind::SftpUpload(u) => {
            let _ = writeln!(
                o,
                "host = {}\nport = {}\nuser = {}",
                q(&u.host),
                q(&u.port),
                q(&u.user)
            );
            opt(o, "password", &u.password);
            let _ = writeln!(o, "source = {}\nfolder = {}", q(&u.source), q(&u.folder));
            opt(o, "name-column", &u.name);
            match &u.after {
                crate::sftp_upload::After::Keep => {}
                crate::sftp_upload::After::Delete => {
                    let _ = writeln!(o, "delete-source = true");
                }
                crate::sftp_upload::After::MoveTo(c) => {
                    let _ = writeln!(o, "move-to = {}", q(c));
                }
            }
        }
        StepKind::RunEach(r) => {
            match &r.file_column {
                Some(c) => {
                    let _ = writeln!(o, "file-column = {}", q(c));
                }
                None => {
                    let _ = writeln!(o, "file = {}", q(&r.file));
                }
            }
            for (k, v) in [("params", &r.params), ("values", &r.values)] {
                if !v.is_empty() {
                    let items: Vec<String> = v
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                }
            }
            opt(o, "result", &r.result);
            opt(o, "errors", &r.errors);
            opt(o, "message", &r.message);
            if !r.group.is_empty() {
                let items: Vec<String> = r.group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
            if let Some(n) = r.group_size {
                let _ = writeln!(o, "group-size = {n}");
            }
            if !r.results.is_empty() {
                let items: Vec<String> = r
                    .results
                    .iter()
                    .map(|(c, t)| format!("{} = {}", key(c), q(&type_text(*t))))
                    .collect();
                let _ = writeln!(o, "results = {{ {} }}", items.join(", "));
            }
        }
        StepKind::Http(h) => {
            let map = |o: &mut String, k: &str, v: &[(String, String)]| {
                if !v.is_empty() {
                    let items: Vec<String> = v
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                }
            };
            opt(o, "url", &h.url);
            opt(o, "url-column", &h.url_column);
            opt(o, "method", &h.method);
            opt(o, "method-column", &h.method_column);
            map(o, "headers", &h.headers);
            map(o, "header-columns", &h.header_columns);
            map(o, "params", &h.params);
            opt(o, "body-column", &h.body_column);
            map(o, "form-columns", &h.form_columns);
            opt(o, "content-type", &h.content_type);
            opt(o, "result", &h.result);
            opt(o, "status", &h.status);
            opt(o, "time", &h.time);
            for (key, value) in [
                ("connect-timeout-ms", h.connect_timeout_ms),
                ("read-timeout-ms", h.read_timeout_ms),
            ] {
                if let Some(value) = value {
                    let _ = writeln!(o, "{key} = {value}");
                }
            }
            if h.no_retry {
                let _ = writeln!(o, "no-retry = true");
            }
            if h.hide_endpoint {
                let _ = writeln!(o, "hide-endpoint = true");
            }
            if h.fail_on_error {
                let _ = writeln!(o, "fail-on-error = true");
            }
            if h.require_body {
                let _ = writeln!(o, "require-body = true");
            }
            opt(o, "response-headers", &h.response_headers);
        }
        StepKind::ParquetRead {
            file_column,
            columns,
            ..
        } => {
            let _ = writeln!(o, "file-column = {}", q(file_column));
            let items: Vec<String> = columns
                .iter()
                .map(|(c, t)| format!("{} = {}", key(c), q(&type_text(*t))))
                .collect();
            let _ = writeln!(o, "columns = {{ {} }}", items.join(", "));
        }
        _ => unreachable!("written elsewhere"),
    }
}

fn login(o: &mut String, url: &str, user: &str, password: &str) {
    let _ = writeln!(o, "url = {}", q(url));
    for (key, v) in [("user", user), ("password", password)] {
        if !v.is_empty() {
            let _ = writeln!(o, "{key} = {}", q(v));
        }
    }
}

fn attributes(o: &mut String, pairs: &[(String, String)]) {
    if !pairs.is_empty() {
        let items: Vec<String> = pairs
            .iter()
            .map(|(a, b)| format!("{} = {}", q(a), q(b)))
            .collect();
        let _ = writeln!(o, "attributes = {{ {} }}", items.join(", "));
    }
}

fn list(o: &mut String, key: &str, items: &[String]) {
    if !items.is_empty() {
        let items: Vec<String> = items.iter().map(|i| q(i)).collect();
        let _ = writeln!(o, "{key} = [{}]", items.join(", "));
    }
}

fn mongo_target(o: &mut String, t: &crate::mongo::MongoTarget) {
    login(o, &t.url, &t.user, &t.password);
    if !t.auth_database.is_empty() {
        let _ = writeln!(o, "auth-database = {}", q(&t.auth_database));
    }
    let _ = writeln!(o, "database = {}", q(&t.database));
    let _ = writeln!(o, "collection = {}", q(&t.collection));
}
