//! Running a test and reporting the differences.

use super::*;

/// The outcome of one test.
#[derive(Debug, Clone)]
pub struct TestReport {
    pub name: String,
    pub ok: bool,
    /// What differs (empty when the test passed).
    pub failures: Vec<String>,
    pub elapsed: std::time::Duration,
}

/// A CSV file: header and rows (RFC 4180 quoting, UTF-8, BOM skipped).
/// An empty field without quotes is NULL (`None`), `""` empty text.
/// CSV rows; `None` is NULL (an empty field without quotes).
pub(super) type Fields = Vec<Vec<Option<String>>>;

pub(super) fn read_csv(path: &Path) -> Result<(Vec<String>, Fields), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read the file: {e}", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    let mut row: Vec<Option<String>> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    // The field had quotes (so an empty one is empty text, not NULL).
    let mut was_quoted = false;
    let take = |field: &mut String, was_quoted: &mut bool| {
        let f = std::mem::take(field);
        let q = std::mem::take(was_quoted);
        (q || !f.is_empty()).then_some(f)
    };
    let mut chars = text.chars().peekable();
    let mut any = false;
    // Line where the open quote started (for the message).
    let mut line = 1usize;
    let mut quote_line = 0usize;
    while let Some(c) = chars.next() {
        any = true;
        if c == '\n' {
            line += 1;
        }
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                was_quoted = true;
                quote_line = line;
            }
            ',' => row.push(take(&mut field, &mut was_quoted)),
            '\r' => {}
            '\n' => {
                row.push(take(&mut field, &mut was_quoted));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            c => field.push(c),
        }
    }
    if quoted {
        return Err(format!(
            "{}: line {quote_line}: a quote (\") is opened but never closed; close it, or write a quote inside a value as \"\"",
            path.display()
        ));
    }
    if any {
        row.push(take(&mut field, &mut was_quoted));
        rows.push(row);
    }
    let mut it = rows.into_iter();
    let header = it.next().ok_or_else(|| {
        format!(
            "{}: the file is empty (it needs a header row)",
            path.display()
        )
    })?;
    let header: Vec<String> = header.into_iter().map(Option::unwrap_or_default).collect();
    let mut out = Vec::new();
    for (n, r) in it.enumerate() {
        // With one column, an empty line is a row whose value is NULL;
        // with more, empty lines are left out.
        if header.len() > 1 && r.len() == 1 && r[0].is_none() {
            continue;
        }
        if r.len() != header.len() {
            return Err(format!(
                "{}: row {} has {} values but the header has {} columns ({}); every row needs one value per column (leave it empty for NULL)",
                path.display(),
                n + 1,
                r.len(),
                header.len(),
                header.join(", ")
            ));
        }
        out.push(r);
    }
    Ok((header, out))
}

pub(super) fn resolve(base: &Path, f: &str) -> PathBuf {
    let p = PathBuf::from(f);
    if p.is_absolute() { p } else { base.join(p) }
}

/// Runs the test in `path`. `extra`: values from the command line
/// (`--param`), over the test's `[parameters]`.
pub fn run_file(
    path: &Path,
    extra: &[(String, String)],
    env_file: &[(String, String)],
) -> TestReport {
    let started = std::time::Instant::now();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match read(path).and_then(|t| {
        let failures = run(&t, path, extra, env_file)?;
        Ok((t.name, failures))
    }) {
        Ok((n, failures)) => TestReport {
            name: n,
            ok: failures.is_empty(),
            failures,
            elapsed: started.elapsed(),
        },
        Err(e) => TestReport {
            name,
            ok: false,
            failures: vec![e],
            elapsed: started.elapsed(),
        },
    }
}

