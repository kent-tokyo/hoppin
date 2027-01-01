//! Checking and building a run before any row is read.

use super::*;

/// `from-result` steps become data grids with the rows the pipeline before
/// handed on, by column name (a column it did not have is NULL).
pub(super) fn with_result_rows(
    def: &PipelineDef,
    rows: Option<&crate::flow::ResultRows>,
) -> PipelineDef {
    let mut d = def.clone();
    for s in &mut d.steps {
        if let StepKind::FromResult { columns } = &s.kind {
            let columns = match (columns.is_empty(), rows) {
                (true, Some((names, _))) => names.clone(),
                _ => columns.clone(),
            };
            let columns = &columns;
            let grid = match rows {
                Some((names, rows)) => {
                    let at: Vec<Option<usize>> = columns
                        .iter()
                        .map(|c| names.iter().position(|n| n == c))
                        .collect();
                    rows.iter()
                        .map(|r| {
                            at.iter()
                                .map(|i| i.and_then(|i| r.get(i).cloned()).unwrap_or_default())
                                .collect()
                        })
                        .collect()
                }
                None => Vec::new(),
            };
            s.kind = StepKind::DataGrid {
                columns: columns.clone(),
                rows: grid,
                repeat: 1,
            };
        }
    }
    d
}

/// The name of the input that reads a `db-lookup` step's table.
pub fn lookup_table_step(name: &str) -> String {
    format!("{name} (lookup table)")
}

/// A `db-lookup` step is a `lookup` whose table comes from a `db-input`:
/// adds that input and its hop.
pub(super) fn expand(def: &PipelineDef) -> std::borrow::Cow<'_, PipelineDef> {
    if !def
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::DbLookup { .. } | StepKind::DbSync { .. }))
    {
        return std::borrow::Cow::Borrowed(def);
    }
    let mut d = def.clone();
    d.hops = def.links();
    d.steps.clear();
    for s in &def.steps {
        if let StepKind::DbSync {
            url,
            table,
            keys,
            update,
            flag,
            insert_when,
            update_when,
            delete_when,
        } = &s.kind
        {
            // A switch on the flag, then for each operation the flag column
            // is removed and the rows go to a db-output in that mode.
            let mut cases = Vec::new();
            for (value, mode, part) in [
                (delete_when, crate::definition::MergeMode::Delete, "delete"),
                (update_when, crate::definition::MergeMode::Update, "update"),
                (
                    insert_when,
                    crate::definition::MergeMode::InsertNew,
                    "insert",
                ),
            ] {
                let drop = format!("{} ({part})", s.name);
                let out = format!("{} ({part} rows)", s.name);
                cases.push((value.clone(), drop.clone()));
                d.steps.push(StepDef {
                    name: drop.clone(),
                    kind: StepKind::Remove {
                        columns: vec![flag.clone()],
                    },
                    note: None,
                });
                d.steps.push(StepDef {
                    name: out.clone(),
                    kind: StepKind::DbOutput {
                        sum_columns: Vec::new(),
                        url: url.clone(),
                        table: table.clone(),
                        truncate: false,
                        min_rows: 0,
                        work_table: None,
                        replace_by: Vec::new(),
                        mode: Some(mode),
                        stage: None,
                        stage_url: None,
                        keys: keys.clone(),
                        update: if mode == crate::definition::MergeMode::Update {
                            update.clone()
                        } else {
                            Vec::new()
                        },
                    },
                    note: None,
                });
                d.hops.push(HopDef {
                    from: s.name.clone(),
                    to: drop.clone(),
                    when: Route::Rows,
                });
                d.hops.push(HopDef {
                    from: drop,
                    to: out,
                    when: Route::Rows,
                });
            }
            d.steps.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::Switch {
                    column: flag.clone(),
                    cases,
                    default: None,
                    contains: false,
                },
                note: s.note.clone(),
            });
            continue;
        }
        let StepKind::DbLookup {
            url,
            table,
            query,
            keys,
            values,
            defaults,
            memory,
        } = &s.kind
        else {
            d.steps.push(s.clone());
            continue;
        };
        let from = lookup_table_step(&s.name);
        d.steps.push(StepDef {
            name: from.clone(),
            kind: StepKind::DbInput {
                url: url.clone(),
                query: query.clone(),
                table: table.clone(),
                incremental: None,
                incremental_key: Vec::new(),
                lookback: None,
                nulls_every_run: false,
            },
            note: None,
        });
        d.hops.push(HopDef {
            from: from.clone(),
            to: s.name.clone(),
            when: Route::Rows,
        });
        d.steps.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Lookup {
                from,
                keys: keys.clone(),
                values: values.clone(),
                defaults: defaults.clone(),
                // As Apache Hop's database lookup: the first row a query
                // returns for a key.
                first: true,
                options: Default::default(),
                memory: memory.clone(),
            },
            note: s.note.clone(),
        });
    }
    std::borrow::Cow::Owned(d)
}

