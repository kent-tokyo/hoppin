//! Wiring the converted steps together: hops, error routes and paths.

use super::*;

/// The first, main and last step each Hop transform became.
type Spans<'a> = HashMap<&'a str, (String, String, String)>;

/// What a step's conversion may look up about the whole file.
pub(super) fn db_context<'a>(
    file: &HopFile,
    project: &'a Project,
    folder: &'a Path,
    env_values: &[(String, String)],
    config: &[(String, String)],
) -> DbCtx<'a> {
    DbCtx {
        project,
        folder,
        connection_variables: env_values.iter().chain(config).cloned().collect(),
        urls: Vec::new(),
        fed: file.enabled_hops().map(|h| h.to.clone()).collect(),
        incoming: {
            let mut m: std::collections::HashMap<String, Vec<String>> = Default::default();
            for h in file.enabled_hops() {
                let v = m.entry(h.to.clone()).or_default();
                if !v.contains(&h.from) {
                    v.push(h.from.clone());
                }
            }
            m
        },
        once_triggers: file
            .steps
            .iter()
            .filter_map(|step| {
                let mut incoming = file.enabled_hops().filter(|hop| hop.to == step.name);
                let source = file.step(&incoming.next()?.from)?;
                (incoming.next().is_none()
                    && file.enabled_hops().all(|hop| hop.to != source.name)
                    && source.type_id == "RowGenerator"
                    && yes(&source.element, "never_ending") != Some(true)
                    && source
                        .element
                        .text_of("limit")
                        .is_some_and(|v| v.trim() == "1")
                    && source
                        .element
                        .child("fields")
                        .is_none_or(|fields| fields.children_named("field").next().is_none()))
                .then(|| step.name.clone())
            })
            .collect(),
        graph_feeds: super::graph::graph_feeds(file),
        pipeline_name: file.name.clone(),
        integer_fields: integer_fields(file),
        bignumber_fields: bignumber_fields(file),
        typed_fields: typed_fields(file),
        declared: declared_types(file),
        formats: formats::incoming_formats(file),
        lengths: formats::incoming_lengths(file),
        mapping_paths: Vec::new(),
    }
}

/// Joins and lookups name the steps that feed them: the last step a Hop
/// transform became.
pub(super) fn feed_from_last_steps(steps: &mut [StepDef], spans: &Spans) {
    for d in steps {
        let last = |n: &mut String| {
            if let Some(span) = spans.get(n.as_str()) {
                *n = span.2.clone();
            }
        };
        match &mut d.kind {
            StepKind::Join { left, right, .. } => {
                last(left);
                last(right);
            }
            StepKind::Lookup { from, .. } => last(from),
            StepKind::Reliability(c) => {
                if let hoppin_engine::reliability::Definition::FuzzyLookup(c) = &mut **c {
                    last(&mut c.from);
                }
            }
            StepKind::Diff {
                reference, compare, ..
            } => {
                last(reference);
                last(compare);
            }
            StepKind::Append { head, tail, .. } => {
                last(head);
                last(tail);
            }
            StepKind::Switch { cases, default, .. } => {
                // Rows go to the first step a target became.
                let first = |n: &mut String| {
                    if let Some(span) = spans.get(n.as_str()) {
                        *n = span.0.clone();
                    }
                };
                for (_, t) in cases.iter_mut() {
                    first(t);
                }
                if let Some(d) = default {
                    first(d);
                }
            }
            _ => {}
        }
    }
}

/// Hops between transforms, with the filter and error routes.
pub(super) fn connect_hops(
    file: &HopFile,
    spans: &Spans,
    steps: &mut Vec<StepDef>,
    hops: &mut Vec<HopDef>,
    notes: &mut Vec<String>,
) {
    for h in file.enabled_hops() {
        let (Some(from), Some(to)) = (spans.get(h.from.as_str()), spans.get(h.to.as_str())) else {
            continue;
        };
        let src = file.step(&h.from).expect("listed");
        let mut when = Route::Rows;
        let is_error = file
            .error_routes
            .iter()
            .any(|(a, b)| *a == h.from && *b == h.to);
        if is_error {
            error_route(file, h, from, to, steps, hops, notes);
            continue;
        }
        if only_orders(file, &h.to) {
            notes.push(format!(
                "{}: its hop only made it wait, and nothing before it writes to a database, so the query reads the same without it",
                h.to
            ));
            continue;
        }
        if src.type_id == "FilterRows" {
            if src.element.text_of("send_false_to") == Some(h.to.as_str()) {
                when = Route::False;
            } else if src.element.text_of("send_true_to") == Some(h.to.as_str()) {
                when = Route::True;
            }
        }
        hops.push(HopDef {
            from: from.2.clone(),
            to: to.0.clone(),
            when,
        });
    }
    // A Hop transform that became a chain of joins (Join rows with more
    // than two inputs): each input goes to the join that reads it.
    for h in hops {
        let reads = |d: &StepDef| match &d.kind {
            StepKind::Join { left, right, .. } => *left == h.from || *right == h.from,
            _ => true,
        };
        if let Some(target) = steps.iter().find(|d| d.name == h.to)
            && !reads(target)
            && let Some(other) = steps
                .iter()
                .find(|d| matches!(&d.kind, StepKind::Join { right, .. } if *right == h.from))
        {
            h.to = other.name.clone();
        }
    }
}

