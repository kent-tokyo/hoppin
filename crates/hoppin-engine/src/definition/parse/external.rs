//! Reading databases, services and other pipelines.

use super::*;

pub(super) fn step(f: &Fields) -> Result<StepKind, String> {
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    Ok(match f.ty.as_str() {
        "rest-input" => rest_input_step(f)?,
        "db-input" => db_input_step(f)?,
        "db-output" => db_output_step(f)?,
        "db-sync" => db_sync_step(f)?,
        "dimension" => dimension_step(f)?,
        "diff" => diff_step(f)?,
        "kafka-input" => kafka_input_step(f)?,
        "kafka-output" => kafka_output_step(f)?,
        "db-query" => db_query_step(f)?,
        "ldap-input" | "ldap-output" => ldap_input_step(f)?,
        "neo4j-csv" => neo4j_csv_step(f)?,
        "mongodb-input" | "mongodb-output" | "mongodb-delete" => mongo(f)?,
        "clickhouse-input" | "clickhouse-output" => clickhouse_input_step(f)?,
        "firebird-input" | "firebird-output" => firebird_step(f)?,
        "cassandra-input" | "cassandra-output" => cassandra_step(f)?,
        "dynamodb-input" | "dynamodb-output" => dynamodb_step(f)?,
        "elasticsearch-input" | "elasticsearch-output" => elasticsearch_input_step(f)?,
        "trino-input" => {
            let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
            crate::trino::check_url(&url).map_err(|e| format!("{what}: {e}"))?;
            let (query, table) = (opt("query")?, opt("table")?);
            if query.is_some() == table.is_some() {
                return Err(format!(
                    "{what}: a trino-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
                ));
            }
            StepKind::TrinoInput(Box::new(crate::trino::TrinoOptions { url, query, table }))
        }
        "neo4j-cypher" => neo4j_cypher_step(f)?,
        "http" => http_step(f)?,
        "sftp-upload" => sftp_upload_step(f)?,
        "run-each" => run_each_step(f)?,
        "parquet-read" => StepKind::ParquetRead {
            file_column: f
                .opt("file-column")?
                .ok_or_else(|| format!("{}: `file-column` is required", f.what))?,
            columns: f
                .columns_pairs()?
                .into_iter()
                .map(|(c, ty)| {
                    crate::definition::parse_type(&ty)
                        .map(|t| (c.clone(), t))
                        .map_err(|e| format!("{}: column `{c}`: {e}", f.what))
                })
                .collect::<Result<_, _>>()?,
            base_dir: Default::default(),
        },
        other => unreachable!("`{other}` is read elsewhere"),
    })
}

fn rest_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let explode = || f.explode();
    let what = &f.what;
    Ok({
        let int = |k: &str| -> Result<Option<i64>, String> {
            match get(k) {
                None => Ok(None),
                Some(Value::Integer(i)) => Ok(Some(*i)),
                Some(_) => Err(format!(
                    "{what}: `{k}` must be a whole number, for example {k} = 1"
                )),
            }
        };
        let kind = StepKind::RestInput {
                url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
                method: opt("method")?,
                headers: match get("headers") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "headers").map_err(|e| {
                        format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
                    })?,
                },
                body: opt("body")?,
                path: opt("path")?,
                columns: match get("columns") {
                    None => Vec::new(),
                    Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                },
                explode: explode()?,
                next: opt("next")?,
                cursor_param: opt("cursor-param")?,
                page_param: opt("page-param")?,
                page_start: int("page-start")?,
                max_pages: match int("max-pages")? {
                    None => None,
                    Some(n) if n >= 1 => Some(n as u64),
                    Some(_) => return Err(format!("{what}: `max-pages` must be 1 or more")),
                },
            };
        if let Some(o) = kind.rest_options() {
            // `${...}` is filled in at run time; check the rest now.
            let o = crate::rest::RestOptions {
                url: if o.url.contains("${") {
                    "https://x".into()
                } else {
                    o.url
                },
                ..o
            };
            crate::rest::check(&o).map_err(|e| format!("{what}: {e}"))?;
        }
        kind
    })
}