/// The functions of the definition itself, parameters filled in.
pub(super) fn own_functions(
    def: &PipelineDef,
    sub: &mut impl FnMut(&str) -> String,
) -> Vec<(String, String)> {
    def.functions
        .iter()
        .map(|(k, v)| (k.clone(), sub(v)))
        .collect()
}

/// Adds the functions of `files`.
pub(super) fn with_files(
    mut functions: Vec<(String, String)>,
    files: &[String],
    base_dir: &Path,
    values: &Values,
) -> Result<Vec<(String, String)>, String> {
    for file in files {
        let path = resolve_path(file, base_dir);
        for (signature, body) in crate::user_functions::read_file(&path)? {
            let body = substitute(&body, &|name| values.get(name, 0)).map_err(|names| {
                format!(
                    "function file {}: `{signature}`: no value for ${{{}}}",
                    path.display(),
                    names.join("}, ${")
                )
            })?;
            functions.push((signature, body));
        }
    }
    Ok(functions)
}

/// Replaces the calls of the pipeline's functions in its expressions.
pub(super) fn write_out_functions(
    steps: &mut [StepDef],
    functions: &[(String, String)],
) -> Result<(), String> {
    if functions.is_empty() {
        return Ok(());
    }
    let all = crate::user_functions::Functions::new(functions)?;
    for step in steps {
        let name = &step.name;
        let write = |text: &mut String| -> Result<(), String> {
            *text = all
                .expand(text)
                .map_err(|e| format!("step `{name}`: {e}"))?;
            Ok(())
        };
        match &mut step.kind {
            StepKind::Filter { condition } => write(condition)?,
            StepKind::Calc { columns } => {
                for (_, text) in columns {
                    write(text)?;
                }
            }
            StepKind::Repeat { columns, .. } => {
                for c in columns {
                    if let crate::repeat::Take::When(text) = &mut c.take {
                        write(text)?;
                    }
                }
            }
            StepKind::Sql(o) => o.functions = functions.to_vec(),
            _ => {}
        }
    }
    Ok(())
}

