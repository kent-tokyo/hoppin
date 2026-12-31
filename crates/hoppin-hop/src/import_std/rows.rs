//! Transforms that sort, group, join and route rows.

use super::*;

/// Get rows from result: the rows the pipeline before handed on, then a
/// `cast` for typed fields (the rows arrive as text).
pub(super) fn from_result(s: &Step) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in fields(&s.element) {
        // An Injector field without a name gives nothing.
        let name = match txt(f, "name") {
            Some(n) => n,
            None if s.type_id == "Injector" => continue,
            None => return Err("a field without a name".into()),
        };
        if let Some(t) = txt(f, "type").filter(|t| *t != "String" && *t != "None") {
            let ty = hop_type(t, txt(f, "length"), txt(f, "precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(&ty)?,
            ));
        }
        columns.push(name.to_string());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::FromResult { columns },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

pub(super) fn sort_rows(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut columns = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut ignore_case = Vec::new();
    // A column listed twice keeps its first place, and Hop compares it the
    // way the last entry says.
    let mut sort_fields = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a sort field without a name")?;
        match sort_fields.iter_mut().find(|(n, _)| *n == name) {
            Some(entry) => entry.1 = f,
            None => sort_fields.push((name, f)),
        }
    }
    for (name, f) in sort_fields {
        names.push(name.to_string());
        let mut column = name.to_string();
        if txt(f, "ascending").is_some_and(|a| a == "N") {
            column.push_str(" desc");
        }
        if txt(f, "case_sensitive").is_some_and(|c| c == "N") {
            column.push_str(" ignore-case");
            ignore_case.push(name.to_string());
        }
        columns.push(column);
        if flag(f, "collator_enabled") {
            notes.push(format!(
                "{}: `{name}` is sorted by character code (no collator)",
                s.name
            ));
        }
    }
    if columns.is_empty() {
        return Err("no sort fields".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Sort {
            columns,
            memory: None,
        },
        note: None,
    }];
    if flag(e, "unique_rows") {
        if !ignore_case.is_empty() {
            notes.push(format!("{}: case-insensitive unique comparison supports ASCII text only; non-ASCII values cause an error", s.name));
        }
        out.push(StepDef {
            name: named(&s.name, "unique"),
            kind: StepKind::UniqueConsecutive {
                columns: names,
                count: None,
                ignore_case,
            },
            note: None,
        });
    }
    Ok(out)
}

