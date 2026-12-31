//! Changes to the whole imported pipeline and helpers for its steps.

use super::*;

/// Hop's output transforms pass their rows on to the transforms after them;
/// Hoppin's outputs end a branch. The rows that reach an output also go
/// (copied) to the steps after it: the rows as they reached the Hop
/// transform, before the steps it became.
pub(super) fn pass_rows_on(
    steps: &[StepDef],
    hops: &mut Vec<HopDef>,
    distribute: &BTreeSet<String>,
    spans: &HashMap<&str, (String, String, String)>,
) {
    let writes = |n: &str| steps.iter().any(|d| d.name == n && d.kind.is_output());
    // Outputs after outputs: repeat until no hop starts at one.
    for _ in 0..steps.len() {
        let Some(i) = hops.iter().position(|h| writes(&h.from)) else {
            return;
        };
        let after = hops.remove(i);
        let first = spans
            .values()
            .find(|(_, _, last)| *last == after.from)
            .map_or(after.from.clone(), |(first, _, _)| first.clone());
        let before: Vec<HopDef> = hops.iter().filter(|g| g.to == first).cloned().collect();
        for g in before {
            if distribute.contains(&g.from) {
                // Dealt out in turn: the rows of the output are not all of
                // the rows; leave it to the definition check.
                hops.push(after.clone());
                return;
            }
            let hop = HopDef {
                from: g.from,
                to: after.to.clone(),
                when: g.when,
            };
            if !hops.contains(&hop) {
                hops.push(hop);
            }
        }
    }
}

/// A Hop transform whose rows go nowhere drops them; in Hoppin a branch
/// ends at an output or a step that may end it, so a `pass` step is added.
pub(super) fn end_branches(steps: &mut Vec<StepDef>, hops: &mut Vec<HopDef>) {
    let open: Vec<String> = steps
        .iter()
        .filter(|d| !d.kind.is_output() && !d.kind.may_end_branch())
        .filter(|d| {
            !hops
                .iter()
                .any(|h| h.from == d.name && matches!(h.when, Route::Rows | Route::True))
        })
        .filter(|d| !used_as_second_input(steps, &d.name))
        .map(|d| d.name.clone())
        .collect();
    for name in open {
        let end = named(&name, "end");
        hops.push(HopDef {
            from: name,
            to: end.clone(),
            when: Route::Rows,
        });
        steps.push(StepDef {
            name: end,
            kind: StepKind::Pass,
            note: None,
        });
    }
}

/// A step read as the other input of a join, lookup, append or diff.
pub(super) fn used_as_second_input(steps: &[StepDef], name: &str) -> bool {
    steps.iter().any(|d| match &d.kind {
        StepKind::Join { left, right, .. } => left == name || right == name,
        StepKind::Lookup { from, .. } => from == name,
        StepKind::Reliability(c) => c.second_input() == Some(name),
        StepKind::Append { head, tail, .. } => head == name || tail == name,
        StepKind::Diff {
            reference, compare, ..
        } => reference == name || compare == name,
        _ => false,
    })
}

/// Steps in the order rows flow; hops left out when they only say "in the
/// order written".
/// Where Hop drew a transform (`<GUI><xloc>`, `<yloc>`): the steps it
/// became are placed there for the web UI's editor, side by side when
/// there are several. Hop's icons are small, the editor's steps are cards
/// with names, so the canvas is spread out a little.
pub(super) fn place(s: &Step, made: &[StepDef], layout: &mut hoppin_engine::definition::Layout) {
    let Some(gui) = s.element.child("GUI") else {
        return;
    };
    let num = |k: &str| gui.text_of(k).and_then(|t| t.trim().parse::<i64>().ok());
    let (Some(x), Some(y)) = (num("xloc"), num("yloc")) else {
        return;
    };
    let (x, y) = (x * 2, y * 3 / 2);
    let main = made.iter().position(|d| d.name == s.name).unwrap_or(0) as i64;
    for (i, d) in made.iter().enumerate() {
        layout.push((d.name.clone(), (x + (i as i64 - main) * 256, y)));
    }
}

