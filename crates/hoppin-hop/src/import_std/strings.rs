//! String, regex and replace transforms.

use super::*;

/// Hop Regex Evaluation in the subset that can be represented by calc.
pub(super) fn regex_eval(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let input = txt(e, "matcher").ok_or("no field to match")?;
    // Preserve whitespace: it is part of the regular expression.
    let script = e.raw_text_of("script").ok_or("no regular expression")?;
    if flag(e, "usevar") {
        return Err("regular expressions with Hop variables are not supported yet".into());
    }
    for setting in ["canoneq", "comment", "unix"] {
        if flag(e, setting) {
            return Err(format!("regex option `{setting}` is not supported yet"));
        }
    }
    let mut flags = String::new();
    if flag(e, "caseinsensitive") {
        flags.push('i');
    }
    if flag(e, "multiline") {
        flags.push('m');
    }
    if flag(e, "dotall") {
        flags.push('s');
    }
    let prefix = if flags.is_empty() {
        String::new()
    } else {
        format!("(?{flags})")
    };
    let pattern = format!(r"{prefix}\A(?:{script})\z");
    let compiled = regex::Regex::new(&pattern)
        .map_err(|err| format!("regular expression is not supported: {err}"))?;
    let groups = if flag(e, "allowcapturegroups") {
        fields(e)
    } else {
        Vec::new()
    };
    if flag(e, "allowcapturegroups") && compiled.captures_len() - 1 != groups.len() {
        return Err("the number of capture fields does not match the expression".into());
    }
    if !groups.is_empty() && flag(e, "replacefields") {
        return Err("replacing existing capture fields is not supported yet".into());
    }
    let result = txt(e, "resultfieldname");
    let mut names = Vec::new();
    if let Some(name) = result {
        names.push(name);
    }
    for f in &groups {
        let name = txt(f, "name").ok_or("a capture field has no name")?;
        if name == input || names.contains(&name) {
            return Err(format!("capture field `{name}` overlaps another field"));
        }
        if txt(f, "type").is_some_and(|t| t != "String" && t != "None") {
            return Err(format!("capture field `{name}` is not a string"));
        }
        if ["nullif", "ifnull", "format", "group", "decimal", "currency"]
            .iter()
            .any(|k| f.raw_text_of(k).is_some_and(|v| !v.is_empty()))
            || txt(f, "trimtype").is_some_and(|t| t != "none")
            || ["length", "precision"]
                .iter()
                .any(|k| txt(f, k).is_some_and(|v| v != "-1"))
        {
            return Err(format!(
                "capture field `{name}` has unsupported conversion or metadata settings"
            ));
        }
        names.push(name);
    }
    if !groups.is_empty() && result == Some(input) {
        return Err("the match result replaces the input needed by capture fields".into());
    }
    // Hop's default treats empty strings as null for string evaluation.
    let src = column(input);
    let pattern = text(&pattern);
    let mut columns = Vec::new();
    if let Some(name) = result {
        columns.push((
            name.to_string(),
            format!("if(length({src}) = 0, false, coalesce(regex_match({src}, {pattern}), false))"),
        ));
    }
    for (i, field) in groups.iter().enumerate() {
        let name = txt(field, "name").unwrap();
        columns.push((
            name.to_string(),
            format!(
                "if(length({src}) = 0, null, regex_extract({src}, {pattern}, {}))",
                i + 1
            ),
        ));
    }
    notes.push(format!("{}: Java and Rust regex behavior can differ, especially for Unicode; empty strings follow Hop's default null setting; verify output matches Hop", s.name));
    if !flag(e, "replacefields") {
        notes.push(format!(
            "{}: output field names must be new; Hoppin cannot retain duplicate column names",
            s.name
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: if columns.is_empty() {
            StepKind::Pass
        } else {
            StepKind::Calc { columns }
        },
        note: None,
    }])
}