/// Runs a test; returns what differs (empty: passed). An error means the
/// test could not run (or the pipeline failed).
pub fn run(
    t: &TestDef,
    path: &Path,
    extra: &[(String, String)],
    env_file: &[(String, String)],
) -> Result<Vec<String>, String> {
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let pipe_path = resolve(&base, &t.pipeline);
    let mut def = definition::read(&pipe_path)?;
    let scratch = crate::private::dir("hoppin-test-")
        .map_err(|e| format!("cannot create a temporary folder: {e}"))?;
    let result = (|| {
        let captures = prepare(&mut def, t, &base, &scratch)?;
        // Parameters the pipeline takes.
        let mut wanted: Vec<String> = def.parameters.iter().map(|(k, _)| k.clone()).collect();
        for n in crate::runner::referenced(&def) {
            if !wanted.contains(&n) {
                wanted.push(n);
            }
        }
        let mut params: Vec<(String, String)> = Vec::new();
        for (k, v) in t.parameters.iter().chain(extra) {
            if wanted.contains(k) {
                params.retain(|(p, _)| p != k);
                params.push((k.clone(), v.clone()));
            }
        }
        let opts = RunOptions {
            quality_review: None,
            reference_trace: None,
            base_dir: pipe_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
            params,
            use_env: true,
            env_file: env_file.to_vec(),
            state_file: None,
            full: false,
            progress: None,
            cancel: None,
            reject_file: None,
            resume_from: None,
            result_rows: None,
            capture: None,
            fail_on_rejected: false,
        };
        let r = crate::runner::run(&def, &opts)
            .map_err(|e| format!("the pipeline {} failed: {e}", pipe_path.display()))?;
        let mut failures = Vec::new();
        for (set, file) in t.expect.iter().zip(&captures) {
            compare(set, &base, file, &mut failures)?;
        }
        // Rejected rows often explain missing ones.
        if !failures.is_empty()
            && let Some(first) = r.report.rejects.first()
        {
            failures.push(format!(
                "the run rejected {} row(s); the first: {}: {}",
                r.report.rejected, first.location, first.reason
            ));
        }
        Ok(failures)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

/// Feeds the `input` steps from their files and sends the rows of each
/// `expect` step to a JSON Lines file; returns those files.
pub(super) fn prepare(
    def: &mut PipelineDef,
    t: &TestDef,
    base: &Path,
    scratch: &Path,
) -> Result<Vec<PathBuf>, String> {
    let names: Vec<String> = def.steps.iter().map(|s| s.name.clone()).collect();
    let find = |step: &str, what: &str| -> Result<(), String> {
        if names.iter().any(|n| n == step) {
            return Ok(());
        }
        let hint = crate::suggest::closest(step, names.iter().map(String::as_str))
            .map(|c| format!(" (did you mean `{c}`?)"))
            .unwrap_or_default();
        Err(format!("{what}: the pipeline has no step `{step}`{hint}"))
    };
    let mut links = def.links();
    for (i, set) in t.input.iter().enumerate() {
        find(&set.step, "[[input]]")?;
        let (header, rows) = read_csv(&resolve(base, &set.file))?;
        // Rename file columns to step columns.
        let header: Vec<String> = header
            .into_iter()
            .map(|h| {
                set.columns
                    .iter()
                    .find(|(_, f)| *f == h)
                    .map_or(h, |(s, _)| s.clone())
            })
            .collect();
        let tmp = scratch.join(format!("input_{i}.csv"));
        let mut out = String::new();
        // NULL stays an empty field, empty text keeps its quotes.
        let line = |r: &[Option<String>]| -> String {
            r.iter()
                .map(|v| match v {
                    None => String::new(),
                    Some(v) if v.is_empty() || v.contains([',', '"', '\n', '\r']) => {
                        format!("\"{}\"", v.replace('"', "\"\""))
                    }
                    Some(v) => v.clone(),
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let names: Vec<Option<String>> = header.iter().cloned().map(Some).collect();
        out.push_str(&line(&names));
        out.push('\n');
        for r in &rows {
            out.push_str(&line(r));
            out.push('\n');
        }
        std::fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let step = def
            .steps
            .iter_mut()
            .find(|s| s.name == set.step)
            .expect("found");
        step.kind = StepKind::CsvInput {
            window: Default::default(),
            report: None,
            null_values: None,
            missing_columns: None,
            blank_row_columns: None,
            file_row_number: None,
            file_name_column: None,
            refuse_text: None,
            ignore_extra_fields: false,
            exclude_files: None,
            quoted_empty: None,
            min_file_rows: 0,
            expected_files: None,
            expected_sha256: None,
            expected_bytes: None,
            min_modified_unix: None,
            headers: Vec::new(),
            file: tmp.display().to_string(),
            encoding: Some("UTF-8".into()),
            delimiter: Some(",".into()),
            enclosure: None,
            header: Some(true),
        };
        // An input step gets no rows.
        links.retain(|h| h.to != set.step);
    }
    let mut files = Vec::new();
    for (i, set) in t.expect.iter().enumerate() {
        find(&set.step, "[[expect]]")?;
        let step = def
            .steps
            .iter()
            .find(|s| s.name == set.step)
            .expect("found");
        // An output's rows are the rows it gets.
        let sources: Vec<(String, Route)> = if step.kind.is_output() {
            links
                .iter()
                .filter(|h| h.to == set.step)
                .map(|h| (h.from.clone(), h.when))
                .collect()
        } else {
            vec![(set.step.clone(), Route::Rows)]
        };
        let file = scratch.join(format!("expect_{i}.jsonl"));
        let name = format!("{} (test {})", set.step, i + 1);
        def.steps.push(StepDef {
            name: name.clone(),
            kind: StepKind::JsonOutput {
                file: file.display().to_string(),
                format: Some("__test_lines".into()),
            },
            note: None,
        });
        for (from, when) in sources {
            def.distribute.remove(&from);
            links.push(HopDef {
                from,
                to: name.clone(),
                when,
            });
        }
        files.push(file);
    }
    // Steps cut off by an input data set (nothing reaches them any more)
    // are left out.
    def.hops = links;
    loop {
        let reach: Vec<String> = def.hops.iter().map(|h| h.to.clone()).collect();
        let dead: Vec<String> = def
            .steps
            .iter()
            .filter(|s| !s.kind.is_input() && !reach.contains(&s.name))
            .map(|s| s.name.clone())
            .collect();
        if dead.is_empty() {
            break;
        }
        def.steps.retain(|s| !dead.contains(&s.name));
        def.hops.retain(|h| !dead.contains(&h.from));
    }
    Ok(files)
}

pub(super) fn compare(
    set: &DataSet,
    base: &Path,
    actual: &Path,
    failures: &mut Vec<String>,
) -> Result<(), String> {
    let file = resolve(base, &set.file);
    let (header, mut expected) = read_csv(&file)?;
    // Step column for each file column.
    let step_cols: Vec<String> = header
        .iter()
        .map(|h| {
            set.columns
                .iter()
                .find(|(_, f)| f == h)
                .map_or(h.clone(), |(s, _)| s.clone())
        })
        .collect();
    let what = format!("step `{}` vs {}", set.step, set.file);
    // The step's rows, as the run captured them: no file means the step
    // never passed on its rows (an error, not zero rows).
    let text = match std::fs::read_to_string(actual) {
        Ok(t) => t,
        Err(e) => {
            failures.push(format!(
                "{what}: the rows of the step were not captured ({e}); check that the step runs and that its rows reach no error route"
            ));
            return Ok(());
        }
    };
    let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let obj: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line).map_err(|e| format!("reading captured rows: {e}"))?;
        // A column missing from a row is not NULL: report it.
        for c in &step_cols {
            if !obj.contains_key(c) && !missing.contains(c) {
                missing.push(c.clone());
            }
        }
        rows.push(
            step_cols
                .iter()
                .map(|c| obj.get(c).cloned().unwrap_or(serde_json::Value::Null))
                .collect(),
        );
    }
    if !missing.is_empty() {
        failures.push(format!(
            "{what}: the step has no column {} (map it with columns = {{ step_column = \"{}\" }})",
            missing.join(", "),
            missing[0]
        ));
        return Ok(());
    }
    if !set.order.is_empty() {
        let mut idx = Vec::new();
        for o in &set.order {
            let i = step_cols.iter().position(|c| c == o).ok_or_else(|| {
                format!("{what}: `order` names {o}, which is not a column of the file")
            })?;
            idx.push(i);
        }
        rows.sort_by_key(|r| idx.iter().map(|&i| json_text(&r[i])).collect::<Vec<_>>());
        expected.sort_by_key(|r| {
            idx.iter()
                .map(|&i| r.get(i).cloned().flatten().unwrap_or_default())
                .collect::<Vec<_>>()
        });
    }
    if rows.len() != expected.len() {
        failures.push(format!(
            "{what}: {} rows, expected {}",
            rows.len(),
            expected.len()
        ));
    }
    let mut count = 0;
    for (n, (a, e)) in rows.iter().zip(&expected).enumerate() {
        for (c, col) in step_cols.iter().enumerate() {
            let ev = e.get(c).and_then(Option::as_deref);
            let format = set
                .formats
                .iter()
                .find(|(k, _)| k == col)
                .map(|(_, f)| f.as_str());
            // Text the file holds as a number: " 70" is 70.
            let read;
            let actual = match &a[c] {
                serde_json::Value::String(t)
                    if set.compare != Compare::Strict
                        && set.types.iter().any(|(k, ty)| k == col && ty == "number") =>
                {
                    match t.trim().parse::<serde_json::Number>() {
                        Ok(n) => {
                            read = serde_json::Value::Number(n);
                            &read
                        }
                        Err(_) => &a[c],
                    }
                }
                v => v,
            };
            let empty_text = ev.is_none()
                && set.compare != Compare::Strict
                && actual.as_str() == Some("")
                && set.types.iter().any(|(k, ty)| k == col && ty == "text");
            if !empty_text && !matches(set.compare, format, actual, ev) {
                if count < 10 {
                    failures.push(format!(
                        "{what}: row {}, column {col}: got {}, expected {}",
                        n + 1,
                        shown(&a[c]),
                        ev.map_or("NULL (an empty field)".to_string(), |v| format!("{v:?}"))
                    ));
                }
                count += 1;
            }
        }
    }
    if count > 10 {
        failures.push(format!("{what}: {} more differences", count - 10));
    }
    Ok(())
}