/// The room a card of the web UI's editor takes, with the counts under it.
const CARD: (f64, f64) = (200.0, 96.0);

/// Where cards would cover each other, spreads the whole drawing along one
/// axis, or both, so that the shape Hop showed stays as it was. Steps Hop
/// drew on the very same spot stay there.
pub(crate) fn spread(
    layout: &mut hoppin_engine::definition::Layout,
    notes: &mut [hoppin_engine::definition::CanvasNote],
) {
    // A drawing is never made more than three times as large again.
    const MOST: f64 = 3.0;
    let (mut fx, mut fy) = (1.0_f64, 1.0_f64);
    for (i, (_, a)) in layout.iter().enumerate() {
        for (_, b) in &layout[i + 1..] {
            let (dx, dy) = (a.0.abs_diff(b.0) as f64, a.1.abs_diff(b.1) as f64);
            if dx >= CARD.0 || dy >= CARD.1 || (dx == 0.0 && dy == 0.0) {
                continue;
            }
            let (x, y) = (CARD.0 / dx, CARD.1 / dy);
            if x <= y {
                fx = fx.max(x.min(MOST));
            } else {
                fy = fy.max(y.min(MOST));
            }
        }
    }
    if fx == 1.0 && fy == 1.0 {
        return;
    }
    let by = |v: i64, f: f64| (v as f64 * f).ceil() as i64;
    for (_, at) in layout.iter_mut() {
        *at = (by(at.0, fx), by(at.1, fy));
    }
    for note in notes {
        note.x = note.x.map(|v| by(v, fx));
        note.y = note.y.map(|v| by(v, fy));
    }
}

pub(super) fn tidy(mut imported: Imported) -> Result<Imported, String> {
    let def = &mut imported.definition;
    let order: Vec<String> = def
        .order()
        .map_err(|e| format!("cannot import: {e}"))?
        .iter()
        .map(|s| s.name.clone())
        .collect();
    def.steps
        .sort_by_key(|s| order.iter().position(|n| *n == s.name));
    let simple = def.hops.len() + 1 == def.steps.len()
        && def.steps.windows(2).all(|w| {
            def.hops
                .iter()
                .any(|h| h.from == w[0].name && h.to == w[1].name && h.when == Route::Rows)
        });
    if simple {
        def.hops.clear();
    }
    Ok(imported)
}