/// The error rows of one Hop transform, with Hop's error columns made from ours.
fn error_route(
    file: &HopFile,
    h: &crate::model::Hop,
    from: &(String, String, String),
    to: &(String, String, String),
    steps: &mut Vec<StepDef>,
    hops: &mut Vec<HopDef>,
    notes: &mut Vec<String>,
) {
    let src = file.step(&h.from).expect("listed");
    if src.type_id == "Unique" {
        duplicate_route(file, h, from, to, steps, hops);
        return;
    }
    // Hop's hop to the error target is the error route.
    let when = Route::Error;
    let named = file.error_fields.iter().find(|e| e.source == h.from);
    let mut columns: Vec<(String, String)> = Vec::new();
    if let Some(n) = named {
        let timestamp_reason = hop_timestamp_error_description(src, n);
        for (name, expr) in [
            (&n.count, "1"),
            (&n.descriptions, ERROR_REASON),
            (&n.fields, "error_column"),
        ] {
            if let Some(name) = name {
                columns.push((
                    name.clone(),
                    if expr == ERROR_REASON {
                        timestamp_reason.clone().unwrap_or_else(|| expr.to_string())
                    } else {
                        expr.to_string()
                    },
                ));
            }
        }
    }
    if columns.is_empty() && named.and_then(|n| n.codes.as_ref()).is_none() {
        notes.push(format!(
            "{}: error rows go to {} with the columns error_step, error_column and error_reason",
            h.from, h.to
        ));
        hops.push(HopDef {
            from: from.1.clone(),
            to: to.0.clone(),
            when,
        });
        return;
    }
    // Hop's error fields, from ours. A Data validator's codes come
    // from the description of the validation that failed.
    let calc = format!("{} (error fields)", h.from);
    let codes = format!("{} (error codes)", h.from);
    let remove = format!("{} (error fields 2)", h.from);
    let mut map = None;
    if let Some(name) = named.and_then(|n| n.codes.clone()) {
        let known = error_codes(src);
        if src.type_id == "SelectValues" {
            // Hop SelectValues sends every routed error with SELECT001.
            columns.push((name, "'SELECT001'".into()));
        } else if known.is_empty() {
            notes.push(format!(
                "{}: Hop's error codes are not known; `{name}` is empty",
                h.from
            ));
            columns.push((name, "''".into()));
        } else {
            map = Some(StepDef {
                name: codes.clone(),
                kind: StepKind::Map {
                    column: ERROR_REASON.into(),
                    to: Some(name),
                    values: known,
                    default: None,
                },
                note: None,
            });
        }
    }
    let drop: Vec<String> = hoppin_engine::definition::ERROR_COLUMNS
        .iter()
        .filter(|c| !columns.iter().any(|(n, _)| n == *c))
        .map(|c| c.to_string())
        .collect();
    steps.push(StepDef {
        name: calc.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    });
    let mut last = calc.clone();
    if let Some(m) = map {
        steps.push(m);
        hops.push(HopDef {
            from: calc.clone(),
            to: codes.clone(),
            when: Route::Rows,
        });
        last = codes;
    }
    steps.push(StepDef {
        name: remove.clone(),
        kind: StepKind::Remove { columns: drop },
        note: None,
    });
    hops.push(HopDef {
        from: from.1.clone(),
        to: calc,
        when,
    });
    hops.push(HopDef {
        from: last,
        to: remove.clone(),
        when: Route::Rows,
    });
    hops.push(HopDef {
        from: remove,
        to: to.0.clone(),
        when: Route::Rows,
    });
}

