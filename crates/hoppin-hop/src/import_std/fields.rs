//! Transforms that add, fill and split fields.

use super::*;

pub(super) fn checksum(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let kind = txt(e, "checksumtype").unwrap_or("CRC32");
    let func = match kind.to_ascii_uppercase().as_str() {
        "CRC32" => "crc32",
        "ADLER32" => "adler32",
        "MD5" => "md5",
        "SHA-1" | "SHA1" => "sha1",
        "SHA-256" | "SHA256" => "sha256",
        "SHA-384" | "SHA384" => "sha384",
        "SHA-512" | "SHA512" => "sha512",
        other => return Err(format!("checksum type {other} is not supported")),
    };
    let target = txt(e, "resultfieldName")
        .or_else(|| txt(e, "resultFieldName"))
        .ok_or("no result field")?;
    let names: Vec<String> = fields(e)
        .iter()
        .filter_map(|f| txt(f, "name"))
        .map(column)
        .collect();
    if names.is_empty() {
        return Err("no fields listed (Hop then uses every field); list them".into());
    }
    // Hop sums a Number as Java writes it (`7.0`).
    if flag(e, "compatibilityMode") {
        notes.push(format!(
            "{}: the checksum's compatibility mode is not reproduced, so sums over dates or Booleans differ",
            s.name
        ));
    }
    let values: Vec<String> = names
        .iter()
        .map(|n| format!("hop_to_string({n}, 'java')"))
        .collect();
    // Hop hashes the prefix, the values that are not NULL with the separator
    // between them, and the suffix.
    let raw = |key: &str| e.raw_text_of(key).filter(|v| !v.is_empty());
    let (prefix, separator, suffix) = (raw("prefix"), raw("separator"), raw("suffix"));
    let mut parts: Vec<String> = prefix.map(text).into_iter().collect();
    for (i, value) in values.iter().enumerate() {
        if let Some(separator) = separator.filter(|_| i > 0) {
            parts.push(format!(
                "if(coalesce({}) is null or {value} is null, '', {})",
                [&values[..i], &["null".to_string()][..]]
                    .concat()
                    .join(", "),
                text(separator)
            ));
        }
        parts.push(value.clone());
    }
    parts.extend(suffix.map(text));
    let mut expr = format!("{func}({})", parts.join(", "));
    // The separator's `''` alone is not a value: nothing gives NULL, as in Hop.
    if separator.is_some() && values.len() > 1 && prefix.is_none() && suffix.is_none() {
        expr = format!("if(coalesce({}) is null, null, {expr})", values.join(", "));
    }
    if !matches!(func, "crc32" | "adler32") {
        match txt(e, "resultType").unwrap_or("hexadecimal") {
            "hexadecimal" => {}
            // Hop's "string": the bytes in decimal, joined with `-`.
            "string" => expr = format!("hex_bytes({expr})"),
            other => notes.push(format!(
                "{}: the checksum is written as hexadecimal text, not as {other}",
                s.name
            )),
        }
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc {
            columns: vec![(target.to_string(), expr)],
        },
        note: None,
    }])
}

/// Coalesce: the first non-empty value of several fields.
pub(super) fn coalesce(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    let mut remove = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a result field without a name")?;
        let inputs: Vec<&str> = txt(f, "input")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect();
        if inputs.is_empty() {
            return Err(format!("field `{name}`: no input fields"));
        }
        let args: Vec<String> = inputs
            .iter()
            .map(|i| {
                let input = column(i);
                if flag(e, "empty_is_null") {
                    format!("hop_empty_to_null({input})")
                } else {
                    input
                }
            })
            .collect();
        // coalesce() needs two arguments.
        let expr = if args.len() == 1 {
            args[0].clone()
        } else {
            format!("coalesce({})", args.join(", "))
        };
        columns.push((name.to_string(), expr));
        if let Some(t) = txt(f, "type").filter(|t| *t != "None") {
            let ty = hop_type(t, None, None).ok_or_else(|| format!("type {t} is not supported"))?;
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(&ty)?,
            ));
        }
        if flag(f, "remove") {
            for i in inputs {
                if i != name && !remove.iter().any(|r: &String| r == i) {
                    remove.push(i.to_string());
                }
            }
        }
    }
    if columns.is_empty() {
        return Err("no fields".into());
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
    if !remove.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "remove"),
            kind: StepKind::Remove { columns: remove },
            note: None,
        });
    }
    Ok(out)
}