/// Inputs that read the files named in a field of their incoming rows
/// (Text file input "accept file names", Parquet file input), where those
/// rows come from a Get file names (through Select values or Dummy
/// transforms only) or a Generate rows with the name written in it: the
/// input reads the files itself, and the transforms that only named the
/// files are left out.
pub(super) fn fold_file_names(file: &HopFile, notes: &mut Vec<String>) -> HopFile {
    let mut out = file.clone();
    let incoming = |f: &HopFile, n: &str| -> Vec<String> {
        f.enabled_hops()
            .filter(|h| h.to == n)
            .map(|h| h.from.clone())
            .collect()
    };
    let outgoing = |f: &HopFile, n: &str| f.enabled_hops().filter(|h| h.from == n).count();
    for s in &file.steps {
        let e = &s.element;
        let field = match s.type_id.as_str() {
            "ParquetFileInput" => e.text_of("filename_field"),
            "AvroFileInput" => e.text_of("data_filename_field"),
            "TextFileInput" | "TextFileInput2" if yes(e, "accept_filenames") == Some(true) => {
                e.text_of("accept_field")
            }
            "JsonInput"
                if yes(e, "IsInFields") == Some(true)
                    && yes(e, "IsAFile") == Some(true)
                    && yes(e, "readurl") != Some(true) =>
            {
                e.text_of("valueField")
            }
            _ => None,
        };
        let Some(field) = field.map(str::trim).filter(|f| !f.is_empty()) else {
            continue;
        };
        // Walk up through pass-through transforms.
        let mut chain: Vec<String> = Vec::new();
        let mut cur = s.name.clone();
        let source = loop {
            let ins = incoming(&out, &cur);
            let [prev] = ins.as_slice() else {
                break None;
            };
            let Some(p) = out.step(prev) else { break None };
            if outgoing(&out, prev) != 1 {
                break None;
            }
            chain.push(prev.clone());
            match p.type_id.as_str() {
                "SelectValues" | "Dummy" => cur = prev.clone(),
                "GetFileNames" | "RowGenerator" if incoming(&out, prev).is_empty() => {
                    break names_from(p, field);
                }
                // Get variables fed by one Generate rows of one row (or
                // by nothing).
                "GetVariable" => {
                    let feeds = incoming(&out, prev);
                    match feeds.as_slice() {
                        [] => {}
                        [g] if out.step(g).is_some_and(|g| {
                            g.type_id == "RowGenerator"
                                && g.element.text_of("limit").map(str::trim) == Some("1")
                        }) && incoming(&out, g).is_empty()
                            && outgoing(&out, g) == 1 =>
                        {
                            chain.push(g.clone());
                        }
                        _ => break None,
                    }
                    break p
                        .element
                        .child("fields")
                        .and_then(|f| {
                            f.children_named("field")
                                .find(|x| x.text_of("name").map(str::trim) == Some(field))
                        })
                        .and_then(|x| x.text_of("variable"))
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty());
                }
                _ => break None,
            }
        };
        let Some(glob) = source else { continue };
        let descriptions: Vec<(String, String)> = chain
            .iter()
            .filter_map(|name| {
                let step = out.step(name)?;
                let text = step
                    .element
                    .raw_text_of("description")
                    .filter(|text| !text.trim().is_empty())?;
                Some((name.clone(), text.to_string()))
            })
            .collect();
        let Some(target) = out
            .steps
            .iter_mut()
            .find(|step| step.name == s.name)
            .map(|step| &mut step.element)
        else {
            continue;
        };
        if !descriptions.is_empty() {
            let mut description = target
                .raw_text_of("description")
                .unwrap_or_default()
                .to_string();
            for (name, text) in &descriptions {
                if !description.is_empty() {
                    description.push_str("\n\n");
                }
                description.push_str(&format!("{name}:\n{text}"));
            }
            if let Some(existing) = target
                .children
                .iter_mut()
                .find(|child| child.name == "description")
            {
                existing.text = description;
                existing.children.clear();
            } else {
                target.children.push(Element {
                    name: "description".into(),
                    text: description,
                    ..Element::default()
                });
            }
            notes.push(format!(
                "{}: descriptions from folded transforms were added to this step",
                s.name
            ));
        }
        target.children.retain(|c| {
            !matches!(
                c.name.as_str(),
                "file"
                    | "files"
                    | "accept_filenames"
                    | "filename_field"
                    | "data_filename_field"
                    | "hoppin_file"
                    | "IsInFields"
                    | "valueField"
            )
        });
        target.children.push(Element {
            name: "hoppin_file".into(),
            text: glob.clone(),
            children: Vec::new(),
            attrs: Vec::new(),
        });
        target.children.push(Element {
            name: "file".into(),
            text: String::new(),
            children: vec![Element {
                name: "name".into(),
                text: glob.clone(),
                children: Vec::new(),
                attrs: Vec::new(),
            }],
            attrs: Vec::new(),
        });
        out.steps.retain(|x| !chain.contains(&x.name));
        out.hops
            .retain(|h| !chain.contains(&h.from) && !chain.contains(&h.to));
        notes.push(format!(
            "{}: reads {glob} itself; the transforms that only named the files are left out ({})",
            s.name,
            chain.join(", ")
        ));
    }
    out
}