fn db_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
    let query = opt("query")?;
    let table = opt("table")?;
    if query.is_some() == table.is_some() {
        return Err(format!(
            "{what}: a db-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
        ));
    }
    let incremental = opt("incremental")?;
    let incremental_key = match get("incremental-key") {
        Some(v) => list(v, "incremental-key").map_err(|e| format!("{what}: {e}"))?,
        None => Vec::new(),
    };
    let lookback = opt("lookback")?;
    let nulls_every_run = match opt("incremental-nulls")?.as_deref() {
        None | Some("first-run") => false,
        Some("every-run") => true,
        Some(other) => {
            return Err(format!(
                "{what}: incremental-nulls = \"{other}\" is not known; use \"first-run\" \
                         (rows with no value are read by the first run only, the default) or \
                         \"every-run\" (read again on every run; use an upsert output)"
            ));
        }
    };
    if incremental.is_none()
        && (!incremental_key.is_empty() || lookback.is_some() || nulls_every_run)
    {
        return Err(format!(
            "{what}: `incremental-key`, `lookback` and `incremental-nulls` go with \
                     `incremental` (incremental = \"updated_at\")"
        ));
    }
    if let Some(lb) = &lookback
        && !lb.contains("${")
    {
        crate::checkpoint::Lookback::parse(lb).map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(StepKind::DbInput {
        url,
        query,
        table,
        incremental,
        incremental_key,
        lookback,
        nulls_every_run,
    })
}

fn db_output_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let truncate = match get("truncate") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `truncate` must be true or false")),
    };
    let min_rows = match get("min-rows") {
        None => 0,
        Some(v) => v
            .as_integer()
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| format!("{what}: `min-rows` must be a non-negative integer"))?,
    };
    if min_rows > 0 && !truncate {
        return Err(format!("{what}: `min-rows` requires `truncate = true`"));
    }
    let mode = match opt("mode")?.as_deref() {
        None | Some("insert") => None,
        Some("upsert") => Some(MergeMode::Upsert),
        Some("update") => Some(MergeMode::Update),
        Some("delete") => Some(MergeMode::Delete),
        Some("insert-new") => Some(MergeMode::InsertNew),
        Some(other) => {
            const MODES: [&str; 5] = ["insert", "insert-new", "upsert", "update", "delete"];
            let hint = closest(other, MODES.iter().copied())
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "{what}: unknown mode `{other}` ({hint}modes: {})",
                MODES.join(", ")
            ));
        }
    };
    let names = |k: &str| -> Result<Vec<String>, String> {
        match get(k) {
            Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
            None => Ok(Vec::new()),
        }
    };
    let (keys, update) = (names("keys")?, names("update")?);
    // No `keys`: the table's primary key, looked up when the step runs.
    match mode {
        Some(m) if truncate => {
            return Err(format!(
                "{what}: `truncate` deletes every row first, so mode = \"{}\" has nothing \
                         to match; remove one of them",
                m.name()
            ));
        }
        Some(m @ (MergeMode::Delete | MergeMode::InsertNew)) if !update.is_empty() => {
            return Err(format!(
                "{what}: mode = \"{}\" does not use `update`",
                m.name()
            ));
        }
        None if !keys.is_empty() || !update.is_empty() => {
            return Err(format!(
                "{what}: `keys` and `update` are for mode = \"upsert\", \"update\", \"delete\" or \"insert-new\""
            ));
        }
        _ => {}
    }
    let replace_by = names("replace-by")?;
    if !replace_by.is_empty() {
        if mode.is_some() || truncate {
            return Err(format!(
                "{what}: `replace-by` cannot be used with `mode` or `truncate`"
            ));
        }
        if opt("url")?.is_some_and(|u| !u.contains('$') && !hoppin_snowflake::is_url(&u)) {
            return Err(format!(
                "{what}: `replace-by` is for Snowflake outputs; use `hoppin db load` for period replacement elsewhere"
            ));
        }
    }
    let stage = opt("stage")?;
    let stage_url = opt("stage-url")?;
    if stage.is_some() != stage_url.is_some() {
        return Err(format!(
            "{what}: `stage` and `stage-url` must be specified together"
        ));
    }
    Ok(StepKind::DbOutput {
        sum_columns: names("sum-columns")?,
        url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
        table: text(req("table")?, "table").map_err(|e| format!("{what}: {e}"))?,
        truncate,
        min_rows,
        work_table: opt("work-table")?,
        mode,
        keys,
        update,
        replace_by,
        stage,
        stage_url,
    })
}

fn db_sync_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    Ok({
        let names = |k: &str| -> Result<Vec<String>, String> {
            match get(k) {
                Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
                None => Ok(Vec::new()),
            }
        };
        let kind = StepKind::DbSync {
            url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
            table: text(req("table")?, "table").map_err(|e| format!("{what}: {e}"))?,
            keys: names("keys")?,
            update: names("update")?,
            flag: opt("flag")?.unwrap_or_else(|| "flag".into()),
            insert_when: opt("insert-when")?.unwrap_or_else(|| "new".into()),
            update_when: opt("update-when")?.unwrap_or_else(|| "changed".into()),
            delete_when: opt("delete-when")?.unwrap_or_else(|| "deleted".into()),
        };
        if let StepKind::DbSync {
            insert_when,
            update_when,
            delete_when,
            ..
        } = &kind
            && (insert_when == update_when
                || insert_when == delete_when
                || update_when == delete_when)
        {
            return Err(format!(
                "{what}: `insert-when`, `update-when` and `delete-when` must be different values"
            ));
        }
        kind
    })
}