/// Replaces parameters, orders the steps and checks the shape of the graph.
pub(super) fn prepare(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
    local_preview: Option<&LocalPreview<'_>>,
) -> Result<Plan, String> {
    let expanded = expand(def);
    let filled;
    let def = if expanded
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::FromResult { .. }))
    {
        filled = with_result_rows(&expanded, opts.result_rows.as_ref());
        &filled
    } else {
        &*expanded
    };
    let used = referenced(def);
    for (k, _) in &opts.params {
        // Declared, or used as `${NAME}` (a password inside a URL default).
        if !def.parameters.iter().any(|(p, _)| p == k) && !used.contains(k) {
            let mut known: Vec<&str> = def.parameters.iter().map(|(p, _)| p.as_str()).collect();
            for u in &used {
                if !known.contains(&u.as_str()) {
                    known.push(u);
                }
            }
            let hint = closest(k, known.iter().copied())
                .map(|c| format!(" (did you mean {c}?)"))
                .unwrap_or_default();
            return Err(format!(
                "unknown parameter {k}{hint}; the pipeline's parameters: {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
    }
    if def.steps.is_empty() {
        return Err("the pipeline has no steps".into());
    }
    // A step this build cannot run must not be skipped: its rows would pass
    // through unchanged and the run would succeed.
    for step in &def.steps {
        if let Some(feature) = step.kind.missing_feature() {
            return Err(format!(
                "step `{}`: {} needs a build with the {feature} feature \
                 (cargo install hoppin --features {feature})",
                step.name,
                step.kind.type_name()
            ));
        }
    }
    let values = Values {
        def,
        opts,
        missing: std::cell::RefCell::new(Vec::new()),
        started_utc: chrono::Utc::now().to_rfc3339(),
    };
    let inner_missing = &values.missing;
    let lookup = |name: &str| values.get(name, 0);
    let mut missing: Vec<String> = Vec::new();
    let mut sub = |s: &str| -> String {
        substitute(s, &lookup).unwrap_or_else(|m| {
            for n in m {
                if !missing.contains(&n) {
                    missing.push(n);
                }
            }
            s.to_string()
        })
    };
    let order = def.order()?;
    // The parent's values, for the pipelines and workflows `run-each` runs.
    let mut inherit: Vec<(String, String)> = Vec::new();
    let runs_others = def
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::RunEach(_)));
    for n in def
        .parameters
        .iter()
        .map(|(k, _)| k)
        .chain(used.iter())
        .filter(|_| runs_others)
    {
        if !inherit.iter().any(|(k, _)| k == n)
            && let Some(v) = values.get(n, 0)
        {
            inherit.push((n.clone(), v));
        }
    }
    let mut steps: Vec<StepDef> = order
        .into_iter()
        .map(|s| {
            let mut s = s.clone();
            s.kind = map_text(&s.kind, &mut sub);
            if let StepKind::Reliability(c) = &mut s.kind
                && let crate::reliability::Definition::ExternalUdf(c) = &mut **c
                && ["wasm", "native"].contains(&c.transport.as_str())
                && let Some(module) = &mut c.module
            {
                *module = resolve_path(module, &opts.base_dir)
                    .to_string_lossy()
                    .into_owned();
            }
            if let StepKind::CsvInput {
                report: Some(r), ..
            } = &mut s.kind
                && r.structure != "auto"
            {
                r.structure = resolve_path(&r.structure, &opts.base_dir)
                    .to_string_lossy()
                    .into_owned();
            }
            if let StepKind::FormatInput(i) = &mut s.kind
                && let crate::formats::InputFormat::FixedWidth(r) = &mut i.format
                && let Some(copybook) = &mut r.copybook
            {
                *copybook = resolve_path(copybook, &opts.base_dir)
                    .to_string_lossy()
                    .into_owned();
            }
            if let StepKind::Neo4jCsv(o) = &mut s.kind {
                o.folder = resolve_path(&o.folder, &opts.base_dir)
                    .to_string_lossy()
                    .into_owned();
            }
            if let StepKind::ParquetRead { base_dir, .. } = &mut s.kind {
                *base_dir = opts.base_dir.clone();
            }
            if let StepKind::RunEach(r) = &mut s.kind {
                r.inherit = inherit.clone();
                r.base_dir = opts.base_dir.clone();
                r.env_file = opts.env_file.clone();
            }
            s
        })
        .collect();
    let functions = own_functions(def, &mut sub);
    let mut function_files: Vec<String> = def.function_files.iter().map(|f| sub(f)).collect();
    for m in inner_missing.take() {
        if !missing.contains(&m) {
            missing.push(m);
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|m| format!("${{{m}}}")).collect();
        return Err(format!(
            "no value for {}: add it under [parameters], pass --param {}=..., or set the environment variable",
            list.join(", "),
            missing[0]
        ));
    }
    if let Some(preview) = local_preview {
        for step in &mut steps {
            preview.check(step, &opts.base_dir)?;
        }
        for file in &mut function_files {
            preview.function_file(file, &opts.base_dir)?;
        }
    }
    let functions = with_files(functions, &function_files, &opts.base_dir, &values)?;
    write_out_functions(&mut steps, &functions)?;
    // Read after the preview check, which keeps the path inside its folders.
    for step in &mut steps {
        if let StepKind::Reliability(c) = &mut step.kind
            && let crate::reliability::Definition::QualityGate(c) = &mut **c
            && let Some(file) = &c.rules_file
        {
            let path = resolve_path(file, &opts.base_dir);
            c.load_rules(&path)
                .map_err(|e| format!("step `{}`: {e}", step.name))?;
        }
    }
    if !steps.iter().any(|s| s.kind.is_input()) {
        return Err(
            "the pipeline has no input: add an input step such as csv-input, excel-input, json-input, parquet-input, rest-input or db-input"
                .into(),
        );
    }
    let mut staging: Option<std::sync::Arc<crate::remote::Staging>> = None;
    let mut staged = 0;
    let mut end = |k: &StepKind| -> Result<Endpoint, String> {
        Ok(match k {
            StepKind::ReferenceInput(c) => {
                c.validate()?;
                if crate::remote::Remote::parse(&c.file).is_some() {
                    return Err("reference snapshots require a local file".into());
                }
                Endpoint::File(resolve_path(&c.file, &opts.base_dir))
            }
            StepKind::ReferenceOutput(c) => {
                c.validate()?;
                if crate::remote::Remote::parse(&c.file).is_some() {
                    return Err("reference snapshots require a local file".into());
                }
                Endpoint::File(resolve_path(&c.file, &opts.base_dir))
            }
            k if k.data_file().is_some() => {
                let file = k.data_file().unwrap_or_default();
                match crate::remote::Remote::parse(file) {
                    None if !k.file_headers().is_empty() => {
                        return Err(format!(
                            "`headers` are sent only when `file` is a web address (https://...), not {file}"
                        ));
                    }
                    None => Endpoint::File(resolve_path(file, &opts.base_dir)),
                    Some(remote) => {
                        if crate::archive::split(file).1.is_some() {
                            return Err(format!(
                                "{file}: a file inside an archive can be chosen for local files only; a remote archive must hold one file"
                            ));
                        }
                        if matches!(
                            k,
                            StepKind::CsvInput {
                                missing_columns: Some(_),
                                ..
                            }
                        ) {
                            return Err("optional CSV input supports local paths only".into());
                        }
                        if matches!(
                            k,
                            StepKind::CsvInput {
                                expected_files: Some(_),
                                ..
                            }
                        ) {
                            return Err("CSV expected-files supports local paths only".into());
                        }
                        if matches!(
                            k,
                            StepKind::CsvInput {
                                min_modified_unix: Some(_),
                                ..
                            }
                        ) {
                            return Err("CSV min-modified-unix supports local paths only".into());
                        }
                        if matches!(
                            k,
                            StepKind::CsvInput {
                                expected_sha256: Some(_),
                                ..
                            } | StepKind::CsvInput {
                                expected_bytes: Some(_),
                                ..
                            }
                        ) {
                            return Err("verified CSV input supports local paths only".into());
                        }
                        let mut remote = remote?;
                        match &mut remote {
                            crate::remote::Remote::Web(w) => {
                                if k.is_output() {
                                    return Err(format!(
                                        "{w}: writing to a web address is not supported; write to a local file, s3://, az://, gs://, sftp:// or ftp://, or send rows with an `http` step"
                                    ));
                                }
                                w.headers = k.file_headers().to_vec();
                            }
                            _ if !k.file_headers().is_empty() => {
                                return Err(format!(
                                    "`headers` are sent only when `file` is a web address (https://...), not {remote}"
                                ));
                            }
                            _ => {}
                        }
                        let s = match &staging {
                            Some(s) => s.clone(),
                            None => staging.insert(crate::remote::Staging::new()?).clone(),
                        };
                        if matches!(k, StepKind::JsonBlockFile { options, .. } if options.size > 0)
                        {
                            return Err(format!(
                                "numbered JSON files cannot be written to {remote}"
                            ));
                        }
                        staged += 1;
                        Endpoint::Remote {
                            local: s.path(staged, &remote),
                            remote: Box::new(remote),
                            staging: s,
                        }
                    }
                }
            }
            StepKind::RestInput { url, .. } => Endpoint::Url(url.clone()),
            StepKind::KafkaInput(k) => Endpoint::Url(format!("kafka://{}/{}", k.servers, k.topic)),
            StepKind::DataGrid { .. } => Endpoint::Inline,
            StepKind::LdapInput(l) => Endpoint::Url(l.url.clone()),
            // The url can hold a password: show the collection.
            StepKind::MongoInput(m) => Endpoint::Url(format!("mongodb:{}", m.target.collection)),
            StepKind::ClickHouseInput(c) | StepKind::ClickHouseOutput(c) => Endpoint::Url(format!(
                "clickhouse:{}",
                c.table.as_deref().unwrap_or("query")
            )),
            StepKind::FirebirdInput(c) | StepKind::FirebirdOutput(c) => Endpoint::Url(format!(
                "firebird:{}",
                c.table.as_deref().unwrap_or("query")
            )),
            StepKind::CassandraInput(c) | StepKind::CassandraOutput(c) => Endpoint::Url(format!(
                "cassandra:{}",
                c.table.as_deref().unwrap_or("query")
            )),
            StepKind::DynamoInput(c) | StepKind::DynamoOutput(c) => Endpoint::Url(format!(
                "dynamodb:{}",
                c.table.as_deref().unwrap_or_default()
            )),
            // As above: the url can hold a password.
            StepKind::ElasticInput(e) | StepKind::ElasticOutput(e) => {
                Endpoint::Url(format!("elasticsearch:{}", e.index))
            }
            StepKind::TrinoInput(t) => {
                Endpoint::Url(format!("trino:{}", t.table.as_deref().unwrap_or("query")))
            }
            StepKind::PropertiesInput { file, .. } => {
                if crate::remote::Remote::parse(file).is_some() {
                    return Err(format!(
                        "properties-input reads local files only for now, not {file}"
                    ));
                }
                Endpoint::File(resolve_path(file, &opts.base_dir))
            }
            StepKind::FileList { folder, .. } => {
                if crate::remote::Remote::parse(folder).is_some() {
                    return Err(format!(
                        "file-list reads local folders only for now, not {folder}"
                    ));
                }
                Endpoint::File(resolve_path(folder, &opts.base_dir))
            }
            StepKind::DbInput { url, table, .. } => Endpoint::Db {
                url: url.clone(),
                what: table.clone().unwrap_or_else(|| "query".into()),
            },
            StepKind::DbOutput { url, table, .. } => Endpoint::Db {
                url: url.clone(),
                what: table.clone(),
            },
            _ => unreachable!("only inputs and outputs"),
        })
    };
    let mut cache_names = std::collections::BTreeSet::new();
    for (name, _) in cached {
        if !cache_names.insert(name) {
            return Err(format!("duplicate cached input `{name}`"));
        }
        if !steps.iter().any(|s| {
            s.name == *name && matches!(&s.kind, StepKind::DataGrid { rows, .. } if rows.is_empty())
        }) {
            return Err(format!(
                "cached input `{name}` must name an empty data-grid placeholder"
            ));
        }
    }
    let mut inputs: Vec<(String, Endpoint)> = Vec::new();
    let mut outputs: Vec<(String, Endpoint)> = Vec::new();
    for s in &steps {
        if s.kind.is_input() {
            let e = end(&s.kind).map_err(|e| format!("step `{}`: {e}", s.name))?;
            if let Endpoint::Remote { remote, local, .. } = &e {
                crate::remote::prepare_parent(local)?;
                remote
                    .download(local)
                    .map_err(|e| format!("step `{}`: {e}", s.name))?;
            }
            inputs.push((s.name.clone(), e));
        } else if s.kind.is_output() {
            let e = end(&s.kind).map_err(|e| format!("step `{}`: {e}", s.name))?;
            outputs.push((s.name.clone(), e));
        }
    }
    for (i, (name, o)) in outputs.iter().enumerate() {
        let Endpoint::Remote { remote: r, .. } = o else {
            continue;
        };
        for (other, e) in inputs.iter().chain(&outputs[..i]) {
            if let Endpoint::Remote { remote, .. } = e
                && remote == r
            {
                return Err(format!(
                    "`{name}` and `{other}` both use {r}; write to another file"
                ));
            }
        }
    }
    for (i, (name, o)) in outputs.iter().enumerate() {
        let Some(o) = o.path() else { continue };
        for (input, e) in &inputs {
            if let Some(p) = e.path()
                && same_file(p, o)
            {
                return Err(format!(
                    "output `{name}` would write {}, which input `{input}` reads; write to another file",
                    o.display()
                ));
            }
        }
        for (other, e) in &outputs[..i] {
            if e.path().is_some_and(|p| p == o || same_file(p, o)) {
                return Err(format!(
                    "outputs `{other}` and `{name}` both write {}",
                    o.display()
                ));
            }
        }
    }
    let checkpoints = checkpoints(&steps, opts)?;
    let mut distribute: Vec<String> = def.distribute.iter().cloned().collect();
    distribute.retain(|d| steps.iter().any(|s| s.name == *d));
    Ok(Plan {
        how: Vec::new(),
        steps,
        base_dir: opts.base_dir.clone(),
        functions,
        links: def.links(),
        distribute,
        inputs,
        outputs,
        schemas: Vec::new(),
        checkpoints,
    })
}