/// The files a Get file names (one folder or file, with a mask) or a
/// one-row Generate rows (`field` written in it) names, as a path with
/// `*` / `?`.
pub(super) fn names_from(p: &Step, field: &str) -> Option<String> {
    let e = &p.element;
    if p.type_id == "RowGenerator" {
        if e.text_of("limit").map(str::trim) != Some("1") {
            return None;
        }
        return e
            .child("fields")?
            .children_named("field")
            .find(|f| f.text_of("name").map(str::trim) == Some(field))
            .and_then(|f| f.text_of("nullif"))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
    }
    if field != "filename" || yes(e, "filefield") == Some(true) {
        return None;
    }
    let files: Vec<&Element> = e.children_named("file").collect();
    let [f] = files.as_slice() else { return None };
    let name = f.text_of("name").map(str::trim).filter(|n| !n.is_empty())?;
    let mask = f.text_of("filemask").map(str::trim).unwrap_or("");
    if f.text_of("exclude_filemask")
        .is_some_and(|m| !m.trim().is_empty())
        || f.text_of("include_subfolders")
            .is_some_and(|v| v.trim() == "Y")
    {
        return None;
    }
    if mask.is_empty() {
        // A file, or every file of a folder.
        let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
        return Some(if last.contains(['.', '*', '?']) {
            name.to_string()
        } else {
            format!("{}/*", name.trim_end_matches(['/', '\\']))
        });
    }
    let glob = crate::import_wf::regex_to_glob(mask)?;
    Some(format!("{}/{glob}", name.trim_end_matches(['/', '\\'])))
}

pub(super) fn yes(e: &Element, name: &str) -> Option<bool> {
    e.text_of(name).map(|v| matches!(v, "Y" | "y" | "true"))
}

pub(crate) fn named(name: &str, suffix: &str) -> String {
    if suffix.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({suffix})")
    }
}

pub(crate) fn file_name(e: &Element) -> Option<String> {
    let f = e.child("file")?;
    let name = f.text_of("name")?.to_string();
    let mut name = match f
        .text_of("extention")
        .or_else(|| f.text_of("extension"))
        .filter(|ext| !ext.is_empty())
    {
        Some(ext) => format!("{name}.{ext}"),
        None => name,
    };
    // Hop adds this to the names it compresses.
    if gzip_output(e) {
        name.push_str(".gz");
    }
    Some(name)
}

pub(super) fn gzip_output(e: &Element) -> bool {
    e.text_of("compression")
        .is_some_and(|c| c.eq_ignore_ascii_case("GZip"))
}

/// A `calc` that sets the same column twice (Hop applies its changes one
/// after another, such as two replacements in one field) becomes several
/// `calc` steps in a row.
pub(super) fn split_repeated(steps: Vec<StepDef>) -> Vec<StepDef> {
    let mut out = Vec::new();
    for st in steps {
        let StepKind::Calc { columns } = &st.kind else {
            out.push(st);
            continue;
        };
        let mut parts: Vec<Vec<(String, String)>> = vec![Vec::new()];
        for (k, v) in columns {
            if parts.last().expect("one").iter().any(|(p, _)| p == k) {
                parts.push(Vec::new());
            }
            parts.last_mut().expect("one").push((k.clone(), v.clone()));
        }
        if parts.len() == 1 {
            out.push(st);
            continue;
        }
        for (i, p) in parts.into_iter().enumerate() {
            out.push(StepDef {
                name: if i == 0 {
                    st.name.clone()
                } else {
                    named(&st.name, &(i + 1).to_string())
                },
                kind: StepKind::Calc { columns: p },
                note: if i == 0 { st.note.clone() } else { None },
            });
        }
    }
    out
}

/// Hop's type names → Hoppin types.
pub(crate) fn hop_type(t: &str, length: Option<&str>, precision: Option<&str>) -> Option<String> {
    Some(match t {
        "String" => "string".into(),
        "Integer" => "integer".into(),
        "Number" => "float".into(),
        "BigNumber" => match (
            length
                .and_then(|l| l.parse::<i32>().ok())
                .filter(|l| *l > 0),
            precision
                .and_then(|p| p.parse::<i32>().ok())
                .filter(|p| *p >= 0),
        ) {
            (Some(l), Some(p)) if l <= 38 && p <= l => format!("decimal({l},{p})"),
            _ => "decimal".into(),
        },
        "Boolean" => "boolean".into(),
        // Hoppin keeps UUIDs, IP addresses, JSON documents and vectors
        // (`[0.1,0.2]`, which pgvector and others accept as text) as text.
        "UUID" | "Internet Address" | "JSON" | "Vector" => "string".into(),
        "Date" => "date".into(),
        "Timestamp" => "timestamp".into(),
        _ => return None,
    })
}