fn dimension_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let s = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
    let cols = |k: &str| -> Result<Vec<(String, String)>, String> {
        match get(k) {
            Some(v) => list_or_pairs(v, k).map_err(|e| format!("{what}: {e}")),
            None => Ok(Vec::new()),
        }
    };
    let keys = cols("keys")?;
    if keys.is_empty() {
        return Err(format!(
            "{what}: a dimension step needs `keys`, the natural key (keys = {{ \"顧客コード\" = \"customer_code\" }} or keys = [\"customer_code\"])"
        ));
    }
    Ok(StepKind::Dimension(Box::new(
        crate::dimension::DimensionSpec {
            url: s("url")?,
            table: s("table")?,
            keys,
            fields: cols("fields")?,
            update: cols("update")?,
            update_all: cols("update-all")?,
            key: s("key")?,
            new_key: match (opt("technical-key")?, opt("key-from")?) {
                (None, None) => crate::dimension::NewKey::TableMax,
                (None, Some(c)) => crate::dimension::NewKey::Column(c),
                (Some(k), None) if k == "max" => crate::dimension::NewKey::TableMax,
                (Some(k), None) if k == "uuid" => crate::dimension::NewKey::Uuid,
                _ => {
                    return Err(format!(
                        "{what}: set `technical-key` to max or uuid, or `key-from` to a column, not both"
                    ));
                }
            },
            output: opt("output")?,
            version: opt("version")?,
            valid_from: opt("valid-from")?.unwrap_or_else(|| "date_from".into()),
            valid_to: opt("valid-to")?.unwrap_or_else(|| "date_to".into()),
            date: opt("date")?,
            start: opt("start")?.unwrap_or_else(|| crate::dimension::START.into()),
            end: opt("end")?.unwrap_or_else(|| crate::dimension::END.into()),
            trim: match get("trim") {
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| format!("{what}: `trim` must be true or false"))?,
                None => true,
            },
        },
    )))
}

fn diff_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let step = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
    let keys = list(req("keys")?, "keys").map_err(|e| format!("{what}: {e}"))?;
    if keys.is_empty() {
        return Err(format!("{what}: `keys` is empty"));
    }
    Ok(StepKind::Diff {
        reference: step("reference")?,
        compare: step("compare")?,
        keys,
        values: match get("values") {
            Some(v) => list(v, "values").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
        flag: opt("flag")?.unwrap_or_else(|| "flag".into()),
        changes: opt("changes")?,
        keep: match get("keep") {
            Some(v) => {
                let keep = pairs(v, "keep").map_err(|e| format!("{what}: {e}"))?;
                for (to, from) in &keep {
                    let ok = from.split_once('.').is_some_and(|(s, c)| {
                        matches!(s, "reference" | "compare") && !c.is_empty()
                    });
                    if !ok {
                        return Err(format!(
                            "{what}: keep.{to} is `{from}`; write `reference.<column>` or `compare.<column>` (keep = {{ \"old_name\" = \"reference.name\" }})"
                        ));
                    }
                }
                keep
            }
            None => Vec::new(),
        },
        align: match get("align") {
            None => false,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `align` must be true or false")),
        },
        memory: memory(opt("memory")?)?,
    })
}

fn kafka_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let num = |k: &str| -> Result<Option<u64>, String> {
        match get(k) {
            None => Ok(None),
            Some(Value::Integer(n)) if *n >= 0 => Ok(Some(*n as u64)),
            Some(_) => Err(format!(
                "{what}: `{k}` is a whole number, for example {k} = 5000"
            )),
        }
    };
    let latest = match opt("from")?.as_deref() {
        None | Some("earliest") => false,
        Some("latest") => true,
        Some(o) => {
            return Err(format!(
                "{what}: `from` is \"earliest\" or \"latest\", not \"{o}\""
            ));
        }
    };
    Ok(StepKind::KafkaInput(Box::new(
        crate::kafka::KafkaInputOptions {
            servers: text(req("servers")?, "servers").map_err(|e| format!("{what}: {e}"))?,
            topic: text(req("topic")?, "topic").map_err(|e| format!("{what}: {e}"))?,
            latest,
            idle_ms: num("idle-ms")?.unwrap_or(5_000),
            max_ms: num("max-ms")?,
            max_rows: num("max-rows")?,
        },
    )))
}

