//! Select values, joins, mappings and executors.

use super::*;

pub(super) fn select_values(
    s: &Step,
    notes: &mut Vec<String>,
    carried: Option<&super::formats::Formats>,
    types: &std::collections::HashMap<String, String>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut out = Vec::new();
    let fields_el = e.child("fields");
    let mut select = Vec::new();
    let mut selected_fields = Vec::new();
    let mut rename = Vec::new();
    let mut remove = Vec::new();
    let mut casts = Vec::new();
    let mut dates = Vec::new();
    let mut unspecified = false;
    if let Some(fe) = fields_el {
        unspecified = yes(fe, "select_unspecified").unwrap_or(false);
        for f in fe.children_named("field") {
            let name = f
                .text_of("name")
                .ok_or("a field without a name")?
                .to_string();
            let target = f
                .text_of("rename")
                .filter(|r| *r != name)
                .map(str::to_string);
            if let Some(r) = &target {
                rename.push((name.clone(), r.clone()));
            }
            selected_fields.push((name.clone(), target));
            if f.text_of("length").is_some_and(|l| l != "-2" && l != "-1") {
                notes.push(format!("{}: field lengths are not applied", s.name));
            }
            select.push(name);
        }
        for r in fe.children_named("remove") {
            if let Some(n) = r.text_of("name") {
                remove.push(n.to_string());
            }
        }
        for m in fe.children_named("meta") {
            let name = m
                .text_of("rename")
                .or_else(|| m.text_of("name"))
                .ok_or("a type change without a name")?;
            // The meta tab can rename a field too.
            if let (Some(from), Some(to)) = (m.text_of("name"), m.text_of("rename"))
                && from != to
                && !to.trim().is_empty()
                && !rename.iter().any(|(_, t)| t == to)
            {
                rename.push((from.to_string(), to.to_string()));
            }
            // "None" keeps the type the field already has.
            if let Some(t) = m.text_of("type").filter(|t| *t != "None") {
                let ty = hop_type(t, m.text_of("length"), m.text_of("precision"))
                    .ok_or_else(|| format!("type {t} is not supported"))?;
                // Hop writes a Boolean as Y / N and counts it as 1 / 0.
                let source = m.text_of("name").unwrap_or(name);
                if types.get(source).is_some_and(|x| x == "Boolean")
                    && matches!(t, "String" | "Integer")
                    && m.text_of("conversion_mask").is_none_or(str::is_empty)
                {
                    let v = column(name);
                    let (yes, no) = if t == "String" {
                        ("'Y'", "'N'")
                    } else {
                        ("1", "0")
                    };
                    dates.push((
                        name.to_string(),
                        format!("if({v} is null, null, if({v}, {yes}, {no}))"),
                    ));
                    continue;
                }
                if t == "Boolean" {
                    dates.push((
                        name.to_string(),
                        format!("hop_to_boolean({})", column(name)),
                    ));
                    continue;
                }
                // A vector: written the way Hop does ([1.0,2.0]).
                if t == "Vector" {
                    dates.push((name.to_string(), format!("vector_text({})", column(name))));
                    continue;
                }
                // To text without a mask: written in the format the value
                // already has.
                if t == "String" && m.text_of("conversion_mask").is_none() {
                    let source = fe
                        .children_named("field")
                        .find(|f| f.text_of("rename") == Some(name))
                        .and_then(|f| f.text_of("name"))
                        .or_else(|| m.text_of("name"))
                        .unwrap_or(name);
                    if let Some(c) = carried
                        .and_then(|all| all.get(source))
                        .filter(|c| !c.mask.is_empty() || c.number)
                    {
                        let mask = if c.mask.is_empty() {
                            "0.0###################"
                        } else {
                            &c.mask
                        };
                        dates.push((
                            name.to_string(),
                            format!(
                                "hop_to_string({}, '{}')",
                                column(name),
                                mask.replace('\'', "''")
                            ),
                        ));
                        continue;
                    }
                }
                // Text to a date with a format mask: read with that pattern.
                if let ("Date" | "Timestamp", Some(mask)) = (t, m.text_of("conversion_mask"))
                    && hoppin_engine::funcs::check_date_pattern(mask).is_ok()
                {
                    let timed = t == "Timestamp" || mask.contains(['H', 'm', 's']);
                    if t == "Timestamp" {
                        notes.push(format!("{}: JDBC timestamps with ordinary one- or two-digit fields are accepted before the mask; Java overflow normalization, unusual numeric fields and time-zone behavior may differ", s.name));
                    }
                    dates.push((
                        name.to_string(),
                        format!(
                            "{}({}, '{}')",
                            if t == "Timestamp" {
                                "hop_to_timestamp"
                            } else if timed {
                                "hop_to_datetime"
                            } else {
                                "hop_to_date"
                            },
                            column(name),
                            mask.replace('\'', "''")
                        ),
                    ));
                    continue;
                }
                // Text with grouped digits (`1,234.50`) read as a number.
                if matches!(t, "Number" | "BigNumber" | "Integer")
                    && m.text_of("conversion_mask")
                        .is_some_and(|mask| mask.contains(','))
                {
                    let number = format!("to_number({})", column(name));
                    let value = match t {
                        "Number" => format!("to_float({number})"),
                        "Integer" => format!("to_integer({number})"),
                        _ => number,
                    };
                    dates.push((name.to_string(), value));
                    continue;
                }
                // A number written with a mask (`#,##0.00`, `000000`). Hop
                // rounds half to even unless the step says otherwise.
                let symbols = m
                    .raw_text_of("decimal_symbol")
                    .is_none_or(|s| s.is_empty() || s == ".")
                    && m.raw_text_of("grouping_symbol")
                        .is_none_or(|s| s.is_empty() || s == ",");
                if t == "String"
                    && symbols
                    && m.text_of("roundingType").unwrap_or("half_even") == "half_even"
                    && let Some(mask) = m.text_of("conversion_mask")
                    && mask.contains(['#', '0'])
                    && hoppin_engine::supports_hop_number_mask(mask)
                {
                    dates.push((
                        name.to_string(),
                        format!("hop_to_string({}, '{mask}')", column(name)),
                    ));
                    continue;
                }
                // A number to text with fixed decimals (`#.0`, `0.00`):
                // round as Hop's rounding type says, then write it.
                // The positive pattern only (`0.0;-0.0`); `0` or `#` alone
                // is a whole number.
                let places = m
                    .text_of("conversion_mask")
                    .filter(|_| t == "String")
                    .map(|mask| mask.split(';').next().unwrap_or(mask))
                    .and_then(|mask| {
                        let (int, frac) = mask.split_once('.').unwrap_or((mask, ""));
                        let ok = !int.is_empty()
                            && int.chars().all(|c| "#0".contains(c))
                            && (mask.contains('.') != frac.is_empty())
                            && frac.chars().all(|c| c == '0');
                        ok.then_some(frac.len())
                    });
                let func = match m.text_of("roundingType").unwrap_or("half_even") {
                    "half_even" => Some("round_half_even"),
                    "half_up" => Some("round"),
                    "up" => Some("round_up"),
                    "down" => Some("round_down"),
                    _ => None,
                };
                if let (Some(n), Some(func)) = (places, func) {
                    dates.push((
                        name.to_string(),
                        // With exactly n decimals, as Hop writes them (60.0).
                        format!("to_text({func}({}, {n}), {n})", column(name)),
                    ));
                    continue;
                }
                // A date written as text in the mask's pattern (numbers keep
                // their text).
                if t == "String"
                    && let Some(mask) = m.text_of("conversion_mask")
                    && mask.contains([
                        'y', 'M', 'd', 'D', 'E', 'u', 'H', 'h', 'k', 'K', 'a', 'm', 's',
                    ])
                    && hoppin_engine::funcs::check_date_pattern(mask).is_ok()
                {
                    dates.push((
                        name.to_string(),
                        format!(
                            "hop_to_string({}, '{}')",
                            column(name),
                            mask.replace('\'', "''")
                        ),
                    ));
                    continue;
                }
                // Hop rounds a Number to an Integer and cuts a BigNumber.
                if t == "Integer" && m.text_of("conversion_mask").is_none() {
                    dates.push((
                        name.to_string(),
                        format!("hop_to_integer({})", column(name)),
                    ));
                    continue;
                }
                if m.text_of("conversion_mask").is_some() {
                    notes.push(format!(
                        "{}: format masks of type changes are not applied ({name})",
                        s.name
                    ));
                }
                // Hop's length and precision describe a BigNumber; they do
                // not change its value.
                let ty = if t == "BigNumber" {
                    "decimal".to_string()
                } else {
                    ty
                };
                casts.push((name.to_string(), parse_type(&ty)?));
            }
        }
    }
    let mut push = |suffix: &str, kind: StepKind| {
        out.push(StepDef {
            name: named(&s.name, suffix),
            kind,
            note: None,
        });
    };
    let copies = !unspecified
        && select
            .iter()
            .enumerate()
            .any(|(i, n)| select[..i].contains(n));
    if copies {
        // A copy writes its target before the final select. Refuse collisions
        // that would overwrite another selected source or duplicate a name.
        let mut output_names = std::collections::BTreeSet::new();
        for (name, target) in &selected_fields {
            let output = target.as_ref().unwrap_or(name);
            if !output_names.insert(output) {
                return Err(format!(
                    "selecting multiple fields as `{output}` is not supported"
                ));
            }
            if target
                .as_ref()
                .is_some_and(|target| select.contains(target))
            {
                return Err(format!(
                    "copy target `{output}` would overwrite a selected source field"
                ));
            }
        }
        // A field selected more than once (each time under another name):
        // copy it with `calc`, then select the new names.
        let mut targets = Vec::new();
        let mut calc = Vec::new();
        for (name, target) in &selected_fields {
            if let Some(target) = target {
                calc.push((target.clone(), column(name)));
                targets.push(target.clone());
                // Field renames are handled by the copy; keep metadata renames.
                if let Some(i) = rename
                    .iter()
                    .position(|(from, to)| from == name && to == target)
                {
                    rename.remove(i);
                }
            } else {
                targets.push(name.clone());
            }
        }
        push("copies", StepKind::Calc { columns: calc });
        push(
            "select",
            StepKind::Select {
                columns: targets,
                keep_unspecified: false,
            },
        );
    } else if !select.is_empty() {
        push(
            "",
            StepKind::Select {
                columns: select,
                keep_unspecified: unspecified,
            },
        );
    }
    if !remove.is_empty() {
        push("remove", StepKind::Remove { columns: remove });
    }
    if !rename.is_empty() {
        push("rename", StepKind::Rename { columns: rename });
    }
    if !casts.is_empty() {
        push("types", StepKind::Cast { columns: casts });
    }
    if !dates.is_empty() {
        push("dates", StepKind::Calc { columns: dates });
    }
    // Give the first step the transform's own name.
    if let Some(first) = out.first_mut() {
        first.name = s.name.clone();
    }
    if out.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        });
    }
    Ok(out)
}

