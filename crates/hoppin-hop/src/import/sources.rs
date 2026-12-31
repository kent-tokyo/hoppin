//! Steps that read fields, variables, XML and Kafka.

use super::*;

/// YAML input from a field preserves the input row and appends extracted fields.
pub(super) fn yaml_in_field(
    s: &Step,
    note: &mut impl FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if yes(e, "IsAFile") == Some(true)
        || yes(e, "include") == Some(true)
        || yes(e, "rownum") == Some(true)
    {
        return Err("YAML file paths and filename or row-number columns in field mode are not supported yet".into());
    }
    if e.text_of("limit").is_some_and(|l| l != "0") {
        return Err("YAML field mode with a row limit is not supported yet".into());
    }
    let column = e
        .text_of("YamlField")
        .ok_or("YAML field is not set")?
        .to_string();
    let mut fields = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .ok_or("a YAML field has no name")?
            .to_string();
        let path = f
            .text_of("path")
            .ok_or("a YAML field has no path")?
            .to_string();
        if let Some(t) = f
            .text_of("type")
            .filter(|t| !matches!(*t, "String" | "None"))
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name.clone(), parse_type(&ty)?));
        }
        fields.push((name, path));
    }
    hoppin_engine::json::YamlFields::new(column.clone(), fields.clone())?;
    note("YAML field input: verify type conversions and malformed, NULL or empty documents against Hop".into());
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::YamlFields { column, fields },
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

/// JSON input reading a field: one value per path for each row (a `calc`
/// with `json_value`), then a `cast` for typed fields. Paths that give
/// several values (`[*]`, `..`, functions) make more rows in Hop and are
/// not converted.
pub(super) fn json_in_field(
    s: &Step,
    note: &mut impl FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let source = e
        .text_of("valueField")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("reads JSON from a field, but the field is not set")?;
    if let Some(out) = json_in_field_rows(s, source, note)? {
        return Ok(out);
    }
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let path = f.text_of("path").unwrap_or("").trim();
        if path.contains(['*', '(', '?']) || path.contains("..") {
            return Err(format!(
                "field `{name}`: path {path} gives several values (one row each in Hop); only paths to one value are converted"
            ));
        }
        columns.push((
            name.clone(),
            format!(
                "json_value({}, '{}')",
                column(source),
                path.replace('\'', "''")
            ),
        ));
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name, parse_type(&ty)?));
        }
    }
    if columns.is_empty() {
        return Err("no fields are set".into());
    }
    if e.text_of("defaultPathLeafToNull")
        .is_some_and(|t| t.trim() == "N")
        || e.text_of("ignoreMissingPath")
            .is_some_and(|t| t.trim() == "N")
    {
        note("a missing path gives an empty value; Hop stops on it with these settings".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    if yes(e, "removeSourceField") == Some(true) {
        out.push(StepDef {
            name: named(&s.name, "remove source"),
            kind: StepKind::Remove {
                columns: vec![source.to_string()],
            },
            note: None,
        });
    }
    Ok(out)
}

/// JSON input from a field whose paths name every element of one array
/// (`$.items[*].sku`): a `json-explode` step, one row per element.
pub(super) fn json_in_field_rows(
    s: &Step,
    source: &str,
    note: &mut impl FnMut(String),
) -> Result<Option<Vec<StepDef>>, String> {
    let e = &s.element;
    let fields: Vec<&Element> = e
        .child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default();
    if !fields
        .iter()
        .any(|f| f.text_of("path").unwrap_or("").contains("[*]"))
    {
        return Ok(None);
    }
    let mut root: Option<&str> = None;
    let mut pairs = Vec::new();
    let mut casts = Vec::new();
    for f in &fields {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let path = f.text_of("path").unwrap_or("").trim();
        let split = path
            .strip_prefix('$')
            .and_then(|p| p.split_once("[*]"))
            .filter(|(pre, rest)| {
                !rest.contains(['*', '(', '?'])
                    && !rest.contains("..")
                    && !pre.contains(['*', '(', '?'])
            });
        let Some((prefix, rest)) = split else {
            return Err(format!(
                "field `{name}`: path {path}: with one row per array element, every field reads the same array, like $.items[*].sku"
            ));
        };
        match root {
            None => root = Some(prefix),
            Some(r) if r != prefix => {
                return Err(format!(
                    "fields read from two arrays (${r}[*] and ${prefix}[*]); one array per step"
                ));
            }
            _ => {}
        }
        pairs.push((name.clone(), format!("${rest}")));
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name, parse_type(&ty)?));
        }
    }
    let root = root.unwrap_or("");
    note(
        "one row per array element; a row whose array is empty stays as one row with empty values (keep-empty = false leaves it out)"
            .into(),
    );
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::JsonExplode {
            column: source.to_string(),
            path: (!root.is_empty()).then(|| format!("${root}")),
            fields: pairs,
            number: None,
            keep_empty: true,
            keep: yes(e, "removeSourceField") != Some(true),
        },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(Some(out))
}