fn kafka_output_step(f: &Fields) -> Result<StepKind, String> {
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    Ok(StepKind::KafkaOutput(Box::new(
        crate::kafka::KafkaOutputOptions {
            servers: text(req("servers")?, "servers").map_err(|e| format!("{what}: {e}"))?,
            topic_column: opt("topic-column")?,
            topic: match (opt("topic")?, opt("topic-column")?) {
                (Some(t), None) => t,
                (None, Some(_)) => String::new(),
                (Some(_), Some(_)) => {
                    return Err(format!("{what}: give `topic` or `topic-column`, not both"));
                }
                (None, None) => {
                    return Err(format!(
                        "{what}: a kafka-output step needs `topic` (or `topic-column`)"
                    ));
                }
            },
            key: opt("key")?,
            message: text(req("message")?, "message").map_err(|e| format!("{what}: {e}"))?,
        },
    )))
}

fn db_query_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let flag = |k: &str| -> Result<bool, String> {
        match get(k) {
            None => Ok(false),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{what}: `{k}` must be true or false")),
        }
    };
    let execute = flag("execute")?;
    let query_column = opt("query-column")?;
    let query = match (get("query"), &query_column) {
        (None, Some(_)) if execute => String::new(),
        (Some(_), Some(_)) => {
            return Err(format!("{what}: give `query` or `query-column`, not both"));
        }
        (None, Some(_)) => {
            return Err(format!(
                "{what}: `query-column` (SQL from each row) only goes with execute = true"
            ));
        }
        _ => text(req("query")?, "query").map_err(|e| format!("{what}: {e}"))?,
    };
    if query.trim().is_empty() && query_column.is_none() {
        return Err(format!("{what}: `query` is empty"));
    }
    let mut counts = Vec::new();
    for k in ["inserted", "updated", "deleted", "read"] {
        let c = opt(k)?;
        if c.is_some() && !execute {
            return Err(format!(
                "{what}: `{k}` (a row count) only goes with execute = true"
            ));
        }
        counts.push(c);
    }
    let [inserted, updated, deleted, read]: [Option<String>; 4] =
        counts.try_into().unwrap_or_default();
    let batch_size = match get("batch-size") {
        None => 0,
        Some(v) => v
            .as_integer()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{what}: `batch-size` must be 1 or more"))?,
    };
    if batch_size > 0
        && (!flag("transaction")?
            || [&inserted, &updated, &deleted, &read]
                .iter()
                .any(|c| c.is_some()))
    {
        return Err(format!(
            "{what}: `batch-size` goes with `transaction = true` and no row counts"
        ));
    }
    Ok(StepKind::DbQuery(Box::new(
        crate::db_query::DbQueryOptions {
            url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
            query,
            query_column,
            inserted,
            updated,
            deleted,
            read,
            params: match get("params") {
                Some(v) => list(v, "params").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
            outer: flag("outer")?,
            first_row: flag("first-row")?,
            execute,
            single_statement: flag("single-statement")?,
            transaction: flag("transaction")?,
            batch_size,
            literal_sql: flag("literal-sql")?,
            copy_expected_rows: opt("copy-expected-rows")?,
            drop_input: match get("keep-input") {
                None => false,
                Some(Value::Boolean(b)) => !*b,
                Some(_) => return Err(format!("{what}: `keep-input` must be true or false")),
            },
        },
    )))
}