/// The repeated rows of a `Unique`, with the error fields Hop adds to them.
fn duplicate_route(
    file: &HopFile,
    h: &crate::model::Hop,
    from: &(String, String, String),
    to: &(String, String, String),
    steps: &mut Vec<StepDef>,
    hops: &mut Vec<HopDef>,
) {
    let src = file.step(&h.from).expect("listed");
    let text = |v: &str| format!("'{}'", v.replace('\'', "''"));
    let compared: Vec<&str> = src
        .element
        .child("fields")
        .map(|f| {
            f.children_named("field")
                .filter_map(|f| f.text_of("name"))
                .collect()
        })
        .unwrap_or_default();
    let mut columns: Vec<(String, String)> = Vec::new();
    if let Some(n) = file.error_fields.iter().find(|e| e.source == h.from) {
        let description = src
            .element
            .text_of("error_description")
            .filter(|d| !d.is_empty())
            .map_or_else(|| "null".to_string(), text);
        for (name, value) in [
            (&n.count, "1".to_string()),
            (&n.descriptions, description),
            (&n.fields, text(&compared.join(","))),
            (&n.codes, "'UNR001'".to_string()),
        ] {
            if let Some(name) = name {
                columns.push((name.clone(), value));
            }
        }
    }
    let drop = format!("{} (error rows)", h.from);
    steps.push(StepDef {
        name: drop.clone(),
        kind: StepKind::Remove {
            columns: vec![crate::import_std::rows::REPEAT.to_string()],
        },
        note: None,
    });
    hops.push(HopDef {
        from: from.1.clone(),
        to: drop.clone(),
        when: Route::False,
    });
    let mut last = drop;
    if !columns.is_empty() {
        let fields = format!("{} (error fields)", h.from);
        steps.push(StepDef {
            name: fields.clone(),
            kind: StepKind::Calc { columns },
            note: None,
        });
        hops.push(HopDef {
            from: last,
            to: fields.clone(),
            when: Route::Rows,
        });
        last = fields;
    }
    hops.push(HopDef {
        from: last,
        to: to.0.clone(),
        when: Route::Rows,
    });
}

/// Steps whose rows Hop deals out in turn to the next transforms.
pub(super) fn dealt_out(
    file: &HopFile,
    spans: &Spans,
    notes: &mut Vec<String>,
) -> std::collections::BTreeSet<String> {
    let mut distribute = std::collections::BTreeSet::new();
    for s in &file.steps {
        let main_out = file
            .enabled_hops()
            .filter(|h| h.from == s.name)
            .filter(|h| {
                !file
                    .error_routes
                    .iter()
                    .any(|(a, b)| *a == h.from && *b == h.to)
            })
            .filter(|h| {
                s.type_id != "FilterRows"
                    || ![
                        s.element.text_of("send_false_to"),
                        s.element.text_of("send_true_to"),
                    ]
                    .contains(&Some(h.to.as_str()))
            })
            .count();
        if main_out > 1
            && s.type_id != "SwitchCase"
            && s.element.text_of("distribute").is_none_or(|d| d != "N")
            && let Some(span) = spans.get(s.name.as_str())
        {
            distribute.insert(span.2.clone());
            notes.push(format!(
                "{}: rows are dealt out in turn to the next transforms (Hop: distribute); write `send = \"copy\"` to send every row to each",
                s.name
            ));
        }
    }
    distribute
}

/// File names as the definition written next to the `.hpl` file needs them.
pub(super) fn local_paths(steps: &mut [StepDef], notes: &mut Vec<String>) {
    // Hop's current-folder variables: the definition is written next to the
    // .hpl file, and relative paths are relative to it.
    let here = |s: &str| {
        let mut s = s.to_string();
        for v in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Pipeline.Filename.Directory}",
        ] {
            s = s.replace(&format!("{v}/"), "").replace(v, ".");
        }
        // Java's temporary folder: the system's, as `${HOPPIN_TEMP}`.
        s.replace("${java.io.tmpdir}", "${HOPPIN_TEMP}")
    };
    for st in steps.iter_mut() {
        replace_text(&mut st.kind, &here);
    }
    // A password in an sftp:// file name stays out of the definition.
    let had_password = std::cell::Cell::new(false);
    let strip = |s: &str| match sftp_password(s) {
        Some(clean) => {
            had_password.set(true);
            clean
        }
        None => s.to_string(),
    };
    for st in steps.iter_mut() {
        replace_text(&mut st.kind, &strip);
    }
    if had_password.get() {
        notes.push(
            "an sftp:// file name had a password; it is not written to the file: set HOPPIN_SFTP_PASSWORD, or sign in with a key (HOPPIN_SFTP_KEY)".into(),
        );
    }
}

/// Whether the hops into `name` only order the run: a Table input that takes
/// no values from its rows, behind steps that cannot change what it reads.
fn only_orders(file: &HopFile, name: &str) -> bool {
    let Some(target) = file.step(name) else {
        return false;
    };
    let e = &target.element;
    if target.type_id != "TableInput"
        || e.text_of("lookup").is_some_and(|l| !l.trim().is_empty())
        || e.text_of("sql").is_none_or(|sql| sql.contains('?'))
    {
        return false;
    }
    let mut left = vec![name.to_string()];
    let mut seen = std::collections::HashSet::new();
    while let Some(next) = left.pop() {
        for h in file.enabled_hops().filter(|h| h.to == next) {
            if !seen.insert(h.from.clone()) {
                continue;
            }
            if !file.step(&h.from).is_some_and(|s| {
                matches!(
                    s.type_id.as_str(),
                    "RowGenerator"
                        | "DataGrid"
                        | "SystemInfo"
                        | "Dummy"
                        | "BlockUntilTransformsFinish"
                        | "BlockingTransform"
                        | "Neo4jCypherOutput"
                        | "Neo4jOutput"
                        | "Constant"
                )
            }) {
                return false;
            }
            left.push(h.from.clone());
        }
    }
    !seen.is_empty()
}