/// Hop SystemInfo date values are local civil timestamps. Unimplemented
/// values are rejected rather than approximating pipeline start or JVM state.
pub(super) fn system_info(
    s: &Step,
    fed: bool,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let fields = s
        .element
        .child("fields")
        .ok_or("no system information fields")?;
    for field in fields.children_named("field") {
        let name = field
            .text_of("name")
            .ok_or("a system information field has no name")?
            .to_string();
        if columns.iter().any(|(existing, _)| existing == &name) {
            return Err(format!("duplicate system information field `{name}`"));
        }
        let kind = field
            .text_of("type")
            .ok_or_else(|| format!("field `{name}` has no system information type"))?;
        let date = match kind {
            "yesterday start" | "yesterday end" => Some("add_days(today(), -1)"),
            "today start" | "today end" => Some("today()"),
            "tomorrow start" | "tomorrow end" => Some("add_days(today(), 1)"),
            "last month start" | "last month end" => Some("add_months(today(), -1)"),
            "this month start" | "this month end" => Some("today()"),
            "next month start" | "next month end" => Some("add_months(today(), 1)"),
            "system date (variable)" | "system date (fixed)" => None,
            other => {
                return Err(format!(
                    "system information type `{other}` is not supported yet"
                ));
            }
        };
        let pattern = "yyyy-MM-dd HH:mm:ss.SSS";
        let expression = if let Some(date) = date {
            let day = if kind.contains("month start") {
                format!("first_day({date})")
            } else if kind.contains("month end") {
                format!("last_day({date})")
            } else {
                date.to_string()
            };
            if kind.ends_with(" end") {
                format!(
                    "to_timestamp(concat(format_date({day}, 'yyyy-MM-dd'), ' 23:59:59.999'), '{pattern}')"
                )
            } else {
                format!("to_timestamp({day})")
            }
        } else {
            // Fixed: the start of the run, the same on every row.
            let now = if kind == "system date (fixed)" {
                "run_started()"
            } else {
                "now()"
            };
            format!("to_timestamp(format_date({now}, '{pattern}'), '{pattern}')")
        };
        columns.push((name, expression));
    }
    if columns.is_empty() {
        return Err("no system information fields".into());
    }
    note("SystemInfo uses Hoppin local time; verify the Hop JVM time zone and daylight-saving boundaries".into());
    if fed {
        note("SystemInfo fields replace input columns with the same name in Hoppin; check for duplicate names".into());
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Calc { columns },
            note: None,
        }]);
    }
    let mut seed = "__hoppin_system_seed".to_string();
    while columns
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case(&seed))
    {
        seed.push('_');
    }
    Ok(vec![
        StepDef {
            name: named(&s.name, "seed"),
            kind: StepKind::DataGrid {
                columns: vec![seed.clone()],
                rows: vec![vec!["1".into()]],
                repeat: 1,
            },
            note: None,
        },
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Calc { columns },
            note: None,
        },
        StepDef {
            name: named(&s.name, "remove seed"),
            kind: StepKind::Remove {
                columns: vec![seed],
            },
            note: None,
        },
    ])
}

/// Get variables: one row of `${...}` values when nothing feeds it (a
/// `data-grid`), the values added to each row otherwise (a `constant`);
/// then a `cast` for typed fields.
pub(super) fn get_variable(s: &Step, fed: bool) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        let value = f.text_of("variable").unwrap_or("").trim().to_string();
        if let Some(t) = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "String" && *t != "None")
        {
            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((name.clone(), parse_type(&ty)?));
        }
        columns.push((name, value));
    }
    if columns.is_empty() {
        return Err("no fields are set".into());
    }
    let kind = if fed {
        StepKind::Constant { columns }
    } else {
        StepKind::DataGrid {
            rows: vec![columns.iter().map(|(_, v)| v.clone()).collect()],
            columns: columns.into_iter().map(|(n, _)| n).collect(),
            repeat: 1,
        }
    };
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind,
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