fn ldap_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    Ok({
        let required = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
        let pairs = || -> Result<Vec<(String, String)>, String> {
            let bad = || {
                format!(
                    "{what}: `attributes` must be a table of column = attribute, such as {{ name = \"cn\" }}"
                )
            };
            match get("attributes") {
                None => Ok(Vec::new()),
                Some(Value::Table(t)) => t
                    .iter()
                    .map(|(column, v)| {
                        let v = v.as_str().ok_or_else(bad)?;
                        Ok((column.clone(), v.to_string()))
                    })
                    .collect(),
                Some(_) => Err(bad()),
            }
        };
        let columns = |k: &str| -> Result<Vec<String>, String> {
            let bad = || format!("{what}: `{k}` must be a list of column names");
            match get(k) {
                None => Ok(Vec::new()),
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).ok_or_else(bad))
                    .collect(),
                Some(_) => Err(bad()),
            }
        };
        let flag = |k: &str| match get(k) {
            None => Ok(false),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(format!("{what}: `{k}` must be true or false")),
        };
        let count = |k: &str| match get(k) {
            None => Ok(0),
            Some(v) => v
                .as_integer()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| format!("{what}: `{k}` must be 0 or more")),
        };
        let url = required("url")?;
        let user = opt("user")?.unwrap_or_default();
        let password = opt("password")?.unwrap_or_default();
        let separator = opt("separator")?.unwrap_or_else(|| ";".into());
        if f.ty == "ldap-input" {
            let attributes = pairs()?;
            if attributes.is_empty() {
                return Err(format!("{what}: list the `attributes` to read"));
            }
            StepKind::LdapInput(Box::new(crate::ldap::LdapInputOptions {
                url,
                user,
                password,
                base: required("base")?,
                filter: opt("filter")?.unwrap_or_default(),
                scope: opt("scope")?.unwrap_or_else(|| "subtree".into()),
                attributes,
                hex: columns("hex")?,
                separator,
                page_size: count("page-size")?,
                limit: count("limit")?,
                time_limit: count("time-limit")?,
            }))
        } else {
            let operation = opt("operation")?.unwrap_or_else(|| "insert".into());
            let operation = crate::ldap::LdapOperation::parse(&operation).ok_or_else(|| {
                let names: Vec<&str> = crate::ldap::LdapOperation::ALL
                    .iter()
                    .map(|(n, _)| *n)
                    .collect();
                format!("{what}: `operation` is one of {}", names.join(", "))
            })?;
            let rename = operation == crate::ldap::LdapOperation::Rename;
            let attributes = pairs()?;
            if attributes.is_empty() && !rename && operation != crate::ldap::LdapOperation::Delete {
                return Err(format!("{what}: list the `attributes` to write"));
            }
            StepKind::LdapOutput(Box::new(crate::ldap::LdapOutputOptions {
                url,
                user,
                password,
                operation,
                dn: required("dn")?,
                new_dn: if rename {
                    required("new-dn")?
                } else {
                    String::new()
                },
                attributes,
                update: columns("update")?,
                separator,
                delete_old_rdn: flag("delete-old-rdn")?,
                fail_if_missing: flag("fail-if-missing")?,
            }))
        }
    })
}

fn neo4j_csv_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let mut table = toml::map::Map::new();
    for &key in crate::definition::keys::step_keys("neo4j-csv").unwrap_or_default() {
        if let Some(v) = f.get(key) {
            table.insert(key.into(), v.clone());
        }
    }
    let options: crate::neo4j_csv::Neo4jCsvOptions = toml::Value::Table(table)
        .try_into()
        .map_err(|e| format!("{what}: invalid neo4j-csv settings: {e}"))?;
    options.check().map_err(|e| format!("{what}: {e}"))?;
    Ok(StepKind::Neo4jCsv(Box::new(options)))
}

fn clickhouse_input_step(f: &Fields) -> Result<StepKind, String> {
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
    crate::clickhouse::check_url(&url).map_err(|e| format!("{what}: {e}"))?;
    let table = opt("table")?;
    let options = if f.ty == "clickhouse-input" {
        let query = opt("query")?;
        if query.is_some() == table.is_some() {
            return Err(format!(
                "{what}: a clickhouse-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
            ));
        }
        return Ok(StepKind::ClickHouseInput(Box::new(
            crate::clickhouse::ClickHouseOptions { url, query, table },
        )));
    } else {
        if table.is_none() {
            return Err(format!(
                "{what}: `table` is missing, for example table = \"sales\""
            ));
        }
        crate::clickhouse::ClickHouseOptions {
            url,
            query: None,
            table,
        }
    };
    Ok(StepKind::ClickHouseOutput(Box::new(options)))
}

fn elasticsearch_input_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
    let index = text(req("index")?, "index").map_err(|e| format!("{what}: {e}"))?;
    crate::elasticsearch::check(&url, &index).map_err(|e| format!("{what}: {e}"))?;
    let mut options = crate::elasticsearch::ElasticOptions {
        url,
        index,
        ..Default::default()
    };
    if f.ty == "elasticsearch-output" {
        options.id_column = opt("id-column")?;
        return Ok(StepKind::ElasticOutput(Box::new(options)));
    }
    options.query = opt("query")?;
    if let Some(q) = &options.query
        && !q.contains("${")
        && serde_json::from_str::<serde_json::Value>(q).is_err()
    {
        return Err(format!(
            "{what}: `query` is the search API's query as JSON, for example '{{\"term\": {{\"shop\": \"tokyo\"}}}}'"
        ));
    }
    options.columns = match get("columns") {
        None => Vec::new(),
        Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
    };
    Ok(StepKind::ElasticInput(Box::new(options)))
}