pub(crate) fn concat_fields(
    s: &Step,
    notes: &mut Vec<String>,
    carried: Option<&crate::import::Formats>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let cf = e.child("ConcatFields");
    let target = cf
        .and_then(|c| txt(c, "targetFieldName"))
        .ok_or("no target field")?;
    let list = fields(e);
    let names: Vec<&str> = list.iter().filter_map(|f| txt(f, "name")).collect();
    if names.is_empty() {
        return Err("no fields to join".into());
    }
    // The mask of the transform's own field, used only for a value whose
    // format is not known. Hop writes a Number with no format as `7.0`.
    let mask = |f: &Element| -> Option<String> {
        let format = txt(f, "format").filter(|x| !x.is_empty());
        match (txt(f, "type").unwrap_or("String"), format) {
            ("Number", None) => Some("0.0#########".into()),
            ("Number" | "Integer" | "BigNumber", Some(x))
                if x != "#" && hoppin_engine::supports_hop_number_mask(x) =>
            {
                Some(x.into())
            }
            ("Date" | "Timestamp", Some(x))
                if hoppin_engine::funcs::check_date_pattern(x).is_ok() =>
            {
                Some(x.replace('\'', "''"))
            }
            _ => None,
        }
    };
    if list.iter().any(|f| {
        (mask(f).is_none() && txt(f, "format").is_some_and(|x| x != "#"))
            || txt(f, "trim_type").is_some_and(|x| x != "none")
    }) {
        notes.push(format!(
            "{}: field formats and trimming are not applied; values are joined as they are",
            s.name
        ));
    }
    let values: Vec<String> = list
        .iter()
        .filter_map(|f| {
            let name = txt(f, "name")?;
            // Hop writes a value with the format it carries, not with the
            // format of this transform's field.
            let ty = txt(f, "type").unwrap_or("String");
            let col = column(name);
            let with = |mask: &str| format!("hop_to_string({col}, '{mask}')");
            let value = match carried.and_then(|all| all.get(name)) {
                Some(c) if c.as_read => col.clone(),
                Some(c) if !c.mask.is_empty() => with(&c.mask.replace('\'', "''")),
                found => match ty {
                    "Boolean" => format!("if({col} is null, null, if({col}, 'Y', 'N'))"),
                    "Number" if found.is_some() => with("0.0#########"),
                    "BigNumber" if found.is_some() => with("0.0###################"),
                    _ if found.is_some() => col.clone(),
                    _ => mask(f).map_or_else(|| col.clone(), |m| with(&m)),
                },
            };
            Some(match f.raw_text_of("nullif") {
                Some(default) => format!("coalesce(to_text({value}), {})", text(default)),
                None => value,
            })
        })
        .collect();
    // A separator or enclosure may be a space: not trimmed.
    let sep = e.raw_text_of("separator").unwrap_or_default();
    let enc = e.raw_text_of("enclosure").unwrap_or_default();
    let forced = flag(e, "enclosure_forced") || flag(e, "force_enclosure");
    let expr = if forced && !enc.is_empty() {
        let doubled = if flag(e, "enclosure_fix_disabled") {
            enc.to_string()
        } else {
            format!("{enc}{enc}")
        };
        let parts: Vec<String> = values
            .iter()
            .map(|n| {
                format!(
                    "{}, replace(to_text({}), {}, {}), {}",
                    text(enc),
                    n,
                    text(enc),
                    text(&doubled),
                    text(enc)
                )
            })
            .collect();
        format!("concat({})", parts.join(&format!(", {}, ", text(sep))))
    } else {
        // Without force_enclosure, Hop joins the values as they are.
        format!(
            "csv_line({}, {}, {})",
            text(sep),
            text(""),
            values.join(", ")
        )
    };
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc {
            columns: vec![(target.to_string(), expr)],
        },
        note: None,
    }];
    if cf.is_some_and(|c| flag(c, "removeSelectedFields")) {
        out.push(StepDef {
            name: crate::import::named(&s.name, "remove"),
            kind: StepKind::Remove {
                columns: names.iter().map(|n| n.to_string()).collect(),
            },
            note: None,
        });
    }
    Ok(out)
}