pub(crate) fn group_by(
    s: &Step,
    ints: &std::collections::BTreeSet<String>,
    bignumbers: &std::collections::BTreeSet<String>,
    notes: &mut Vec<String>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let all_rows = flag(e, "all_rows");
    let ignore_field = if flag(e, "ignore_aggregate") {
        Some(
            txt(e, "field_ignore")
                .ok_or("ignored aggregation needs a boolean field")?
                .to_string(),
        )
    } else {
        None
    };
    if !all_rows && flag(e, "add_linenr") {
        return Err("adding a line number per group is not supported yet".into());
    }
    let group: Vec<String> = e
        .child("group")
        .map(|g| {
            g.children_named("field")
                .filter_map(|f| txt(f, "name").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut aggregates = Vec::new();
    let mut whole = Vec::new();
    for f in fields(e) {
        let name = txt(f, "aggregate").ok_or("an aggregate without a name")?;
        let ty = txt(f, "type").unwrap_or("");
        if ignore_field.is_some()
            && ![
                "SUM",
                "AVERAGE",
                "MIN",
                "MAX",
                "COUNT_ALL",
                "COUNT_ANY",
                "FIRST",
                "LAST",
                "FIRST_INCL_NULL",
                "LAST_INCL_NULL",
                "STD_DEV",
                "STD_DEV_SAMPLE",
            ]
            .contains(&ty)
        {
            return Err(format!(
                "aggregate `{name}`: {ty} with ignored rows is not supported yet"
            ));
        }
        let subject = || {
            txt(f, "subject")
                .map(column_arg)
                .ok_or_else(|| format!("aggregate `{name}` ({ty}) has no subject field"))
        };
        let a = match ty {
            "SUM" => format!("sum({})", subject()?),
            "AVERAGE" => {
                if txt(f, "subject").is_some_and(|c| ints.contains(c)) {
                    whole.push((
                        name.to_string(),
                        format!("to_integer(round_down({}, 0))", column(name)),
                    ));
                }
                // Hop rounds a BigNumber average to the sum's places.
                let func = if txt(f, "subject").is_some_and(|c| bignumbers.contains(c)) {
                    "avg_hop"
                } else {
                    "avg"
                };
                format!("{func}({})", subject()?)
            }
            "MEDIAN" => {
                // Hop gives a Number for the median of Integers (`7.0`).
                if txt(f, "subject").is_some_and(|c| ints.contains(c)) {
                    whole.push((name.to_string(), format!("to_float({})", column(name))));
                }
                format!("median({})", subject()?)
            }
            "PERCENTILE" | "PERCENTILE_NEAREST_RANK" => {
                let p = f
                    .text_of("valuefield")
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| format!("aggregate `{name}` ({ty}) has no percent"))?;
                let func = if ty == "PERCENTILE" {
                    "percentile"
                } else {
                    "percentile_nearest"
                };
                format!("{func}({}, {p})", subject()?)
            }
            "STD_DEV" => format!("stddev({})", subject()?),
            "STD_DEV_SAMPLE" => format!("stddev_sample_hop({})", subject()?),
            "FIRST_INCL_NULL" => format!("first_value({})", subject()?),
            "LAST_INCL_NULL" => format!("last_value({})", subject()?),
            "MIN" => format!("min({})", subject()?),
            "MAX" => format!("max({})", subject()?),
            "COUNT_ALL" => format!("count({})", subject()?),
            "COUNT_ANY" => "count()".to_string(),
            "COUNT_DISTINCT" => {
                // Hop's sorted Group by leaves the count of a group with no
                // values empty; its Memory Group By writes 0.
                if s.type_id == "GroupBy" && !all_rows {
                    let out = format!("`{}`", name.replace('`', "``"));
                    whole.push((
                        name.to_string(),
                        format!("case when {out} = 0 then null else {out} end"),
                    ));
                }
                format!("count_distinct({})", subject()?)
            }
            "FIRST" => format!("first({})", subject()?),
            "LAST" => format!("last({})", subject()?),
            "CONCAT_COMMA" => format!("concat({}, ', ')", subject()?),
            "CONCAT_STRING_CRLF" => {
                notes.push(format!("{}: newline concatenation uses the import host's line ending; verify empty and NULL values against Hop", s.name));
                format!(
                    "concat({}, {})",
                    subject()?,
                    text(if cfg!(windows) { "\r\n" } else { "\n" })
                )
            }
            "CONCAT_STRING" => format!(
                "concat({}, {})",
                subject()?,
                text(f.raw_text_of("valuefield").unwrap_or(""))
            ),
            "CONCAT_DISTINCT" => format!(
                "concat_distinct({}, {})",
                subject()?,
                text(f.raw_text_of("valuefield").unwrap_or(""))
            ),
            other => {
                return Err(format!("aggregate `{name}`: {other} is not supported yet"));
            }
        };
        aggregates.push((name.to_string(), a));
    }
    // Without a group, Hop writes nothing for no rows unless "always give
    // back a result row" is checked; count the rows to leave that one out.
    const ROWS: &str = "__hop_group_rows";
    let drop_empty = !all_rows && group.is_empty() && !flag(e, "give_back_row");
    if drop_empty {
        aggregates.push((ROWS.to_string(), "count()".to_string()));
    }
    let mut out = Vec::new();
    out.push(StepDef {
        name: s.name.clone(),
        kind: if all_rows {
            StepKind::GroupByAll {
                group,
                aggregates,
                memory: None,
                ignore_field,
                line_number: if flag(e, "add_linenr") {
                    txt(e, "linenr_fieldname").map(str::to_string)
                } else {
                    None
                },
            }
        } else {
            StepKind::GroupBy {
                group,
                aggregates,
                memory: None,
                ignore_field,
            }
        },
        note: None,
    });
    if !whole.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "integer averages"),
            kind: StepKind::Calc { columns: whole },
            note: None,
        });
    }
    if drop_empty {
        out.push(StepDef {
            name: named(&s.name, "rows seen"),
            kind: StepKind::Filter {
                condition: format!("{ROWS} > 0"),
            },
            note: None,
        });
        out.push(StepDef {
            name: named(&s.name, "drop row count"),
            kind: StepKind::Remove {
                columns: vec![ROWS.to_string()],
            },
            note: None,
        });
    }
    Ok(out)
}