fn neo4j_cypher_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let pairs = |key: &str| -> Result<Vec<(String, String)>, String> {
        match get(key) {
            None => Ok(Vec::new()),
            Some(Value::Table(t)) => t
                .iter()
                .map(|(name, v)| {
                    let v = text(v, key).map_err(|e| format!("{what}: {e}"))?;
                    Ok((name.clone(), v))
                })
                .collect(),
            Some(_) => Err(format!(
                "{what}: `{key}` must be a table, such as {{ id = \"ID\" }}"
            )),
        }
    };
    let query_column = opt("query-column")?;
    let query = match &query_column {
        Some(_) => String::new(),
        None => text(req("query")?, "query").map_err(|e| format!("{what}: {e}"))?,
    };
    let (param_types, returns) = (pairs("param-types")?, pairs("returns")?);
    for (name, ty) in &param_types {
        if !crate::neo4j::is_param_type(ty) {
            return Err(format!(
                "{what}: `{name}`: `{ty}` is not a type; write string, integer, number, boolean, list or vector"
            ));
        }
    }
    for (name, ty) in &returns {
        if crate::neo4j::value_type(ty).is_none() {
            return Err(format!(
                "{what}: `{name}`: `{ty}` is not a type; write string, integer, number or boolean"
            ));
        }
    }
    let unwind = opt("unwind")?;
    if unwind.is_some() && query_column.is_some() {
        return Err(format!(
            "{what}: `unwind` sends many rows to one statement; use `query`, not `query-column`"
        ));
    }
    let batch_size = match get("batch-size") {
        None => 1000,
        Some(v) => v
            .as_integer()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{what}: `batch-size` must be 1 or more"))?,
    };
    let keep_input = match get("keep-input") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `keep-input` must be true or false")),
    };
    if keep_input && (unwind.is_none() || !returns.is_empty()) {
        return Err(format!(
            "{what}: `keep-input` goes with `unwind` and without `returns`"
        ));
    }
    let keep_unmatched = match get("keep-unmatched") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `keep-unmatched` must be true or false")),
    };
    if keep_unmatched && (unwind.is_some() || returns.is_empty()) {
        return Err(format!(
            "{what}: `keep-unmatched` goes with `returns` and without `unwind`"
        ));
    }
    Ok(StepKind::Cypher(Box::new(crate::neo4j::CypherOptions {
        keep_input,
        keep_unmatched,
        url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
        query,
        query_column,
        params: pairs("params")?,
        param_types,
        name_columns: pairs("name-columns")?,
        returns,
        unwind,
        batch_size,
    })))
}

fn http_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let timeout = |key| {
        get(key)
            .map(|value| {
                value
                    .as_integer()
                    .and_then(|number| u64::try_from(number).ok())
                    .ok_or_else(|| format!("{what}: {key} must be non-negative milliseconds"))
            })
            .transpose()
    };
    let flag = |key| {
        get(key)
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| format!("{what}: {key} must be true or false"))
            })
            .transpose()
            .map(|value| value.unwrap_or(false))
    };
    let o = crate::http::HttpOptions {
                connect_timeout_ms: timeout("connect-timeout-ms")?,
                read_timeout_ms: timeout("read-timeout-ms")?,
                no_retry: flag("no-retry")?,
                hide_endpoint: flag("hide-endpoint")?,
                fail_on_error: flag("fail-on-error")?,
                require_body: flag("require-body")?,
                url: opt("url")?,
                url_column: opt("url-column")?,
                method: opt("method")?,
                method_column: opt("method-column")?,
                headers: match get("headers") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "headers").map_err(|e| {
                        format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
                    })?,
                },
                header_columns: match get("header-columns") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "header-columns").map_err(|e| {
                        format!("{what}: {e}; for example header-columns = {{ X-Request-Id = \"id\" }} (header = column)")
                    })?,
                },
                params: match get("params") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "params").map_err(|e| {
                        format!("{what}: {e}; for example params = {{ q = \"商品名\" }} (query parameter = column)")
                    })?,
                },
                body_column: opt("body-column")?,
                form_columns: match get("form-columns") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "form-columns").map_err(|e| {
                        format!("{what}: {e}; for example form-columns = {{ id = \"id\" }} (form field = column)")
                    })?,
                },
                content_type: opt("content-type")?,
                result: opt("result")?,
                status: opt("status")?,
                time: opt("time")?,
                response_headers: opt("response-headers")?,
            };
    crate::http::check(&o).map_err(|e| format!("{what}: {e}"))?;
    Ok(StepKind::Http(Box::new(o)))
}

fn sftp_upload_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let s = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
    let delete = match get("delete-source") {
        None => false,
        Some(toml::Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `delete-source` must be true or false")),
    };
    let after = match (delete, opt("move-to")?) {
        (false, None) => crate::sftp_upload::After::Keep,
        (true, None) => crate::sftp_upload::After::Delete,
        (false, Some(c)) => crate::sftp_upload::After::MoveTo(c),
        (true, Some(_)) => {
            return Err(format!(
                "{what}: give `delete-source` or `move-to`, not both"
            ));
        }
    };
    Ok(StepKind::SftpUpload(Box::new(
        crate::sftp_upload::SftpUploadOptions {
            host: s("host")?,
            port: opt("port")?.unwrap_or_else(|| "22".into()),
            user: s("user")?,
            password: opt("password")?,
            source: s("source")?,
            folder: s("folder")?,
            name: opt("name-column")?,
            after,
        },
    )))
}