/// A Hop condition (`<condition>`) → a Hoppin condition expression.
/// Hop's Join rows: every row of one input with every row of the other
/// (`join` with `how = "cross"`), then the optional condition as a filter.
pub(super) fn join_rows(s: &Step, db: &DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut inputs = db.incoming.get(&s.name).cloned().unwrap_or_default();
    if inputs.len() < 2 {
        return Err(format!(
            "joins {} input(s); Join rows needs at least two",
            inputs.len()
        ));
    }
    // The main step's rows come first.
    let main = e.text_of("main").map(str::trim).filter(|m| !m.is_empty());
    if let Some(m) = main
        && let Some(i) = inputs.iter().position(|x| x == m)
    {
        let m = inputs.remove(i);
        inputs.insert(0, m);
    }
    let condition = match e.child("compare").and_then(|c| c.child("condition")) {
        Some(c)
            if c.text_of("leftvalue").is_some()
                || c.text_of("function") == Some("TRUE")
                || c.child("conditions")
                    .is_some_and(|l| !l.children.is_empty()) =>
        {
            Some(condition(c)?)
        }
        _ => None,
    };
    // Two inputs: one join; more: a chain, each adding the next input.
    let mut out = Vec::new();
    let mut left = inputs[0].clone();
    let last = inputs.len() - 1;
    for (i, right) in inputs.iter().enumerate().skip(1) {
        let name = if i < last {
            format!("{} (pairs {i})", s.name)
        } else if condition.is_some() {
            format!("{} (pairs)", s.name)
        } else {
            s.name.clone()
        };
        out.push(StepDef {
            name: name.clone(),
            kind: StepKind::Join {
                left: left.clone(),
                right: right.clone(),
                keys: Vec::new(),
                right_keys: Vec::new(),
                how: "cross".into(),
                memory: None,
            },
            note: None,
        });
        left = name;
    }
    if let Some(condition) = condition {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Filter { condition },
            note: None,
        });
    }
    Ok(out)
}