/// Hop's Repeat fields as `repeat`.
pub(super) fn repeat_fields(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let group: Vec<String> = e
        .child("group_fields")
        .map(|g| {
            g.children_named("group_field")
                .map(|f| f.text.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut columns = Vec::new();
    for f in e
        .child("repeats")
        .map(|r| r.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let from = txt(f, "source_field").ok_or("a field without a source")?;
        let to = txt(f, "target_field").unwrap_or(from);
        let take = match txt(f, "type").unwrap_or("previous") {
            "previous" => hoppin_engine::repeat::Take::First,
            "previous_when_null" => hoppin_engine::repeat::Take::NotNull,
            "current_when_indicated" => {
                let ind = txt(f, "indicator_field_name")
                    .ok_or_else(|| format!("`{to}`: no indicator field"))?;
                let value = f.raw_text_of("indicator_value").unwrap_or("");
                hoppin_engine::repeat::Take::HopWhen {
                    indicator: ind.to_string(),
                    value: value.to_string(),
                }
            }
            other => {
                return Err(format!(
                    "`{to}`: repeat type `{other}` is not supported yet"
                ));
            }
        };
        columns.push(hoppin_engine::repeat::RepeatColumn {
            to: to.to_string(),
            from: from.to_string(),
            take,
        });
    }
    if columns.is_empty() {
        return Err("no fields to repeat".into());
    }
    if columns
        .iter()
        .any(|c| matches!(c.take, hoppin_engine::repeat::Take::HopWhen { .. }))
    {
        notes.push(format!("{}: indicated Repeat Fields requires a text indicator in Hoppin; verify indicator field types", s.name));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Repeat { group, columns },
        note: None,
    }])
}

/// Hop's Generate random value: one `calc` column per field.
pub(super) fn random_value(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if txt(e, "seed").is_some() {
        notes.push(format!(
            "{}: the seed is not carried over; values differ on each run",
            s.name
        ));
    }
    let mut columns = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        let ty = txt(f, "type").unwrap_or("");
        let expr = match ty.to_ascii_lowercase().as_str() {
            "random number" => "random()",
            "random integer" => "random_int()",
            "random string" => "random_text()",
            "random uuid" | "random uuid4" => "uuid()",
            other => {
                return Err(format!(
                    "field `{name}`: random type `{other}` is not supported yet"
                ));
            }
        };
        columns.push((name.to_string(), expr.to_string()));
    }
    if columns.is_empty() {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }])
}