/// TLS and SASL settings of a Kafka transform stop the import.
pub(super) fn kafka_security(e: &Element) -> Result<(), String> {
    for o in e
        .child("advancedConfig")
        .map(|a| a.children_named("option").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let (Some(k), Some(v)) = (o.attr("property"), o.attr("value")) else {
            continue;
        };
        if !v.trim().is_empty()
            && (k.starts_with("ssl.") || k.starts_with("sasl.") || k == "security.protocol")
        {
            return Err(format!(
                "Kafka setting `{k}` (TLS / SASL) is not supported yet; Hoppin connects in plain text"
            ));
        }
    }
    Ok(())
}

/// Kafka consumer as `kafka-input`, when its sub-pipeline only passes the
/// records on (Get records from stream, then Dummy transforms to the one
/// whose rows the consumer outputs).
pub(super) fn kafka_consumer(
    s: &Step,
    db: &DbCtx,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
    kafka_security(e)?;
    let topics: Vec<&str> = e
        .children_named("topic")
        .map(|x| x.text.trim())
        .filter(|x| !x.is_empty())
        .collect();
    let topic = match topics.as_slice() {
        [t] => t.to_string(),
        [] => return Err("no topic is set".into()),
        _ => return Err("reads several topics; one per step for now".into()),
    };
    let servers = t("directBootstrapServers").ok_or(
        "the Kafka servers come from a cluster in metadata; write them in the transform (bootstrap servers)",
    )?;
    let sub = t("subTransform").ok_or("no transform of the sub-pipeline returns the records")?;
    let path = t("pipelinePath").ok_or("no sub-pipeline is set")?;
    let file = db
        .project
        .resolve_path(path, db.folder)
        .ok_or_else(|| format!("the sub-pipeline {path} names a variable without a value"))?;
    let child = crate::model::HopFile::read(&file)
        .map_err(|e| format!("cannot read the sub-pipeline {}: {e}", file.display()))?;
    // From the transform the consumer reads, back to the injector.
    let mut cur = sub.to_string();
    loop {
        let st = child
            .step(&cur)
            .ok_or_else(|| format!("the sub-pipeline has no transform `{cur}`"))?;
        match st.type_id.as_str() {
            "Injector" | "RecordsFromStream" => break,
            "Dummy" => {}
            other => {
                return Err(format!(
                    "the sub-pipeline does more than pass the records on (`{cur}` is {other}); not supported yet"
                ));
            }
        }
        let ins: Vec<&str> = child
            .enabled_hops()
            .filter(|h| h.to == cur)
            .map(|h| h.from.as_str())
            .collect();
        let [prev] = ins.as_slice() else {
            return Err(format!(
                "the sub-pipeline does more than pass the records on (`{cur}` has {} inputs); not supported yet",
                ins.len()
            ));
        };
        cur = prev.to_string();
    }
    let mut latest = false;
    for o in e
        .child("advancedConfig")
        .map(|a| a.children_named("option").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        if o.attr("property") == Some("auto.offset.reset") && o.attr("value") == Some("latest") {
            latest = true;
        }
    }
    if t("consumerGroup").is_some() {
        note("there is no consumer group: every run reads from the earliest records and commits nothing".into());
    }
    if yes(e, "stopWhenIdle") != Some(true) {
        note("Hop keeps reading until it is stopped; Hoppin stops when no record came for the idle time".into());
    }
    let idle_ms = t("maxIdleTimeMs")
        .and_then(|m| m.parse::<u64>().ok())
        .filter(|m| *m > 0)
        .unwrap_or(5_000);
    // Hop's output field names for key, message, topic, ...
    let mut rename = Vec::new();
    let mut keep = Vec::new();
    for f in e.children_named("OutputField") {
        let (Some(k), n) = (f.attr("kafkaName"), f.text.trim()) else {
            continue;
        };
        if n.is_empty() {
            continue;
        }
        if !hoppin_engine::kafka::COLUMNS.iter().any(|(c, _)| *c == k) {
            return Err(format!("Kafka field `{k}` is not supported yet"));
        }
        keep.push(k.to_string());
        if k != n {
            rename.push((k.to_string(), n.to_string()));
        }
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::KafkaInput(Box::new(hoppin_engine::kafka::KafkaInputOptions {
            servers: servers.to_string(),
            topic,
            latest,
            idle_ms,
            max_ms: None,
            max_rows: None,
        })),
        note: None,
    }];
    let unused: Vec<String> = hoppin_engine::kafka::COLUMNS
        .iter()
        .map(|(c, _)| c.to_string())
        .filter(|c| !keep.contains(c))
        .collect();
    if !keep.is_empty() && !unused.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "fields"),
            kind: StepKind::Remove { columns: unused },
            note: None,
        });
    }
    if !rename.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "field names"),
            kind: StepKind::Rename { columns: rename },
            note: None,
        });
    }
    Ok(out)
}