pub(super) fn string_operation(f: &Element) -> Result<(String, String), String> {
    let input = txt(f, "in_stream_name").ok_or("a field without a name")?;
    let mut x = column(input);
    match txt(f, "trim_type").unwrap_or("none") {
        "left" => x = format!("ltrim({x})"),
        "right" => x = format!("rtrim({x})"),
        "both" => x = format!("trim({x})"),
        _ => {}
    }
    match txt(f, "lower_upper").unwrap_or("none") {
        "lower" => x = format!("lower({x})"),
        "upper" => x = format!("upper({x})"),
        _ => {}
    }
    let pad = |side: &str, x: &str| -> Result<String, String> {
        let len = f
            .raw_text_of("pad_len")
            .ok_or(format!("`{input}`: padding needs a length"))?;
        if len.contains("${") {
            return Err(format!(
                "`{input}`: variable padding length is not supported yet"
            ));
        }
        // Hop parses invalid lengths as -1; non-positive lengths do not pad.
        let len = len.parse::<i32>().unwrap_or(-1);
        if len <= 0 {
            return Ok(x.to_string());
        }
        let c = f.raw_text_of("pad_char").unwrap_or("");
        if c.contains("${") {
            return Err(format!(
                "`{input}`: variable padding text is not supported yet"
            ));
        }
        let func = if side == "pad_left" {
            "hop_pad_left"
        } else {
            "hop_pad_right"
        };
        Ok(format!("{func}({x}, {len}, {})", text(c)))
    };
    match txt(f, "padding_type").unwrap_or("none") {
        "left" => x = pad("pad_left", &x)?,
        "right" => x = pad("pad_right", &x)?,
        _ => {}
    }
    if flag(f, "init_cap") {
        x = format!("hop_init_cap({x})");
    }
    match txt(f, "mask_xml").unwrap_or("none") {
        "none" => {}
        "escapexml" => x = format!("hop_escape_xml10({x})"),
        "cdata" => x = format!("hop_xml_cdata({x})"),
        mode => {
            return Err(format!(
                "`{input}`: escaping mode `{mode}` is not supported yet"
            ));
        }
    }
    match txt(f, "digits").unwrap_or("none") {
        "digits_only" => x = format!("regex_replace({x}, '\\P{{Nd}}', '')"),
        "remove_digits" => x = format!("regex_replace({x}, '\\p{{Nd}}', '')"),
        _ => {}
    }
    let special = match txt(f, "remove_special_characters").unwrap_or("none") {
        "cr" => Some(r"\r"),
        "lf" => Some(r"\n"),
        "crlf" => Some(r"[\r\n]"),
        "tab" => Some(r"\t"),
        "espace" | "space" => Some(" "),
        _ => None,
    };
    if let Some(re) = special {
        x = format!("regex_replace({x}, '{re}', '')");
    }
    let output = txt(f, "out_stream_name").unwrap_or(input);
    Ok((output.to_string(), x))
}

/// Escapes regular expression characters.
pub(super) fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(super) fn replace_string(f: &Element) -> Result<(String, String), String> {
    let input = txt(f, "in_stream_name").ok_or("a field without a name")?;
    // Search text is data, including leading, trailing and whitespace-only text.
    let search = f.raw_text_of("replace_string").unwrap_or("");
    if search.is_empty() {
        return Err(format!("`{input}`: nothing to search for"));
    }
    let regex = flag(f, "use_regex");
    let mut pattern = if regex {
        search.to_string()
    } else {
        escape(search)
    };
    if flag(f, "whole_word") {
        // Java's `\b` sees ASCII letters only unless the step asks for Unicode.
        pattern = if flag(f, "is_unicode") {
            format!(r"\b(?:{pattern})\b")
        } else {
            format!(r"(?-u:\b)(?:{pattern})(?-u:\b)")
        };
    }
    if !flag(f, "case_sensitive") {
        pattern = format!("(?i){pattern}");
    }
    let replacement = if let Some(field) = txt(f, "replace_field_by_string") {
        if !regex {
            return Ok((
                txt(f, "out_stream_name").unwrap_or(input).to_string(),
                format!(
                    "regex_replace({}, {}, {}, true)",
                    column(input),
                    text(&pattern),
                    column(field)
                ),
            ));
        }
        column(field)
    } else if flag(f, "set_empty_string") {
        text("")
    } else {
        // Spaces count: Hop replaces with " " as written.
        let by = f.raw_text_of("replace_by_string").unwrap_or("");
        if !regex {
            return Ok((
                txt(f, "out_stream_name").unwrap_or(input).to_string(),
                format!(
                    "regex_replace({}, {}, {}, true)",
                    column(input),
                    text(&pattern),
                    text(by)
                ),
            ));
        }
        // Java's `$1` is `${1}` here (so `$1a` stays group 1 then `a`), and
        // Java's `\x` is the character `x` itself.
        let mut out = String::new();
        let mut chars = by.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '$' && chars.peek().is_some_and(char::is_ascii_digit) {
                out.push_str("${");
                out.push(chars.next().unwrap_or('0'));
                out.push('}');
            } else if c == '\\' {
                match chars.next() {
                    Some('$') => out.push_str("$$"),
                    Some(next) => out.push(next),
                    None => return Err(format!("`{input}`: the replacement ends with `\\`")),
                }
            } else {
                out.push(c);
            }
        }
        text(&out)
    };
    let output = txt(f, "out_stream_name").unwrap_or(input);
    Ok((
        output.to_string(),
        format!(
            "regex_replace({}, {}, {replacement})",
            column(input),
            text(&pattern)
        ),
    ))
}

pub(super) fn string_cut(f: &Element) -> Result<(String, String), String> {
    let input = txt(f, "in_stream_name").ok_or("a field without a name")?;
    let num = |k: &str| -> Result<Option<i64>, String> {
        txt(f, k)
            .map(|v| {
                v.parse::<i64>()
                    .map_err(|_| format!("`{input}`: {k} is `{v}`, not a number"))
            })
            .transpose()
    };
    let from = num("cut_from")?.unwrap_or(0);
    let to = num("cut_to")?.unwrap_or(0);
    if i32::try_from(from).is_err() || i32::try_from(to).is_err() {
        return Err(format!(
            "`{input}`: cut positions must fit a 32-bit integer"
        ));
    }
    let expr = format!("hop_string_cut({}, {from}, {to})", column(input));
    let output = txt(f, "out_stream_name").unwrap_or(input);
    Ok((output.to_string(), expr))
}