/// Hop's Fake makes up values with the Java faker library; Hoppin has its own
/// short English lists for the common topics.
pub(super) fn fake(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let locale = txt(e, "locale").unwrap_or("en");
    if !locale.starts_with("en") {
        return Err(format!(
            "made-up values in locale `{locale}` are not supported yet"
        ));
    }
    let mut columns = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        let (ty, topic) = (txt(f, "type").unwrap_or(""), txt(f, "topic").unwrap_or(""));
        let range: Vec<i64> = f
            .child("arguments")
            .map(|a| {
                a.children_named("argument")
                    .filter_map(|a| a.text_of("value")?.trim().parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        if ty.eq_ignore_ascii_case("number")
            && topic == "numberBetween"
            && let [low, high] = range[..]
            && low < high
        {
            columns.push((name.to_string(), format!("fake('number:{low}:{high}')")));
            continue;
        }
        let kind = match (ty.to_ascii_lowercase().as_str(), topic) {
            ("name", "firstName") => "first_name",
            ("name", "lastName") => "last_name",
            ("name", "fullName" | "name") => "full_name",
            ("name", "username") => "username",
            ("book", "author") => "author",
            ("book", "title") => "title",
            ("book", "genre") => "genre",
            ("book", "publisher") => "publisher",
            ("company", "name") => "company",
            ("company", "industry") => "industry",
            ("phonenumber", "phoneNumber") => "phone_number",
            ("number", "randomDigit") => "digit",
            ("number", "randomNumber") => "number",
            ("crypto", "md5") => "md5",
            _ => {
                return Err(format!(
                    "field `{name}`: made-up `{ty}` `{topic}` is not supported yet"
                ));
            }
        };
        columns.push((name.to_string(), format!("fake('{kind}')")));
    }
    if columns.is_empty() {
        return Err("no fields to make up".into());
    }
    notes.push(format!(
        "{}: made-up values come from Hoppin's own lists and differ from Hop's",
        s.name
    ));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }])
}

/// `000042` → `42`, `-007` → `-7`, `000` → `0`; other text as it is.
pub(super) fn without_leading_zeros(v: &str) -> String {
    let (sign, digits) = match v.trim().strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", v.trim()),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return v.to_string();
    }
    let rest = digits.trim_start_matches('0');
    if rest.is_empty() {
        "0".into()
    } else {
        format!("{sign}{rest}")
    }
}

pub(super) fn value_mapper(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let source = txt(e, "field_to_use").ok_or("no field to map")?.to_string();
    let target = txt(e, "target_field").map(str::to_string);
    let mut values = Vec::new();
    for f in fields(e) {
        values.push((
            f.raw_text_of("source_value").unwrap_or("").to_string(),
            f.raw_text_of("target_value").unwrap_or("").to_string(),
        ));
    }
    if values.is_empty() {
        return Err("no values to map".into());
    }
    let keep = flag(e, "keep_original_value_on_non_match");
    let default = if keep {
        None
    } else {
        e.raw_text_of("non_match_default").map(str::to_string)
    };
    let map = |column: String, to: Option<String>| StepDef {
        name: s.name.clone(),
        kind: StepKind::Map {
            column,
            to,
            values: values.clone(),
            default: default.clone(),
        },
        note: None,
    };
    // Hop reads an empty target value as NULL.
    let written = target.clone().unwrap_or_else(|| source.clone());
    let empty = values.iter().any(|(k, v)| v.is_empty() && !k.is_empty());
    // Hop matches the text of the value (`Y`, `0.0`).
    let text_into = |to: &str| StepDef {
        name: named(&s.name, "text"),
        kind: StepKind::Calc {
            columns: vec![(
                to.to_string(),
                format!("hop_to_string({}, '')", column(&source)),
            )],
        },
        note: None,
    };
    const TEXT: &str = "__hop_mapped";
    let mut out = match target {
        // Hop keeps the original value in the new column: copy it, then
        // map the copy in place.
        Some(t) if keep => vec![text_into(&t), map(t, None)],
        Some(t) if t != source => vec![
            text_into(TEXT),
            map(TEXT.to_string(), Some(t)),
            StepDef {
                name: named(&s.name, "drop text"),
                kind: StepKind::Remove {
                    columns: vec![TEXT.to_string()],
                },
                note: None,
            },
        ],
        t => vec![text_into(&source), map(source.clone(), t)],
    };
    if empty {
        out.push(StepDef {
            name: named(&s.name, "empty is NULL"),
            kind: StepKind::Calc {
                columns: vec![(
                    written.clone(),
                    format!("null_if({}, '')", column(&written)),
                )],
            },
            note: None,
        });
    }
    Ok(out)
}