/// A column inside an aggregate: backticks when it has `,` or `)`.
pub(super) fn column_arg(name: &str) -> String {
    if name == "*" || name.contains([',', '(', ')', '`']) || name.trim() != name {
        format!("`{}`", name.replace('`', "``"))
    } else {
        name.to_string()
    }
}

pub(super) fn unique(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if flag(e, "count_rows") && s.type_id != "Unique" {
        return Err("counting duplicates is not supported for this transform".into());
    }
    if flag(e, "reject_duplicate_row") {
        return rejecting_unique(s);
    }
    let mut columns = Vec::new();
    let mut ignore_case = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        if flag(f, "case_insensitive") {
            if s.type_id == "Unique" {
                ignore_case.push(name.to_string());
            } else {
                notes.push(format!("{}: `{name}` is compared case-sensitively", s.name));
            }
        }
        columns.push(name.to_string());
    }
    if !ignore_case.is_empty() {
        notes.push(format!("{}: case-insensitive comparison supports ASCII text only; non-ASCII values cause an error", s.name));
    }
    let kind = if s.type_id == "Unique" {
        StepKind::UniqueConsecutive {
            columns,
            ignore_case,
            count: if flag(e, "count_rows") {
                Some(
                    txt(e, "count_field")
                        .ok_or("counting duplicates needs a count field")?
                        .to_string(),
                )
            } else {
                None
            },
        }
    } else {
        StepKind::Unique { columns }
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }])
}

/// The column that counts a row within its run of equal rows.
pub(crate) const REPEAT: &str = "__hop_repeat";

/// `Unique` that sends the repeated rows to error handling: number each run
/// of equal rows, keep the first, and give the others to the error hop.
fn rejecting_unique(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if s.type_id != "Unique" || flag(e, "count_rows") {
        return Err("sending duplicates to error handling is not supported yet".into());
    }
    let mut columns = Vec::new();
    for f in fields(e) {
        if flag(f, "case_insensitive") {
            return Err(
                "sending duplicates to error handling compares case-sensitively only".into(),
            );
        }
        columns.push(txt(f, "name").ok_or("a field without a name")?.to_string());
    }
    if columns.is_empty() {
        return Err("sending duplicates to error handling needs the compared fields".into());
    }
    Ok(vec![
        StepDef {
            name: named(&s.name, "repeat number"),
            kind: StepKind::Sequence {
                column: REPEAT.to_string(),
                start: 1,
                increment: 1,
                max: None,
                reset: columns,
            },
            note: None,
        },
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Filter {
                condition: format!("{REPEAT} = 1"),
            },
            note: None,
        },
        StepDef {
            name: named(&s.name, "drop repeat number"),
            kind: StepKind::Remove {
                columns: vec![REPEAT.to_string()],
            },
            note: None,
        },
    ])
}

pub(super) fn merge_join(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let keys = |k: &str| -> Vec<String> {
        e.child(k)
            .map(|g| {
                g.children_named("key")
                    .map(|x| x.text.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let (left_keys, right_keys) = (keys("keys_1"), keys("keys_2"));
    let cross = left_keys.is_empty() && right_keys.is_empty();
    if !cross && left_keys.len() != right_keys.len() {
        return Err(format!(
            "{} left keys and {} right keys; a join needs the same number",
            left_keys.len(),
            right_keys.len()
        ));
    }
    let left = txt(e, "transform1").ok_or("no first transform")?;
    let right = txt(e, "transform2").ok_or("no second transform")?;
    // No keys: every pair matches, as in Hop.
    let how = match txt(e, "join_type").unwrap_or("INNER") {
        _ if cross => "cross",
        "INNER" => "inner",
        "LEFT OUTER" => "left",
        "RIGHT OUTER" => "right",
        "FULL OUTER" => "full",
        other => return Err(format!("join type {other} is not supported")),
    };
    notes.push(format!(
        "{}: Hoppin sorts both inputs itself, so the sort steps in front of the merge join are no longer needed (they do no harm)",
        s.name
    ));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Join {
            left: left.to_string(),
            right: right.to_string(),
            right_keys: if right_keys == left_keys {
                Vec::new()
            } else {
                right_keys
            },
            keys: left_keys,
            how: how.to_string(),
            memory: None,
        },
        note: None,
    }])
}

pub(super) fn stream_lookup(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let from = txt(e, "from").ok_or("no lookup transform (`from`)")?;
    let lookup = e.child("lookup").ok_or("no lookup keys")?;
    let mut keys = Vec::new();
    for k in lookup.children_named("key") {
        let main = txt(k, "name").ok_or("a key without a field")?;
        let other = txt(k, "field").unwrap_or(main);
        keys.push((main.to_string(), other.to_string()));
    }
    let mut values = Vec::new();
    let mut defaults = Vec::new();
    for v in lookup.children_named("value") {
        let name = txt(v, "name").ok_or("a value without a field")?;
        let to = txt(v, "rename").unwrap_or(name);
        values.push((name.to_string(), to.to_string()));
        if let Some(d) = v.raw_text_of("default") {
            defaults.push((to.to_string(), d.to_string()));
        }
        if txt(v, "type").is_some_and(|t| t != "String" && t != "None") {
            notes.push(format!(
                "{}: `{to}` keeps the lookup column's type (the type in the Hop dialog is not applied)",
                s.name
            ));
        }
    }
    if keys.is_empty() || values.is_empty() {
        return Err("a stream lookup needs at least one key and one value".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Lookup {
            from: from.to_string(),
            keys,
            values,
            defaults,
            first: false,
            options: Default::default(),
            memory: None,
        },
        note: None,
    }])
}