/// A CSV / text input; without a header row, Hop names the columns after
/// its fields, so a `rename` follows (`column_1` → the first field).
pub(super) fn with_field_names(
    s: &Step,
    kind: StepKind,
    csv_fields: bool,
) -> Result<Vec<StepDef>, String> {
    let no_header = matches!(
        kind,
        StepKind::CsvInput {
            header: Some(false),
            ..
        }
    );
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }];
    if csv_fields {
        let names: Vec<String> = s
            .element
            .child("fields")
            .map(|f| {
                f.children_named("field")
                    .map(|field| {
                        field
                            .text_of("name")
                            .map(|name| name.trim().trim_start_matches('\u{feff}').to_string())
                            .ok_or("a CSV field has no name")
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        if unique.len() != names.len() {
            return Err("duplicate CSV field names are not supported yet".into());
        }
        if !names.is_empty() {
            out.push(StepDef {
                name: named(&s.name, "fields"),
                kind: StepKind::CsvFields {
                    columns: names,
                    header: !no_header,
                },
                note: None,
            });
        }
    } else if no_header {
        let columns: Vec<(String, String)> = s
            .element
            .child("fields")
            .map(|f| f.children_named("field").collect::<Vec<_>>())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let n = f.text_of("name")?.trim().trim_start_matches('\u{feff}');
                (!n.is_empty()).then(|| (format!("column_{}", i + 1), n.to_string()))
            })
            .collect();
        if !columns.is_empty() {
            out.push(StepDef {
                name: named(&s.name, "field names"),
                kind: StepKind::Rename { columns },
                note: None,
            });
        }
    }
    let trims: Vec<(String, String)> = s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| {
            let n = f.text_of("name")?.trim().trim_start_matches('\u{feff}');
            let mut expr = column(n);
            if let Some(func) = match f.text_of("trim_type").map(str::trim) {
                Some("left") => Some("ltrim"),
                Some("right") => Some("rtrim"),
                Some("both") => Some("trim"),
                _ => None,
            } {
                expr = format!("{func}({expr})");
            }
            // A vector field: Hop writes it back as floats ([1.0,2.0]).
            if f.text_of("type").map(str::trim) == Some("Vector") {
                expr = format!("vector_text({expr})");
            }
            (!n.is_empty() && expr != column(n)).then(|| (n.to_string(), expr))
        })
        .collect();
    if !trims.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "trim"),
            kind: StepKind::Calc { columns: trims },
            note: None,
        });
    }
    Ok(out)
}