fn run_each_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let file = || f.file();
    let what = &f.what;
    let table = |k: &str, eg: &str| -> Result<Vec<(String, String)>, String> {
        match get(k) {
            None => Ok(Vec::new()),
            Some(v) => pairs(v, k).map_err(|e| format!("{what}: {e}; for example {eg}")),
        }
    };
    let file_column = opt("file-column")?;
    let file = match (&file_column, get("file")) {
        (Some(_), None) => String::new(),
        (Some(_), Some(_)) => {
            return Err(format!("{what}: give `file` or `file-column`, not both"));
        }
        (None, _) => file()?,
    };
    Ok(StepKind::RunEach(Box::new(
        crate::run_each::RunEachOptions {
            file,
            file_column,
            params: table(
                "params",
                "params = { YM = \"月\" } (child parameter = column)",
            )?,
            values: table(
                "values",
                "values = { MODE = \"daily\" } (child parameter = text)",
            )?,
            result: opt("result")?,
            errors: opt("errors")?,
            message: opt("message")?,
            group: match get("group") {
                Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
            group_size: match get("group-size") {
                None => None,
                Some(Value::Integer(n)) if *n >= 1 => Some(*n as usize),
                Some(_) => {
                    return Err(format!(
                        "{what}: `group-size` is a whole number of rows, at least 1"
                    ));
                }
            },
            results: table(
                "results",
                "results = { total = \"integer\" } (column = type)",
            )?
            .into_iter()
            .map(|(c, t)| {
                parse_type(&t)
                    .map(|t| (c.clone(), t))
                    .map_err(|e| format!("{what}: results.{c}: {e}"))
            })
            .collect::<Result<_, _>>()?,
            ..Default::default()
        },
    )))
}