/// Get data from XML (one file) as `xml-input`, then a `cast` for typed
/// fields.
pub(super) fn get_xml_data(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let yes = |k: &str| {
        e.text_of(k)
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("y"))
    };
    if yes("readurl") {
        return Err("reads XML from a URL; only files and fields for now".into());
    }
    let from_field = yes("IsInFields");
    // One file, or a folder and a mask (read one after the other).
    let file = match from_field {
        true => String::new(),
        false => input_file(e)?,
    };
    if file.contains("/**/") {
        note("recursive input is local and sorted by path; symbolic links are skipped, no matches are an error, and Hop's ordering may differ".into());
    }
    let lp = e
        .text_of("loopxpath")
        .map(str::trim)
        .ok_or("no loop XPath is set")?
        .to_string();
    let mut fields = Vec::new();
    let mut declared = Vec::new();
    for fld in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let name = fld
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?
            .to_string();
        // Hop names a repeated field `name_1`, `name_2`, ...
        let name = (1..)
            .map(|i| format!("{name}_{i}"))
            .take_while(|_| fields.iter().any(|(n, _)| *n == name))
            .find(|other| fields.iter().all(|(n, _)| n != other))
            .unwrap_or(name);
        // Hop reads tag names ignoring case; files have both spellings.
        let mut path = fld
            .text_of("xPath")
            .or_else(|| fld.text_of("xpath"))
            .unwrap_or("")
            .trim()
            .to_string();
        let attribute = fld
            .text_of("element_type")
            .is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("attr"));
        if attribute && !path.contains('@') {
            path = match path.rsplit_once('/') {
                Some((head, last)) => format!("{head}/@{last}"),
                None => format!("@{path}"),
            };
        }
        if fld.text_of("repeat").is_some_and(|t| t.trim() == "Y") {
            note(format!(
                "field `{name}` repeats the previous value when empty in Hop; this is not carried over"
            ));
        }
        declared.push(fld);
        fields.push((name, path));
    }
    hoppin_engine::xml::check(&lp, &fields)?;
    if e.text_of("limit").is_some_and(|l| l.trim() != "0") {
        note("the row limit is not carried over".into());
    }
    if yes("rownum") || yes("include") {
        note("the row number and file name fields are not carried over".into());
    }
    let kind = if from_field {
        let column = e
            .text_of("XmlField")
            .map(str::trim)
            .ok_or("no XML field is set")?
            .to_string();
        StepKind::XmlExplode {
            column,
            r#loop: lp,
            fields,
            from_file: yes("IsAFile"),
        }
    } else {
        StepKind::XmlInput {
            headers: Vec::new(),
            file,
            r#loop: lp,
            fields,
        }
    };
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }];
    out.extend(super::text::declared_conversions(
        &s.name, &declared, false,
    )?);
    Ok(out)
}

/// Get file names (one folder, files listed in the transform) as `file-list`.
/// A Hop file mask (a Java regular expression) as a `file-list` pattern
/// with `*` and `?` when it can be one, else as `regex`.
pub(super) fn name_match(mask: &str) -> Result<(String, Option<String>), String> {
    if mask.is_empty() {
        return Ok(("*".into(), None));
    }
    if let Some(glob) = crate::import_wf::regex_to_glob(mask) {
        return Ok((glob, None));
    }
    regex::Regex::new(mask).map_err(|e| {
        format!("the file mask `{mask}` is not a regular expression Hoppin reads: {e}")
    })?;
    Ok(("*".into(), Some(mask.to_string())))
}