pub(super) fn fuzzy_match(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    use hoppin_engine::reliability::{
        Definition, FuzzyAlgorithm, FuzzyLookupOptions, FuzzyMode, FuzzyValue,
    };
    let e = &s.element;
    let need = |tag: &str| {
        txt(e, tag)
            .map(str::to_string)
            .ok_or_else(|| format!("no `{tag}`"))
    };
    let algorithm = match txt(e, "algorithm").unwrap_or_default() {
        "levenshtein" => FuzzyAlgorithm::Levenshtein,
        "soundex" => FuzzyAlgorithm::Soundex,
        other => return Err(format!("the algorithm `{other}` is not supported yet")),
    };
    let mode = match txt(e, "matchMode") {
        Some("closest") => FuzzyMode::Closest,
        Some("all_rows") => FuzzyMode::All,
        Some("all_concat") => FuzzyMode::Concat,
        None if flag(e, "closervalue") => FuzzyMode::Closest,
        None => FuzzyMode::Concat,
        Some(other) => return Err(format!("the match mode `{other}` is not supported yet")),
    };
    let number =
        |tag: &str, default: i64| txt(e, tag).and_then(|v| v.parse().ok()).unwrap_or(default);
    let mut values = Vec::new();
    for v in e
        .child("lookup")
        .into_iter()
        .flat_map(|l| l.children_named("value"))
    {
        let column = txt(v, "name").ok_or("a value without a field")?;
        values.push(FuzzyValue {
            column: column.to_string(),
            name: txt(v, "rename").unwrap_or(column).to_string(),
        });
    }
    let options = FuzzyLookupOptions {
        from: need("from")?,
        column: need("mainstreamfield")?,
        lookup_column: need("lookupfield")?,
        algorithm,
        mode,
        min: number("minimalValue", 0),
        max: number("maximalValue", 5),
        max_matches: number("maxMatches", 10).max(1) as usize,
        // Hop sets the separator only for the distance algorithms.
        separator: match algorithm {
            FuzzyAlgorithm::Soundex => String::new(),
            _ => e.raw_text_of("separator").unwrap_or(",").to_string(),
        },
        case_sensitive: flag(e, "caseSensitive"),
        match_column: need("outputmatchfield")?,
        score_column: txt(e, "outputvaluefield").map(str::to_string),
        values,
    };
    notes.push(format!(
        "{}: Hop picks among equally close matches in no fixed order; here the lookup table's order decides",
        s.name
    ));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Reliability(Box::new(Definition::FuzzyLookup(options))),
        note: None,
    }])
}