/// Simple mapping: the sub-pipeline's transforms between its Mapping input
/// and Mapping output, placed inline (a straight line of transforms only),
/// with renames for the mapped field names.
pub(super) fn simple_mapping(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let file = e
        .text_of("filename")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("no sub-pipeline file is set")?;
    let path = db
        .project
        .resolve_path(file, db.folder)
        .ok_or_else(|| format!("the sub-pipeline {file} uses a variable without a value"))?;
    let canonical = hoppin_core::paths::canonicalize(&path)
        .map_err(|err| format!("sub-pipeline {}: {err}", path.display()))?;
    if db.mapping_paths.contains(&canonical) {
        return Err(format!(
            "sub-pipeline {}: recursive Simple mapping",
            path.display()
        ));
    }
    let child =
        HopFile::read(&path).map_err(|err| format!("sub-pipeline {}: {err}", path.display()))?;
    let maps = e.child("mappings");
    let side = |k: &str| -> Vec<&Element> {
        maps.and_then(|m| m.child(k))
            .map(|x| x.children_named("mapping").collect())
            .unwrap_or_default()
    };
    let (inputs, outputs) = (side("input"), side("output"));
    if inputs.len() > 1 || outputs.len() > 1 {
        return Err("several input or output mappings; one of each for now".into());
    }
    if maps
        .and_then(|m| m.child("parameters"))
        .is_some_and(|p| p.children_named("variablemapping").next().is_some())
    {
        return Err("passes parameters to the sub-pipeline; not supported yet".into());
    }
    let pairs = |m: Option<&&Element>| -> Vec<(String, String)> {
        m.map(|m| {
            m.children_named("connector")
                .filter_map(|c| {
                    let p = c.text_of("parent")?.trim().to_string();
                    let k = c.text_of("child")?.trim().to_string();
                    (!p.is_empty() && !k.is_empty() && p != k).then_some((p, k))
                })
                .collect()
        })
        .unwrap_or_default()
    };
    // The straight line from Mapping input to Mapping output.
    let hops: Vec<_> = child.enabled_hops().collect();
    let start = child
        .steps
        .iter()
        .filter(|x| x.type_id == "MappingInput")
        .collect::<Vec<_>>();
    let [start] = start.as_slice() else {
        return Err(format!("sub-pipeline {file}: one Mapping input is needed"));
    };
    let mut line = Vec::new();
    let mut at = start.name.clone();
    loop {
        let next: Vec<_> = hops.iter().filter(|h| h.from == at).collect();
        let [h] = next.as_slice() else {
            return Err(format!(
                "sub-pipeline {file}: `{at}` sends rows to {} transforms; only a straight line of transforms is placed inline",
                next.len()
            ));
        };
        if hops.iter().filter(|x| x.to == h.to).count() > 1 {
            return Err(format!(
                "sub-pipeline {file}: `{}` reads from several transforms; only a straight line is placed inline",
                h.to
            ));
        }
        let t = child.step(&h.to).ok_or("a hop to a missing transform")?;
        if t.type_id == "MappingOutput" {
            break;
        }
        if line.len() > child.steps.len() {
            return Err(format!("sub-pipeline {file}: the hops go round in a loop"));
        }
        line.push(t);
        at = t.name.clone();
    }
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut sub = DbCtx {
        project: db.project,
        folder: &folder,
        urls: std::mem::take(&mut db.urls),
        connection_variables: db.connection_variables.clone(),
        fed: hops.iter().map(|h| h.to.clone()).collect(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: db.pipeline_name.clone(),
        integer_fields: db.integer_fields.clone(),
        bignumber_fields: db.bignumber_fields.clone(),
        typed_fields: db.typed_fields.clone(),
        declared: db.declared.clone(),
        mapping_paths: {
            let mut paths = db.mapping_paths.clone();
            paths.push(canonical);
            paths
        },
    };
    let mut out = Vec::new();
    let into = pairs(inputs.first());
    if !into.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "input names"),
            kind: StepKind::Rename {
                columns: into.clone(),
            },
            note: None,
        });
    }
    let mut problems = Vec::new();
    for t in line {
        let mut child_notes = Vec::new();
        match step(t, &mut child_notes, &mut sub) {
            Ok(v) => out.extend(v.into_iter().map(|mut d| {
                d.name = format!("{} / {}", s.name, d.name);
                d
            })),
            Err(err) => problems.push(format!("{} ({}): {err}", t.name, t.type_id)),
        }
        notes.extend(child_notes.into_iter().map(|n| format!("{} / {n}", s.name)));
    }
    db.urls = sub.urls;
    if !problems.is_empty() {
        return Err(format!("in sub-pipeline {file}: {}", problems.join("; ")));
    }
    let mut back: Vec<(String, String)> = pairs(outputs.first())
        .into_iter()
        .map(|(p, k)| (k, p))
        .collect();
    let rename_back = inputs.first().is_some_and(|m| {
        m.text_of("rename_on_output")
            .is_some_and(|v| v.trim() == "Y")
    });
    if rename_back {
        for (p, k) in into {
            if !back.iter().any(|(from, _)| *from == k) {
                back.push((k, p));
            }
        }
    }
    if !back.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "output names"),
            kind: StepKind::Rename { columns: back },
            note: None,
        });
    }
    if out.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        });
    }
    notes.push(format!(
        "{}: the sub-pipeline {file} is placed inline",
        s.name
    ));
    for p in &child.parameters {
        if let Some(d) = p.default.as_deref().filter(|d| !d.is_empty()) {
            notes.push(format!(
                "{}: the sub-pipeline's parameter {} (default {d}) is now this pipeline's ${{{}}}; give it that default here if it has none",
                s.name, p.name, p.name
            ));
        }
    }
    Ok(out)
}