pub(super) fn if_null(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if flag(e, "selectValuesType") {
        return value_type_null::import(s, notes);
    }
    let mut columns = Vec::new();
    let mut all = None;
    if flag(e, "selectFields") {
        for f in fields(e) {
            let name = txt(f, "name").ok_or("a field without a name")?;
            let value = if flag(f, "set_empty_string") {
                String::new()
            } else {
                f.text_of("value").unwrap_or("").to_string()
            };
            columns.push((name.to_string(), value));
        }
    } else {
        all = Some(if flag(e, "setEmptyStringAll") {
            String::new()
        } else {
            e.text_of("replaceAllByValue").unwrap_or("").to_string()
        });
    }
    if e.children_named("fields")
        .flat_map(|f| f.children_named("field"))
        .any(|f| txt(f, "mask").is_some())
        || txt(e, "replaceAllMask").is_some()
    {
        notes.push(format!(
            "{}: masks are not used; values are read like input data",
            s.name
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::IfNull { columns, all },
        note: None,
    }])
}

pub(super) fn sequence(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let int = |k: &str, default: i64| -> Result<i64, String> {
        match txt(e, k) {
            None => Ok(default),
            Some(v) => v.parse().map_err(|_| {
                format!("`{k}` = {v} is not a whole number (variables are not supported here yet)")
            }),
        }
    };
    let kind = if s.type_id == "Sequence" {
        if flag(e, "use_database") {
            return Err("database sequences are not supported yet".into());
        }
        if txt(e, "configuration_transform").is_some() {
            return Err(
                "reading the start and increment from another transform is not supported yet"
                    .into(),
            );
        }
        let increment = int("increment_by", 1)?;
        if increment == 0 {
            return Err("the increment is 0".into());
        }
        let start = int("start_at", 1)?;
        // Hop only starts again when the maximum lies beyond the start in
        // the direction it counts.
        let max = txt(e, "max_value")
            .map(|_| int("max_value", 0))
            .transpose()?
            .filter(|max| {
                if increment > 0 {
                    *max > start
                } else {
                    *max < start
                }
            });
        StepKind::Sequence {
            column: txt(e, "valuename")
                .ok_or("no field name for the sequence")?
                .to_string(),
            start,
            increment,
            max,
            reset: Vec::new(),
        }
    } else {
        StepKind::Sequence {
            column: txt(e, "resultfieldName")
                .ok_or("no result field")?
                .to_string(),
            start: int("start", 1)?,
            increment: int("increment", 1)?,
            max: None,
            reset: fields(e)
                .into_iter()
                .filter_map(|f| txt(f, "name").map(str::to_string))
                .collect(),
        }
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }])
}