pub(super) fn json_output(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    use hoppin_engine::reliability::{Definition, JsonBlockField, JsonBlockOptions};
    let e = &s.element;
    let to_file = match txt(e, "operation_type") {
        Some("outputvalue") => false,
        Some("writetofile") => true,
        _ => return Err("JSON into both a field and a file is not supported yet".into()),
    };
    let written = |tag: &str| {
        let v = e.raw_text_of(tag).unwrap_or_default();
        if v.contains("${") {
            return Err(format!("`{tag}`: variables are not supported here yet"));
        }
        Ok(v.to_string())
    };
    let mut list = Vec::new();
    for f in fields(e) {
        let column = txt(f, "name").ok_or("a field without a name")?;
        let element = f.raw_text_of("element").unwrap_or_default();
        if element.contains("${") {
            return Err("variables in element names are not supported yet".into());
        }
        list.push(JsonBlockField {
            element: element.into(),
            column: column.into(),
        });
    }
    if list.is_empty() {
        return Err("no fields listed".into());
    }
    let column = if to_file {
        String::new()
    } else {
        txt(e, "outputValue").ok_or("no output field")?.to_string()
    };
    notes.push(format!(
        "{}: a date field stops the run; Hop writes it with the field's format",
        s.name
    ));
    let options = JsonBlockOptions {
        fields: list,
        key: written("jsonBloc")?,
        // As Hop reads it: not a number means all rows.
        size: written("nrRowsInBloc")?.trim().parse().unwrap_or(0),
        column,
    };
    let kind = if to_file {
        json_file(s, options)?
    } else {
        StepKind::Reliability(Box::new(Definition::JsonBlock(options)))
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }])
}

/// Hop's JSON Output writing a file.
fn json_file(
    s: &Step,
    options: hoppin_engine::reliability::JsonBlockOptions,
) -> Result<StepKind, String> {
    let e = &s.element;
    for (tag, what) in [
        ("addToResult", "adding the JSON file to the result"),
        ("fileAppended", "appending to the JSON file"),
        ("fileAsCommand", "a command as the file name"),
        ("dateInFilename", "a date in the file name"),
        ("timeInFilename", "a time in the file name"),
        ("partNrInFilename", "a partition number in the file name"),
        (
            "transformNrInFilename",
            "a transform number in the file name",
        ),
        ("specifyingFormat", "a date format in the file name"),
    ] {
        if flag(e, tag) {
            return Err(format!("{what} is not supported yet"));
        }
    }
    if txt(e, "encoding")
        .is_some_and(|c| !c.eq_ignore_ascii_case("UTF-8") && !c.eq_ignore_ascii_case("UTF8"))
    {
        return Err("JSON file output supports UTF-8 only".into());
    }
    let name = txt(e, "fileName").ok_or("no JSON file name")?;
    if options.size == 0 && txt(e, "nrRowsInBloc").is_some_and(|n| n.parse::<usize>().is_err()) {
        return Err("a block size that is not a number is not supported for a file".into());
    }
    if options.size > 0 && txt(e, "extension").is_none() && name.contains('.') {
        return Err("numbered files need the extension given apart from the name".into());
    }
    let file = match txt(e, "extension") {
        Some(extension) => format!("{name}.{extension}"),
        None => name.to_string(),
    };
    Ok(StepKind::JsonBlockFile {
        file,
        options: Box::new(options),
        create_empty: !flag(e, "doNotOpenNewFileInit"),
    })
}

pub(super) fn text_chunker(s: &Step) -> Result<Vec<StepDef>, String> {
    use hoppin_engine::reliability::{ChunkStrategy, Definition, TextChunkOptions};
    let e = &s.element;
    let text = |tag: &str| txt(e, tag).map(str::to_string);
    let strategy = match txt(e, "chunkingStrategy").unwrap_or("CHARACTER") {
        "CHARACTER" => ChunkStrategy::Character,
        "PARAGRAPH" => ChunkStrategy::Paragraph,
        "STRUCTURE"
            if txt(e, "contentType") == Some("MARKDOWN")
                && txt(e, "contentTypeField").is_none() =>
        {
            ChunkStrategy::Markdown
        }
        "STRUCTURE" => return Err("chunking by structure is supported for Markdown only".into()),
        other => {
            return Err(format!(
                "the chunking strategy `{other}` is not supported yet"
            ));
        }
    };
    let number = |tag: &str, default: i64| match txt(e, tag) {
        Some(v) => v
            .parse::<i64>()
            .map_err(|_| format!("`{tag}` is `{v}`, not a number")),
        None => Ok(default),
    };
    // Hop reads `\n`, `\r`, `\t` and `\\` in the separator.
    let raw = e.raw_text_of("paragraphSeparator").unwrap_or_default();
    let mut separator = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            separator.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => separator.push('\n'),
            Some('r') => separator.push('\r'),
            Some('t') => separator.push('\t'),
            Some('\\') | None => separator.push('\\'),
            Some(other) => separator.extend(['\\', other]),
        }
    }
    let metadata = txt(e, "includeMetadata") != Some("N");
    let named =
        |tag: &str, default: &str| metadata.then(|| text(tag).unwrap_or_else(|| default.into()));
    let options = TextChunkOptions {
        column: text("inputField").ok_or("no input field")?,
        strategy,
        size: number("chunkSize", 1000)?.max(0) as usize,
        overlap: number("chunkOverlap", 200)?,
        separator,
        chunk_column: text("outputChunkField").unwrap_or_else(|| "chunk_text".into()),
        index_column: named("chunkIndexField", "chunk_index"),
        position_column: named("chunkStartPosField", "chunk_start_position"),
        id_column: named("documentIdField", "chunk_doc_id"),
        count_column: named("chunkCountField", "total_chunks"),
        source_id_column: text("sourceDocumentIdField"),
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Reliability(Box::new(Definition::TextChunk(options))),
        note: None,
    }])
}