/// Pipeline executor and Workflow executor (one row per run) as
/// `run-each`.
pub(super) fn executor(
    s: &Step,
    project: &Project,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let text = |k: &str| e.text_of(k).map(str::trim).filter(|t| !t.is_empty());
    let file_column = if text("filenameInField").is_some_and(|t| t.eq_ignore_ascii_case("y")) {
        Some(
            text("filenameField")
                .ok_or("takes the file name from a field, but names no field")?
                .to_string(),
        )
    } else {
        None
    };
    let file = match &file_column {
        Some(_) => "",
        None => text("filename").ok_or("no file is set")?,
    };
    if text("group_time").is_some_and(|g| g != "0") {
        return Err("runs once per time window; not supported yet".into());
    }
    let group_size = match text("group_size") {
        None | Some("1") => None,
        Some(g) => Some(
            g.parse::<usize>()
                .map_err(|_| format!("the group size `{g}` is not a number of rows"))?,
        ),
    };
    let group: Vec<String> = text("group_field")
        .map(|g| vec![g.to_string()])
        .unwrap_or_default();
    let mut params = Vec::new();
    let mut values = Vec::new();
    for m in e
        .child("parameters")
        .map(|p| p.children_named("variablemapping").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let Some(var) = m
            .text_of("variable")
            .map(str::trim)
            .filter(|v| !v.is_empty())
        else {
            continue;
        };
        match (
            m.text_of("field").map(str::trim).filter(|v| !v.is_empty()),
            m.text_of("input").map(str::trim),
        ) {
            (Some(f), _) => params.push((var.to_string(), f.to_string())),
            (None, v) => values.push((var.to_string(), v.unwrap_or("").to_string())),
        }
    }
    if e.child("parameters")
        .and_then(|p| p.text_of("inherit_all_vars"))
        .is_some_and(|t| t.trim() == "N")
    {
        note("\"inherit all variables\" is off in Hop; Hoppin still passes this pipeline's values for the names the child uses".into());
    }
    let (mut result, mut errors) = (None, None);
    // The rows the child hands back, typed as Hop lists them.
    let mut results = Vec::new();
    if text("result_rows_target_transform").is_some() {
        for f in e.children_named("result_rows_field") {
            let Some(n) = f.text_of("name").map(str::trim).filter(|n| !n.is_empty()) else {
                continue;
            };
            let ty = hop_type(f.text_of("type").unwrap_or("String"), None, None)
                .unwrap_or_else(|| "string".into());
            results.push((n.to_string(), parse_type(&ty)?));
        }
        if results.is_empty() {
            note("no result field is listed, so no result rows are sent on".into());
        }
    }
    if !results.is_empty() {
        if text("execution_result_target_transform").is_some() {
            note("the execution results are not sent on; only the child's result rows".into());
        }
    } else if text("execution_result_target_transform").is_some() {
        result = Some(
            text("execution_result_field")
                .unwrap_or("ExecutionResult")
                .to_string(),
        );
        errors = Some(
            text("execution_errors_field")
                .unwrap_or("ExecutionNrErrors")
                .to_string(),
        );
        note(format!(
            "the execution results come as columns {} and {} added to the input rows; other result fields (time, line counts, log) are not produced",
            result.as_deref().unwrap_or_default(),
            errors.as_deref().unwrap_or_default()
        ));
    }
    if results.is_empty()
        && (text("result_files_target_transform").is_some()
            || text("executors_output_transform").is_some())
    {
        note("the child's result files are not passed back; its target transforms get the input rows".into());
    }
    if (group_size.is_some() || !group.is_empty()) && results.is_empty() {
        note(
            "each group's input rows go on (with the outcome columns), not one row per run".into(),
        );
    }
    if text("run_configuration").is_some_and(|r| !project.runs_locally(r)) {
        note("the run configuration is not carried over; the child runs locally".into());
    }
    let child = if file_column.is_some() {
        note(format!(
            "runs the files named in `{}`; import each of them too (hoppin hop import)",
            file_column.as_deref().unwrap_or_default()
        ));
        String::new()
    } else {
        let child = crate::import_wf::imported_name(file);
        let short = |f: &str| f.rsplit(['/', '\\']).next().unwrap_or(f).to_string();
        note(format!(
            "runs {}: import {} too (hoppin hop import)",
            short(&child),
            short(file)
        ));
        child
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::RunEach(Box::new(hoppin_engine::run_each::RunEachOptions {
            file: child,
            file_column,
            params,
            values,
            result,
            errors,
            group,
            group_size,
            results,
            ..Default::default()
        })),
        note: None,
    }])
}