/// The incremental inputs with their saved marks.
pub(super) fn checkpoints(
    steps: &[StepDef],
    opts: &RunOptions,
) -> Result<Vec<crate::checkpoint::Point>, String> {
    let mut points = Vec::new();
    let mut saved = None;
    for s in steps {
        let StepKind::DbInput {
            incremental: Some(column),
            incremental_key,
            lookback,
            nulls_every_run,
            ..
        } = &s.kind
        else {
            continue;
        };
        let Some(path) = &opts.state_file else {
            return Err(format!(
                "step `{}`: `incremental` keeps its checkpoint next to the definition file; \
                 run the pipeline from a file",
                s.name
            ));
        };
        if saved.is_none() {
            saved = Some(match crate::checkpoint::load(path) {
                // --full reads everything: a broken file does not matter.
                Err(_) if opts.full => Vec::new(),
                r => r?,
            });
        }
        let mark = saved
            .as_ref()
            .and_then(|all| all.iter().find(|(step, _)| *step == s.name))
            .map(|(_, m)| m.clone());
        let since = match mark {
            _ if opts.full => None,
            Some(m) if m.column != *column => {
                return Err(format!(
                    "step `{}`: the saved checkpoint is on column `{}`, not `{column}`; \
                     run once with --full to read everything and start over",
                    s.name, m.column
                ));
            }
            m => m,
        };
        let lookback = lookback
            .as_deref()
            .map(crate::checkpoint::Lookback::parse)
            .transpose()
            .map_err(|e| format!("step `{}`: {e}", s.name))?;
        if lookback.is_some() || *nulls_every_run {
            // Rows are read again: adding them would load them twice.
            for o in steps {
                if let StepKind::DbOutput {
                    mode: None,
                    truncate: false,
                    ..
                } = &o.kind
                {
                    let why = if lookback.is_some() {
                        "`lookback` reads some rows again"
                    } else {
                        "incremental-nulls = \"every-run\" reads rows with no value again"
                    };
                    return Err(format!(
                        "step `{}`: {why}, and db-output `{}` adds every row it gets, so \
                         they would be loaded twice; use mode = \"upsert\" (or \"insert-new\") \
                         on `{}`",
                        s.name, o.name, o.name
                    ));
                }
            }
        }
        points.push(crate::checkpoint::Point::new(
            &s.name,
            crate::checkpoint::Settings {
                column: column.clone(),
                key: incremental_key.clone(),
                lookback,
                nulls_every_run: *nulls_every_run,
            },
            since,
        ));
    }
    Ok(points)
}