pub(super) fn switch_case(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let column = txt(e, "fieldname").ok_or("no field to switch on")?;
    let mut cases: Vec<(String, String)> = Vec::new();
    if let Some(list) = e.child("cases") {
        for c in list.children_named("case") {
            let value = c.raw_text_of("value").unwrap_or("").to_string();
            let target = txt(c, "target_transform").ok_or("a case without a target")?;
            if let Some((_, other)) = cases.iter().find(|(v, _)| *v == value) {
                return Err(format!(
                    "the value `{value}` goes to both {other} and {target}; sending one row to several targets is not supported yet"
                ));
            }
            cases.push((value, target.to_string()));
        }
    }
    if cases.is_empty() {
        return Err("no cases".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Switch {
            column: column.to_string(),
            cases,
            default: txt(e, "default_target_transform").map(str::to_string),
            contains: flag(e, "use_contains"),
        },
        note: None,
    }])
}

/// `s` as a regular expression that matches it literally.
pub(super) fn escape_regex(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

pub(super) fn validator(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut rules = Vec::new();
    for v in e.children_named("validator_field") {
        let column = txt(v, "name").ok_or("a validation without a field")?;
        let what = txt(v, "validation_name").unwrap_or(column);
        if flag(v, "is_sourcing_values") {
            return Err(format!(
                "validation `{what}`: `is_sourcing_values` is not supported yet"
            ));
        }
        let mut patterns = Vec::new();
        if let Some(p) = txt(v, "regular_expression") {
            patterns.push(p.to_string());
        }
        if let Some(p) = txt(v, "start_string") {
            patterns.push(format!("{}.*", escape_regex(p)));
        }
        if let Some(p) = txt(v, "end_string") {
            patterns.push(format!(".*{}", escape_regex(p)));
        }
        if patterns.len() > 1 {
            return Err(format!(
                "validation `{what}`: a regular expression and start / end texts together are not supported yet"
            ));
        }
        let ty = if flag(v, "data_type_verified") {
            let t = txt(v, "data_type").unwrap_or("String");
            let t = crate::import::hop_type(t, None, None)
                .ok_or_else(|| format!("validation `{what}`: type {t} is not supported"))?;
            Some(hoppin_engine::definition::parse_type(&t)?)
        } else if flag(v, "only_numeric_allowed") {
            Some(hoppin_core::data::DataType::Float)
        } else {
            None
        };
        if txt(v, "conversion_mask").is_some() {
            notes.push(format!(
                "{}: validation `{what}`: the conversion mask is not used (values are read like input data)",
                s.name
            ));
        }
        let length = |k: &str| -> Option<usize> {
            txt(v, k)
                .and_then(|x| x.parse::<i64>().ok())
                .filter(|n| *n >= 0)
                .map(|n| n as usize)
        };
        let allowed: Vec<String> = v
            .child("allowed_value")
            .map(|a| {
                a.children_named("value")
                    .map(|x| x.text.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let rule = hoppin_engine::validate::Rule {
            column: column.to_string(),
            only_null: flag(v, "only_null_allowed"),
            required: txt(v, "null_allowed").is_some_and(|n| n == "N"),
            ty,
            min: txt(v, "min_value").map(str::to_string),
            max: txt(v, "max_value").map(str::to_string),
            min_length: length("min_length"),
            max_length: length("max_length"),
            pattern: patterns.pop(),
            not_pattern: txt(v, "regular_expression_not_allowed").map(str::to_string),
            not_starts_with: v
                .raw_text_of("start_string_not_allowed")
                .map(str::to_string),
            not_ends_with: v.raw_text_of("end_string_not_allowed").map(str::to_string),
            allowed,
            message: txt(v, "error_description").map(str::to_string),
        };
        if rule
            != (hoppin_engine::validate::Rule {
                column: rule.column.clone(),
                message: rule.message.clone(),
                ..Default::default()
            })
        {
            rules.push(rule);
        }
    }
    if rules.is_empty() {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    if flag(e, "validate_all") && !flag(e, "concat_errors") && rules.len() > 1 {
        notes.push(format!(
            "{}: Hop writes one error row for each failed rule; Hoppin writes one row with the reasons joined by `; `",
            s.name
        ));
    }
    if flag(e, "concat_errors") {
        notes.push(format!(
            "{}: the reasons of a row are joined with `; ` (Hop's separator and error codes are not carried over)",
            s.name
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Validate {
            rules,
            all: flag(e, "validate_all"),
        },
        note: None,
    }])
}

pub(super) fn normaliser(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let key = txt(e, "typefield").ok_or("no type field name")?;
    let mut columns = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        let label = f.raw_text_of("value").unwrap_or(name);
        let norm = txt(f, "norm").ok_or_else(|| format!("field `{name}` has no new field"))?;
        columns.push((name.to_string(), label.to_string(), norm.to_string()));
    }
    if columns.is_empty() {
        return Err("no fields to normalise".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Unpivot {
            key: key.to_string(),
            columns,
        },
        note: None,
    }])
}

pub(super) fn denormaliser(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let key = txt(e, "key_field").ok_or("no key field")?;
    let group: Vec<String> = e
        .child("group")
        .map(|g| {
            g.children_named("field")
                .filter_map(|f| txt(f, "name").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut columns = Vec::new();
    let mut typed = false;
    for f in fields(e) {
        let name = txt(f, "target_name").ok_or("a target field without a name")?;
        let value = txt(f, "field_name")
            .ok_or_else(|| format!("target field `{name}` has no value field"))?;
        let aggregate = match txt(f, "target_aggregation_type").unwrap_or("-") {
            "-" | "NONE" => "last",
            "SUM" => "sum",
            "AVERAGE" => "avg",
            "MIN" => "min",
            "MAX" => "max",
            "COUNT_ALL" => "count",
            "CONCAT_COMMA" => "concat",
            other => {
                return Err(format!(
                    "target field `{name}`: aggregation `{other}` is not supported yet"
                ));
            }
        };
        typed |= txt(f, "target_format").is_some() || txt(f, "target_type").is_some();
        columns.push(PivotColumn {
            name: name.to_string(),
            key: f.raw_text_of("key_value").unwrap_or("").to_string(),
            value: value.to_string(),
            aggregate: aggregate.to_string(),
        });
    }
    if columns.is_empty() {
        return Err("no target fields".into());
    }
    if typed {
        notes.push(format!(
            "{}: target type metadata and conversion formats are not fully applied; verify resulting types, rounding and precision",
            s.name
        ));
    }
    if columns
        .iter()
        .any(|c| matches!(c.aggregate.as_str(), "sum" | "avg" | "min" | "max"))
    {
        notes.push(format!(
            "{}: Hop aggregation null-behavior variables are not applied; verify null results",
            s.name
        ));
    }
    if columns.iter().any(|c| c.aggregate == "concat") {
        notes.push(format!(
            "{}: concatenation of null values may differ from Hop",
            s.name
        ));
    }
    // Hop counts no rows as 0, not as empty.
    let counts: Vec<(String, String)> = columns
        .iter()
        .filter(|c| c.aggregate == "count")
        .map(|c| (c.name.clone(), format!("coalesce({}, 0)", column(&c.name))))
        .collect();
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::HopPivot {
            key: key.to_string(),
            group,
            columns,
            memory: None,
        },
        note: None,
    }];
    if !counts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "counts"),
            kind: StepKind::Calc { columns: counts },
            note: None,
        });
    }
    Ok(out)
}