pub(super) fn field_splitter(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let quoted_column = crate::import::column;
    let text = |v: &str| crate::import::literal(v, "String");
    let column = txt(e, "splitfield").ok_or("no field to split")?;
    let separator = e
        .child("delimiter")
        .map(|d| d.text.clone())
        .unwrap_or_default();
    if separator.is_empty() {
        return Err("splitting by position (no delimiter) is not supported yet".into());
    }
    let enclosure = txt(e, "enclosure");
    let escape = e.raw_text_of("escape_string");
    if enclosure.is_some() || escape.is_some() {
        if fields(e).iter().any(|f| txt(f, "id").is_some()) {
            return Err(
                "Field Splitter with enclosure or escape and field IDs is not supported".into(),
            );
        }
        let mut into = Vec::new();
        for f in fields(e) {
            let name = txt(f, "name").ok_or("a field without a name")?;
            if txt(f, "type").is_some_and(|t| t != "String" && t != "None") {
                return Err(format!(
                    "field `{name}` requires a non-string conversion, which is not supported in enclosure or escape mode"
                ));
            }
            if ["nullif", "ifnull", "format", "group", "decimal", "currency"]
                .iter()
                .any(|k| txt(f, k).is_some())
                || txt(f, "trimtype").is_some_and(|v| v != "none")
            {
                return Err(format!(
                    "field `{name}` uses conversion or trimming options that are not supported in enclosure or escape mode"
                ));
            }
            into.push(name.to_string());
        }
        if into.is_empty() {
            return Err("no fields to split into".into());
        }
        if enclosure.is_some() {
            notes.push(format!("{}: enclosure is retained as in Hop's default; HOP_SPLIT_FIELDS_REMOVE_ENCLOSURE is not applied", s.name));
        }
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::HopFieldSplit {
                column: column.to_string(),
                separator,
                enclosure: enclosure.unwrap_or_default().to_string(),
                escape: escape.map(str::to_string),
                into,
                keep: flag(e, "keep_split_field"),
            },
            note: None,
        }]);
    }
    if fields(e).iter().any(|f| txt(f, "id").is_some()) {
        return split_by_id(s, column, &separator);
    }
    let mut into = Vec::new();
    let mut values = Vec::new();
    let mut casts = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        // Hop trims, then applies "null if" and "if null", then converts.
        let mut value = match txt(f, "trimtype") {
            Some("left") => format!("ltrim({})", quoted_column(name)),
            Some("right") => format!("rtrim({})", quoted_column(name)),
            Some("both") => format!("trim({})", quoted_column(name)),
            _ => quoted_column(name),
        };
        if let Some(marker) = f.raw_text_of("nullif").filter(|m| !m.is_empty()) {
            value = format!("null_if({value}, {})", text(marker));
        }
        if let Some(other) = f.raw_text_of("ifnull").filter(|m| !m.is_empty()) {
            value = format!("coalesce(hop_empty_to_null({value}), {})", text(other));
        }
        if txt(f, "type").is_some_and(|t| t != "String" && t != "None") {
            match crate::import::text::text_input_type(f, name) {
                Ok(typed) if typed.cast.is_some() => {
                    let (converted, cast) = crate::import::text::typed_value(value, &typed);
                    value = converted;
                    if let Some(cast) = cast {
                        casts.push((name.to_string(), cast));
                    }
                }
                _ => notes.push(format!(
                    "{}: `{name}` is text; add a cast step where its type matters",
                    s.name
                )),
            }
        }
        if value != quoted_column(name) {
            values.push((name.to_string(), value));
        }
        into.push(name.to_string());
    }
    if into.is_empty() {
        return Err("no fields to split into".into());
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Split {
            column: column.to_string(),
            separator,
            regex: false,
            into,
            keep: flag(e, "keep_split_field"),
            append: flag(e, "keep_split_field"),
        },
        note: None,
    }];
    if !values.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "values"),
            kind: StepKind::Calc { columns: values },
            note: None,
        });
    }
    if !casts.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(out)
}

/// Field splitter with IDs: each field takes the part that starts with its
/// ID (`a=100` for ID `a=`), wherever it is; the ID is removed when asked.
pub(super) fn split_by_id(s: &Step, column_name: &str, sep: &str) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let esc = |x: &str| regex_escape(x).replace('\'', "''");
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        let id = txt(f, "id").ok_or_else(|| format!("field `{name}` has no ID while others do"))?;
        let part = format!("[^{}]*", esc(sep));
        let pattern = if flag(f, "idrem") {
            format!("(?:^|{}){}({part})", esc(sep), esc(id))
        } else {
            format!("(?:^|{})({}{part})", esc(sep), esc(id))
        };
        columns.push((
            name.to_string(),
            format!(
                "null_if(regex_extract({}, '{pattern}'), '')",
                column(column_name)
            ),
        ));
        if let Some(t) = txt(f, "type").filter(|t| *t != "String" && *t != "None") {
            let ty = hop_type(t, txt(f, "length"), txt(f, "precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(&ty)?,
            ));
        }
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }];
    if !casts.is_empty() {
        out.push(StepDef {
            name: crate::import::named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    if !flag(e, "keep_split_field") {
        out.push(StepDef {
            name: crate::import::named(&s.name, "remove"),
            kind: StepKind::Remove {
                columns: vec![column_name.to_string()],
            },
            note: None,
        });
    }
    Ok(out)
}

pub(super) fn regex_escape(x: &str) -> String {
    let mut o = String::new();
    for c in x.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}