fn mongo(f: &Fields) -> Result<StepKind, String> {
    use crate::mongo::{
        COMPARATORS, MongoCondition, MongoDeleteOptions, MongoField, MongoInputOptions,
        MongoOutputOptions, MongoTarget, When,
    };
    let what = &f.what;
    let opt = |k: &str| f.opt(k).map(Option::unwrap_or_default);
    let required = |k: &str| text(f.req(k)?, k).map_err(|e| format!("{what}: {e}"));
    let flag = |k: &str| match f.get(k) {
        None => Ok(false),
        Some(Value::Boolean(b)) => Ok(*b),
        Some(_) => Err(format!("{what}: `{k}` must be true or false")),
    };
    let target = MongoTarget {
        url: required("url")?,
        user: opt("user")?,
        password: opt("password")?,
        auth_database: opt("auth-database")?,
        database: required("database")?,
        collection: required("collection")?,
    };
    // A list of tables, such as `fields = [{ column = "id" }]`.
    let tables = |k: &str, keys: &[&str]| -> Result<Vec<&toml::Table>, String> {
        let bad = || format!("{what}: `{k}` must be a list of tables");
        match f.get(k) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| {
                    let t = v.as_table().ok_or_else(bad)?;
                    match t.keys().find(|name| !keys.contains(&name.as_str())) {
                        Some(name) => Err(format!(
                            "{what}: `{k}` has no `{name}`; it takes {}",
                            keys.join(", ")
                        )),
                        None => Ok(t),
                    }
                })
                .collect(),
            Some(_) => Err(bad()),
        }
    };
    let word = |t: &toml::Table, k: &str| -> Result<String, String> {
        match t.get(k) {
            None => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(format!("{what}: `{k}` must be text")),
        }
    };
    let on = |t: &toml::Table, k: &str| match t.get(k) {
        None => Ok(false),
        Some(Value::Boolean(b)) => Ok(*b),
        Some(_) => Err(format!("{what}: `{k}` must be true or false")),
    };
    Ok(match f.ty.as_str() {
        "mongodb-input" => {
            let columns = match f.get("columns") {
                None => Vec::new(),
                Some(Value::Table(t)) => t
                    .iter()
                    .map(|(name, path)| {
                        let path = path
                            .as_str()
                            .ok_or_else(|| format!("{what}: `columns` paths must be text"))?;
                        Ok((name.clone(), path.to_string()))
                    })
                    .collect::<Result<Vec<_>, String>>()?,
                Some(_) => {
                    return Err(format!(
                        "{what}: `columns` must be a table of column = path"
                    ));
                }
            };
            let document = opt("document")?;
            if columns.is_empty() && document.is_empty() {
                return Err(format!(
                    "{what}: list the `columns`, or name a `document` column"
                ));
            }
            StepKind::MongoInput(Box::new(MongoInputOptions {
                target,
                query: opt("query")?,
                pipeline: flag("pipeline")?,
                projection: opt("projection")?,
                columns,
                document,
            }))
        }
        "mongodb-output" => {
            let fields = tables(
                "fields",
                &[
                    "column", "path", "match", "operator", "when", "json", "null",
                ],
            )?
            .into_iter()
            .map(|t| {
                let column = word(t, "column")?;
                if column.is_empty() {
                    return Err(format!("{what}: a field needs a `column`"));
                }
                let when = match word(t, "when")?.as_str() {
                    "" => When::Always,
                    other => When::parse(other)
                        .ok_or_else(|| format!("{what}: `when` is always, insert or update"))?,
                };
                Ok(MongoField {
                    path: word(t, "path")?,
                    matching: on(t, "match")?,
                    operator: word(t, "operator")?,
                    when,
                    json: on(t, "json")?,
                    null: on(t, "null")?,
                    column,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
            if fields.is_empty() {
                return Err(format!("{what}: list the `fields` to write"));
            }
            let batch_size = match f.get("batch-size") {
                None => 100,
                Some(v) => v
                    .as_integer()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("{what}: `batch-size` must be 1 or more"))?,
            };
            StepKind::MongoOutput(Box::new(MongoOutputOptions {
                target,
                truncate: flag("truncate")?,
                update: flag("update")?,
                upsert: flag("upsert")?,
                multi: flag("multi")?,
                batch_size,
                fields,
            }))
        }
        _ => {
            let conditions = tables(
                "conditions",
                &["path", "operator", "column", "column2", "json"],
            )?
            .into_iter()
            .map(|t| {
                let c = MongoCondition {
                    path: word(t, "path")?,
                    operator: word(t, "operator")?,
                    column: word(t, "column")?,
                    column2: word(t, "column2")?,
                    json: on(t, "json")?,
                };
                if c.path.is_empty() || !COMPARATORS.contains(&c.operator.as_str()) {
                    return Err(format!(
                        "{what}: a condition needs a `path` and an `operator` out of {}",
                        COMPARATORS.join(", ")
                    ));
                }
                Ok(c)
            })
            .collect::<Result<Vec<_>, String>>()?;
            let query = opt("query")?;
            if conditions.is_empty() == query.is_empty() {
                return Err(format!("{what}: give `conditions` or `query`"));
            }
            StepKind::MongoDelete(Box::new(MongoDeleteOptions {
                target,
                conditions,
                query,
            }))
        }
    })
}

fn firebird_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let url = f
        .opt("url")?
        .ok_or_else(|| format!("{what}: `url` is missing"))?;
    crate::firebird::check_url(&url).map_err(|e| format!("{what}: {e}"))?;
    let table = f.opt("table")?;
    let input = f.ty == "firebird-input";
    let query = if input { f.opt("query")? } else { None };
    if query.is_some() == table.is_some() {
        return Err(if input {
            format!(
                "{what}: a firebird-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
            )
        } else {
            format!("{what}: `table` is missing, for example table = \"sales\"")
        });
    }
    let options = Box::new(crate::firebird::FirebirdOptions { url, query, table });
    Ok(if input {
        StepKind::FirebirdInput(options)
    } else {
        StepKind::FirebirdOutput(options)
    })
}

fn cassandra_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let url = f
        .opt("url")?
        .ok_or_else(|| format!("{what}: `url` is missing"))?;
    crate::cassandra::check_url(&url).map_err(|e| format!("{what}: {e}"))?;
    let table = f.opt("table")?;
    let input = f.ty == "cassandra-input";
    let query = if input { f.opt("query")? } else { None };
    if query.is_some() == table.is_some() {
        return Err(if input {
            format!(
                "{what}: a cassandra-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
            )
        } else {
            format!("{what}: `table` is missing, for example table = \"sales\"")
        });
    }
    let options = Box::new(crate::cassandra::CassandraOptions { url, query, table });
    Ok(if input {
        StepKind::CassandraInput(options)
    } else {
        StepKind::CassandraOutput(options)
    })
}

fn dynamodb_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let url = f
        .opt("url")?
        .ok_or_else(|| format!("{what}: `url` is missing"))?;
    crate::dynamodb::check_url(&url).map_err(|e| format!("{what}: {e}"))?;
    let table = f.opt("table")?;
    if table.is_none() {
        return Err(format!(
            "{what}: `table` is missing, for example table = \"sales\""
        ));
    }
    let options = Box::new(crate::dynamodb::DynamoOptions { url, table });
    Ok(if f.ty == "dynamodb-input" {
        StepKind::DynamoInput(options)
    } else {
        StepKind::DynamoOutput(options)
    })
}