pub(super) fn analytic_query(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let group: Vec<String> = e
        .child("group")
        .map(|g| {
            g.children_named("field")
                .filter_map(|f| txt(f, "name").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut columns = Vec::new();
    for f in fields(e) {
        let name = txt(f, "aggregate").ok_or("a field without a new field name")?;
        let subject = txt(f, "subject").ok_or_else(|| format!("`{name}` has no subject field"))?;
        let n = txt(f, "valuefield").unwrap_or("1");
        let func = match txt(f, "type").unwrap_or("") {
            "LAG" => "lag",
            "LEAD" => "lead",
            other => return Err(format!("`{name}`: type `{other}` is not supported yet")),
        };
        if n.parse::<usize>().map_or(true, |n| n == 0) {
            return Err(format!(
                "`{name}`: the offset `{n}` is not a whole number from 1"
            ));
        }
        let subject = if subject.contains([',', '`']) || subject.trim() != subject {
            format!("`{}`", subject.replace('`', "``"))
        } else {
            subject.to_string()
        };
        let text = if n == "1" {
            format!("{func}({subject})")
        } else {
            format!("{func}({subject}, {n})")
        };
        columns.push((name.to_string(), text));
    }
    if columns.is_empty() {
        return Err("no fields".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Window { group, columns },
        note: None,
    }])
}

pub(super) fn merge_rows(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let names = |group: &str, item: &str| -> Vec<String> {
        e.child(group)
            .map(|g| {
                g.children_named(item)
                    .filter_map(|k| Some(k.text.trim().to_string()).filter(|t| !t.is_empty()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let keys = names("keys", "key");
    if keys.is_empty() {
        return Err("no key fields".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Diff {
            reference: txt(e, "reference")
                .ok_or("no reference transform")?
                .to_string(),
            compare: txt(e, "compare").ok_or("no compare transform")?.to_string(),
            keys,
            values: names("values", "value"),
            flag: txt(e, "flag_field").unwrap_or("flagfield").to_string(),
            changes: txt(e, "diff-field").map(str::to_string),
            keep: e
                .child("passthrough-fields")
                .map(|g| {
                    g.children_named("passthrough-field")
                        .filter_map(|p| {
                            let col = txt(p, "sourceField")?;
                            let side = if flag(p, "referenceField") {
                                "reference"
                            } else {
                                "compare"
                            };
                            let to = txt(p, "renameTo").unwrap_or(col);
                            Some((to.to_string(), format!("{side}.{col}")))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            align: flag(e, "align_input_layouts"),
            memory: None,
        },
        note: None,
    }])
}

pub(super) fn split_to_rows(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let column = txt(e, "splitfield").ok_or("no field to split")?;
    let separator = e
        .child("delimiter")
        .map(|d| d.text.clone())
        .unwrap_or_default();
    if separator.is_empty() {
        return Err("no delimiter".into());
    }
    let to = txt(e, "newfield").ok_or("no new field name")?;
    let number = if flag(e, "rownum") {
        Some(
            txt(e, "rownum_field")
                .ok_or("no row number field")?
                .to_string(),
        )
    } else {
        None
    };
    let global_number = number.is_some() && !flag(e, "resetrownumber");
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::SplitRows {
            column: column.to_string(),
            separator,
            regex: flag(e, "delimiter_is_regex"),
            to: Some(to.to_string()),
            number: if global_number { None } else { number.clone() },
            enclosure: txt(e, "enclosure")
                .filter(|q| !q.is_empty() && !flag(e, "delimiter_is_regex"))
                .map(str::to_string),
        },
        note: None,
    }];
    if global_number {
        // Hop treats a NULL input as an empty string before splitting.
        out.push(StepDef {
            name: named(&s.name, "empty split"),
            kind: StepKind::Calc {
                columns: vec![(
                    to.to_string(),
                    format!("coalesce({}, '')", crate::import::column(to)),
                )],
            },
            note: None,
        });
    }
    if flag(e, "exclude_split_field") {
        out.push(StepDef {
            name: named(&s.name, "remove"),
            kind: StepKind::Remove {
                columns: vec![column.to_string()],
            },
            note: None,
        });
    }
    if let Some(number) = number.filter(|_| global_number) {
        out.push(StepDef {
            name: named(&s.name, "row number"),
            kind: StepKind::Sequence {
                column: number,
                start: 1,
                increment: 1,
                max: None,
                reset: Vec::new(),
            },
            note: None,
        });
    }
    Ok(out)
}