/// Fields that a step without an incoming hop (an input) declares with
/// Hop type Integer.
pub(super) fn integer_fields(file: &HopFile) -> std::collections::BTreeSet<String> {
    input_fields(file, "Integer")
}

/// As `integer_fields`, for BigNumber.
pub(super) fn bignumber_fields(file: &HopFile) -> std::collections::BTreeSet<String> {
    input_fields(file, "BigNumber")
}

fn input_fields(file: &HopFile, hop_type: &str) -> std::collections::BTreeSet<String> {
    let fed: HashSet<&str> = file.enabled_hops().map(|h| h.to.as_str()).collect();
    let mut out = std::collections::BTreeSet::new();
    for s in file.steps.iter().filter(|s| !fed.contains(s.name.as_str())) {
        for f in s
            .element
            .child("fields")
            .map(|f| f.children_named("field"))
            .into_iter()
            .flatten()
        {
            if f.text_of("type").map(str::trim) == Some(hop_type)
                && let Some(n) = f.text_of("name")
            {
                out.insert(n.trim().to_string());
            }
        }
    }
    out
}

/// The Hop type a field is declared with in the pipeline, for the names that
/// every declaration agrees on. Fields nothing declares (table columns) are
/// absent.
pub(super) fn declared_types(file: &HopFile) -> HopTypes {
    fn walk(e: &Element, out: &mut std::collections::HashMap<String, Option<String>>) {
        let name = ["name", "field_name", "rename", "valuename"]
            .iter()
            .find_map(|k| e.text_of(k).map(str::trim).filter(|n| !n.is_empty()));
        let ty = ["type", "value_type"]
            .iter()
            .find_map(|k| e.text_of(k).map(str::trim));
        if let (Some(name), Some(ty)) = (name, ty) {
            // Formula writes its types as numbers.
            let ty = match ty {
                "1" => "Number",
                "2" => "String",
                "3" => "Date",
                "4" => "Boolean",
                "5" => "Integer",
                "6" => "BigNumber",
                "9" => "Timestamp",
                other => other,
            };
            if matches!(
                ty,
                "String" | "Integer" | "Number" | "BigNumber" | "Boolean" | "Date" | "Timestamp"
            ) {
                let seen = out.entry(name.to_string()).or_insert(Some(ty.to_string()));
                if seen.as_deref() != Some(ty) {
                    *seen = None;
                }
            }
        }
        for child in &e.children {
            walk(child, out);
        }
    }
    let mut out = std::collections::HashMap::new();
    for s in &file.steps {
        walk(&s.element, &mut out);
        // Fields whose type the transform fixes without writing it.
        let added: Vec<(Option<&str>, &str)> = match s.type_id.as_str() {
            "Sequence" => vec![(s.element.text_of("valuename"), "Integer")],
            "StringOperations" => s
                .element
                .child("fields")
                .into_iter()
                .flat_map(|f| f.children_named("field"))
                .map(|f| (f.text_of("out_stream_name"), "String"))
                .collect(),
            _ => Vec::new(),
        };
        for (name, ty) in added {
            if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
                let seen = out.entry(name.to_string()).or_insert(Some(ty.to_string()));
                if seen.as_deref() != Some(ty) {
                    *seen = None;
                }
            }
        }
    }
    out.into_iter().filter_map(|(n, t)| Some((n, t?))).collect()
}

/// Fields declared as JSON or UUID anywhere in the pipeline, by name.
pub(super) fn typed_fields(file: &HopFile) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for s in &file.steps {
        for f in s
            .element
            .child("fields")
            .into_iter()
            .flat_map(|f| f.children_named("field"))
        {
            if let (Some(n), Some(t @ ("JSON" | "UUID" | "Boolean"))) =
                (f.text_of("name"), f.text_of("type").map(str::trim))
            {
                out.insert(n.trim().to_string(), t.to_string());
            }
        }
    }
    out
}
