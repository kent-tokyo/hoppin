//! Import of Hop's value transforms (Calculator, String operations,
//! Replace in string, Value mapper, If null, ...) as `calc`, `map` and
//! `if-null` steps.

#[cfg(test)]
#[path = "validator_only_null_tests.rs"]
mod validator_only_null_tests;

#[cfg(test)]
#[path = "calculator_calendar_tests.rs"]
mod calculator_calendar_tests;

#[cfg(test)]
#[path = "unique_consecutive_tests.rs"]
mod unique_consecutive_tests;

use hoppin_engine::definition::{PivotColumn, StepDef, StepKind};

use crate::import::{column, hop_type, literal, named};
use crate::model::Step;
use crate::xml::Element;

#[cfg(test)]
#[path = "week_number_tests.rs"]
mod week_number_tests;

/// Text of a child element; `None` when missing or empty.
fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).map(str::trim).filter(|t| !t.is_empty())
}

fn flag(e: &Element, name: &str) -> bool {
    matches!(
        txt(e, name).map(|t| t.to_ascii_lowercase()).as_deref(),
        Some("y" | "yes" | "true")
    )
}

#[cfg(test)]
#[path = "hop_group_separator_tests.rs"]
mod hop_group_separator_tests;

fn fields(e: &Element) -> Vec<&Element> {
    e.child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default()
}

/// Add a checksum: a `calc` with `md5(...)`, `crc32(...)` and so on over
/// the listed fields.
#[cfg(test)]
#[path = "hop_group_newline_tests.rs"]
mod hop_group_newline_tests;

fn checksum(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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
    let mut expr = format!("{func}({})", names.join(", "));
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

#[cfg(test)]
#[path = "coalesce_empty_tests.rs"]
mod coalesce_empty_tests;

/// Coalesce: the first non-empty value of several fields.
fn coalesce(s: &Step) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
#[path = "hop_concat_delimiter_spaces_tests.rs"]
mod hop_concat_delimiter_spaces_tests;

/// Concat fields: a `calc` column joining the fields like a CSV line.
#[cfg(test)]
#[path = "hop_concat_null_tests.rs"]
mod hop_concat_null_tests;

fn concat_fields(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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
    if list.iter().any(|f| {
        txt(f, "format").is_some_and(|x| x != "#")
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
            let value = column(name);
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

/// A text literal for an expression.
fn text(s: &str) -> String {
    literal(s, "String")
}

/// Steps for one of the transforms this module handles; `None` for others.
pub(crate) fn standard(s: &Step, notes: &mut Vec<String>) -> Option<Result<Vec<StepDef>, String>> {
    let e = &s.element;
    let step = |kind: StepKind| StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    };
    let calc = |columns: Vec<(String, String)>| -> Result<Vec<StepDef>, String> {
        if columns.is_empty() {
            return Ok(vec![step(StepKind::Pass)]);
        }
        Ok(vec![step(StepKind::Calc { columns })])
    };
    Some(match s.type_id.as_str() {
        "Calculator" => calculator(s, notes),
        "RegexEval" => regex_eval(s, notes),
        "StringOperations" => {
            let fields = fields(e);
            let result = fields
                .iter()
                .map(|f| string_operation(f))
                .collect::<Result<Vec<_>, _>>()
                .and_then(calc);
            if result.is_ok()
                && fields
                    .iter()
                    .any(|f| matches!(txt(f, "padding_type"), Some("left" | "right")))
            {
                notes.push(format!("{}: Hop padding uses UTF-16 units; Hoppin rejects split surrogate pairs and lengths over 1000000 units", s.name));
            }
            result
        }
        "ReplaceString" => fields(e)
            .into_iter()
            .map(replace_string)
            .collect::<Result<Vec<_>, _>>()
            .and_then(calc),
        "StringCut" => {
            let fields = fields(e);
            let result = fields
                .iter()
                .map(|f| string_cut(f))
                .collect::<Result<Vec<_>, _>>()
                .and_then(calc);
            if result.is_ok()
                && fields.iter().any(|f| {
                    ["cut_from", "cut_to"]
                        .iter()
                        .any(|k| txt(f, k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) != 0)
                })
            {
                notes.push(format!("{}: String Cut rejects a cut that splits a UTF-16 surrogate pair; Hop can produce an unpaired surrogate", s.name));
            }
            result
        }
        "SetValueField" => crate::set_value_field::import(s),
        "SetValueConstant" => crate::set_value_constant::import(s, notes),
        "NullIf" => fields(e)
            .into_iter()
            .map(|f| {
                let name = txt(f, "name").ok_or("a field without a name")?;
                let value = f.raw_text_of("value").unwrap_or("");
                Ok((
                    name.to_string(),
                    format!("null_if({}, {})", column(name), text(value)),
                ))
            })
            .collect::<Result<Vec<_>, String>>()
            .and_then(calc),
        "Formula" => {
            let result = formula(s);
            if result.is_ok() {
                notes.push(format!("{}: verify Formula blank, #N/A, type conversion, rounding and numeric precision against Hop", s.name));
            }
            result
        }
        "NumberRange" => crate::number_range::import(s, notes),
        "ValueMapper" => value_mapper(s),
        "RowsToResult" => Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::ToResult,
            note: None,
        }]),
        "RowsFromResult" => from_result(s),
        // Rows handed in by the pipeline that runs this one (Kafka
        // consumer, ...): result rows in Hoppin.
        "Injector" => {
            notes.push(format!(
                "{}: the rows come from the pipeline that runs this one, as result rows (`from-result`)",
                s.name
            ));
            from_result(s)
        }
        // A sub-pipeline run on its own: its rows come from and go back
        // to the pipeline that runs it (Simple mapping imports place it
        // inline instead).
        "MappingInput" => {
            notes.push(format!(
                "{}: the rows come from the pipeline that runs this one, as result rows (`from-result`); a Simple mapping that calls this file places its transforms inline",
                s.name
            ));
            from_result(s)
        }
        "MappingOutput" => Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::ToResult,
            note: None,
        }]),
        "IfNull" => if_null(s, notes),
        "SortRows" => sort_rows(s, notes),
        // Rows from every input are merged by the hops; sorting them by the
        // same fields gives the merged order.
        "SortedMerge" => sort_rows(s, notes),
        "GroupBy" | "MemoryGroupBy" => group_by(s, &Default::default(), notes),
        "Unique" | "UniqueRowsByHashSet" => unique(s, notes),
        "MergeJoin" => merge_join(s, notes),
        "StreamLookup" => stream_lookup(s, notes),
        "SwitchCase" => switch_case(s),
        "Validator" => validator(s, notes),
        "ConcatFields" => concat_fields(s, notes),
        "Coalesce" => coalesce(s),
        "CheckSum" => checksum(s, notes),
        "Sequence" | "FieldsChangeSequence" => sequence(s),
        "FieldSplitter" => field_splitter(s, notes),
        "Flattener" => crate::hop_flatten::import(s),
        "SplitFieldToRows3" => split_to_rows(s),
        "Normaliser" => normaliser(s),
        "Denormaliser" => denormaliser(s, notes),
        "AnalyticQuery" => analytic_query(s),
        "MergeRows" => merge_rows(s),
        "DataGrid" | "RowGenerator" => grid(s, notes),
        "RandomValue" => random_value(s, notes),
        "FileExists" => (|| {
            if flag(e, "addresultfilenames") {
                return Err("adding existing files to result filenames is not supported".into());
            }
            notes.push(format!("{}: only local file paths are supported; remote URLs, non-text paths and unresolved variables are rejected; relative paths use the Hoppin definition folder", s.name));
            Ok(vec![step(StepKind::FileExists {
                column: txt(e, "filenamefield").ok_or("no filename field")?.into(),
                result: txt(e, "resultfieldname").ok_or("no result field")?.into(),
                file_type: if flag(e, "includefiletype") {
                    txt(e, "filetypefieldname").map(str::to_string)
                } else {
                    None
                },
            })])
        })(),
        "DetectLastRow" => Ok(vec![step(StepKind::DetectLastRow {
            column: txt(e, "resultfieldname").map(str::to_string),
        })]),
        "CloneRow" => (|| {
            let count_column = if flag(e, "nrcloneinfield") {
                Some(
                    txt(e, "nrclonefield")
                        .ok_or("no clone count field")?
                        .to_string(),
                )
            } else {
                None
            };
            let count = if count_column.is_some() {
                0
            } else {
                txt(e, "nrclones")
                    .unwrap_or("0")
                    .parse::<i64>()
                    .map_err(|_| "clone count must be an integer")?
            };
            let flag_name = if flag(e, "addcloneflag") {
                Some(
                    txt(e, "cloneflagfield")
                        .ok_or("no clone flag field")?
                        .to_string(),
                )
            } else {
                None
            };
            let number = if flag(e, "addclonenum") {
                Some(
                    txt(e, "clonenumfield")
                        .ok_or("no clone number field")?
                        .to_string(),
                )
            } else {
                None
            };
            Ok(vec![step(StepKind::CloneRows {
                count,
                count_column,
                flag: flag_name,
                number,
            })])
        })(),
        "RepeatFields" => repeat_fields(s, notes),
        "Abort" => {
            match txt(e, "abort_option") {
                Some("ABORT") | Some("SAFE_STOP") => notes.push(format!(
                    "{}: Hop stops the run without an error here ({}); Hoppin ends it with an error and writes nothing",
                    s.name,
                    txt(e, "abort_option").unwrap_or_default()
                )),
                _ => {}
            }
            let threshold = match txt(e, "row_threshold") {
                None => Ok(0),
                Some(t) => t
                    .parse::<u64>()
                    .map_err(|_| format!("the row threshold `{t}` is not a whole number")),
            };
            threshold.map(|threshold| {
                vec![step(StepKind::Abort {
                    threshold,
                    message: txt(e, "message").map(str::to_string),
                })]
            })
        }
        "WriteToLog" => {
            let limit = flag(e, "limitRows")
                .then(|| txt(e, "limitRowsNumber").and_then(|n| n.parse().ok()))
                .flatten();
            Ok(vec![step(StepKind::Log {
                columns: fields(e)
                    .into_iter()
                    .filter_map(|f| txt(f, "name").map(str::to_string))
                    .collect(),
                limit,
                message: txt(e, "logmessage").map(str::to_string),
            })])
        }
        "DetectEmptyStream" => Ok(vec![step(StepKind::DetectEmpty)]),
        "BlockingTransform" | "BlockUntilTransformsFinish" => {
            notes.push(format!(
                "{}: not needed in Hoppin (outputs are written together when the run ends); kept as a pass-through step",
                s.name
            ));
            Ok(vec![step(StepKind::Pass)])
        }
        "Append" => {
            let head = txt(e, "head_name").ok_or("no head transform");
            let tail = txt(e, "tail_name").ok_or("no tail transform");
            match (head, tail) {
                (Ok(head), Ok(tail)) => Ok(vec![step(StepKind::Append {
                    head: head.to_string(),
                    tail: tail.to_string(),
                    memory: None,
                })]),
                (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
            }
        }
        _ => return None,
    })
}

/// Data grid (rows in the transform) and Generate rows (one row, `limit`
/// times) as a `data-grid` step, then a `cast` for typed fields.
#[cfg(test)]
#[path = "repeat_indicator_tests.rs"]
mod repeat_indicator_tests;

/// Hop's Repeat fields as `repeat`.
fn repeat_fields(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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
fn random_value(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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

/// `000042` → `42`, `-007` → `-7`, `000` → `0`; other text as it is.
fn without_leading_zeros(v: &str) -> String {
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

#[cfg(test)]
#[path = "hop_generator_text_tests.rs"]
mod hop_generator_text_tests;

fn grid(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let fields = fields(e);
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    let mut dates: Vec<(String, String)> = Vec::new();
    let mut fixed: Vec<(usize, usize, usize)> = Vec::new();
    // Whole numbers written with leading zeros (format `000000`).
    let mut padded: Vec<usize> = Vec::new();
    for f in &fields {
        let name = txt(f, "name").ok_or("a field without a name")?;
        // A date with a format mask: read with that pattern (a time in the
        // mask makes it a timestamp, as Hop dates carry a time).
        if let (Some(t @ ("Date" | "Timestamp")), Some(mask)) = (txt(f, "type"), txt(f, "format"))
            && hoppin_engine::funcs::check_date_pattern(mask).is_ok()
        {
            let timed = t == "Timestamp" || mask.contains(['H', 'm', 's']);
            dates.push((
                name.to_string(),
                format!(
                    "{}({}, '{}')",
                    if timed { "to_timestamp" } else { "to_date" },
                    column(name),
                    mask.replace('\'', "''")
                ),
            ));
            columns.push(name.to_string());
            continue;
        }
        if txt(f, "type") == Some("Binary") {
            notes.push(format!(
                "{}: field `{name}` is binary in Hop; Hoppin keeps the text as written",
                s.name
            ));
            columns.push(name.to_string());
            continue;
        }
        if let Some(t) = txt(f, "type").filter(|t| *t != "String" && *t != "None") {
            let ty = hop_type(t, txt(f, "length"), txt(f, "precision"))
                .ok_or_else(|| format!("field `{name}`: type {t} is not supported"))?;
            // A number shown with fixed decimals (`0.00`): a decimal keeps
            // them ("2.50"), if every value fits (checked below).
            let scale = txt(f, "format")
                .filter(|_| t == "Number")
                .and_then(|m| m.split_once('.'))
                .filter(|(int, frac)| {
                    int.chars().all(|c| "#0".contains(c))
                        && !frac.is_empty()
                        && frac.chars().all(|c| c == '0')
                })
                .map(|(_, frac)| frac.len());
            if let Some(n) = scale {
                fixed.push((casts.len(), columns.len(), n));
            }
            casts.push((
                name.to_string(),
                hoppin_engine::definition::parse_type(&ty)?,
            ));
            let zeros = txt(f, "format").is_some_and(|m| {
                t == "Integer" && !m.is_empty() && m.chars().all(|c| "#0".contains(c))
            });
            if zeros {
                padded.push(columns.len());
            }
            if txt(f, "format").is_some() && scale.is_none() && !zeros {
                notes.push(format!(
                    "{}: field `{name}` has a format mask; Hoppin reads ISO dates and plain numbers, so check the values",
                    s.name
                ));
            }
        }
        if flag(f, "set_empty_string") {
            notes.push(format!(
                "{}: field `{name}` is an empty string in Hop; Hoppin reads an empty value as NULL",
                s.name
            ));
        }
        if s.type_id == "RowGenerator"
            && f.raw_text_of("value").is_some_and(|value| {
                f.raw_text_of("nullif") != Some(value) || flag(f, "set_empty_string")
            })
        {
            notes.push(format!(
                "{}: field `{name}` has a value element that RowGenerator does not import; review nullif and set_empty_string",
                s.name
            ));
        }
        columns.push(name.to_string());
    }
    let (rows, repeat) = if s.type_id == "DataGrid" {
        let rows: Vec<Vec<String>> = e
            .child("data")
            .map(|d| {
                d.children_named("line")
                    .map(|l| {
                        let mut items: Vec<String> =
                            l.children_named("item").map(|i| i.text.clone()).collect();
                        items.resize(columns.len(), String::new());
                        for &i in &padded {
                            items[i] = without_leading_zeros(&items[i]);
                        }
                        items
                    })
                    .collect()
            })
            .unwrap_or_default();
        (rows, 1)
    } else {
        if flag(e, "never_ending") {
            return Err("rows are generated without end (never ending); Hoppin runs end when the input ends".into());
        }
        let limit = txt(e, "limit").unwrap_or("10");
        let repeat: u64 = limit.parse().map_err(|_| {
            format!("the row limit `{limit}` is not a whole number (variables are not supported here yet)")
        })?;
        let row = fields
            .iter()
            .map(|f| {
                if flag(f, "set_empty_string") {
                    String::new()
                } else if matches!(txt(f, "type"), None | Some("String") | Some("None")) {
                    f.raw_text_of("nullif").unwrap_or("").to_string()
                } else {
                    txt(f, "nullif").unwrap_or("").to_string()
                }
            })
            .collect();
        (vec![row], repeat)
    };
    if columns.is_empty() {
        // Hop's Generate rows with no fields: empty rows, used to trigger
        // the next transform. Hoppin needs a column.
        columns.push("row".into());
        let rows = if rows.is_empty() { vec![vec![]] } else { rows };
        let rows: Vec<Vec<String>> = rows.into_iter().map(|_| vec!["1".into()]).collect();
        notes.push(format!(
            "{}: Hop sends rows with no fields; Hoppin adds a column `row` (value 1)",
            s.name
        ));
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::DataGrid {
                columns,
                rows,
                repeat,
            },
            note: None,
        }]);
    }
    for (ci, col, n) in fixed {
        let fits = rows.iter().all(|r| {
            let v = r.get(col).map_or("", |v| v.trim());
            v.is_empty()
                || (v.parse::<f64>().is_ok() && v.split_once('.').is_none_or(|(_, f)| f.len() <= n))
        });
        if fits {
            casts[ci].1 = hoppin_engine::definition::parse_type(&format!("decimal(38,{n})"))?;
        }
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::DataGrid {
            columns,
            rows,
            repeat,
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
    if !dates.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "dates"),
            kind: StepKind::Calc { columns: dates },
            note: None,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "calculator_date_diff_tests.rs"]
mod calculator_date_diff_tests;

/// One Calculator calculation as an expression.
fn calculation(c: &Element) -> Result<Option<(String, String)>, String> {
    let name = txt(c, "field_name").ok_or("a calculation without a field name")?;
    let ty = txt(c, "calc_type").unwrap_or("NONE");
    let expected = match ty {
        "WEEK_OF_YEAR"
        | "YEAR_OF_DATE_ISO8601"
        | "DATE_TO_JDE_JULIAN"
        | "DATE_DIFF"
        | "DATE_DIFF_HR"
        | "DATE_DIFF_MN"
        | "DATE_DIFF_SEC"
        | "DATE_DIFF_MSEC" => Some("Integer"),
        "JDE_JULIAN_TO_DATE" => Some("Date"),
        _ => None,
    };
    if let (Some(expected), Some(actual)) = (expected, txt(c, "value_type"))
        && actual != expected
        && actual != "None"
    {
        return Err(format!(
            "calculation `{name}` ({ty}): output type `{actual}` is not supported; expected `{expected}`"
        ));
    }
    let arg = |k: &str| -> Result<String, String> {
        txt(c, k)
            .map(column)
            .ok_or_else(|| format!("calculation `{name}` ({ty}) needs {k}"))
    };
    let (a, b, cc) = (|| arg("field_a"), || arg("field_b"), || arg("field_c"));
    let f1 = |f: &str| -> Result<String, String> { Ok(format!("{f}({})", a()?)) };
    let f2 = |f: &str| -> Result<String, String> { Ok(format!("{f}({}, {})", a()?, b()?)) };
    let strip =
        |re: &str| -> Result<String, String> { Ok(format!("regex_replace({}, '{re}', '')", a()?)) };
    let expr = match ty {
        "NONE" => return Ok(None),
        // The constant as written: spaces count (" - ").
        "CONSTANT" => literal(
            c.child("field_a").map_or("", |f| f.text.as_str()),
            txt(c, "value_type").unwrap_or("String"),
        ),
        "COPY_OF_FIELD" | "COPY_FIELD" => a()?,
        // Hop adds texts by joining them.
        "ADD" if txt(c, "value_type") == Some("String") => format!("concat({}, {})", a()?, b()?),
        "ADD" => format!("{} + {}", a()?, b()?),
        "SUBTRACT" => format!("{} - {}", a()?, b()?),
        "MULTIPLY" => format!("{} * {}", a()?, b()?),
        "DIVIDE" => format!("{} / {}", a()?, b()?),
        "SQUARE" => format!("{} * {}", a()?, a()?),
        "SQUARE_ROOT" => format!("power({}, 0.5)", a()?),
        "PERCENT_1" => format!("100 * {} / {}", a()?, b()?),
        "PERCENT_2" => format!("{a} - {a} * {} / 100", b()?, a = a()?),
        "PERCENT_3" => format!("{a} + {a} * {} / 100", b()?, a = a()?),
        "COMBINATION_1" => format!("{} + {} * {}", a()?, b()?, cc()?),
        "ADD3" => format!("{} + {} + {}", a()?, b()?, cc()?),
        "ROUND_1" => f1("round_half_even")?,
        "ROUND_2" => f2("round_half_even")?,
        "ROUND_STD_1" => f1("round")?,
        "ROUND_STD_2" => f2("round")?,
        "CEIL" => f1("ceil")?,
        "FLOOR" => f1("floor")?,
        "ABS" => f1("abs")?,
        "REMAINDER" => f2("mod")?,
        "NVL" => f2("coalesce")?,
        "ADD_DAYS" => f2("add_days")?,
        "ADD_MONTHS" => f2("add_months")?,
        "ADD_HOURS" => f2("add_hours")?,
        "ADD_MINUTES" => f2("add_minutes")?,
        "ADD_SECONDS" => f2("add_seconds")?,
        "YEAR_OF_DATE" => f1("year")?,
        "YEAR_OF_DATE_ISO8601" => f1("iso_week_year")?,
        "DATE_TO_JDE_JULIAN" => f1("date_to_jde_julian")?,
        "JDE_JULIAN_TO_DATE" => f1("jde_julian_to_date")?,
        "MONTH_OF_DATE" => f1("month")?,
        "DAY_OF_MONTH" => f1("day")?,
        "DAY_OF_YEAR" => f1("day_of_year")?,
        // Hop counts Sunday = 1 … Saturday = 7.
        "DAY_OF_WEEK" => format!("day_of_week({}) % 7 + 1", a()?),
        "WEEK_OF_YEAR_ISO8601" => f1("week_of_year")?,
        "WEEK_OF_YEAR" => format!(
            "hop_week_of_year({}, ${{HOPPIN_HOP_WEEK_FIRST_DAY:-7}}, ${{HOPPIN_HOP_WEEK_MIN_DAYS:-1}})",
            a()?
        ),
        "QUARTER_OF_DATE" => f1("quarter")?,
        "HOUR_OF_DAY" => f1("hour")?,
        "MINUTE_OF_HOUR" => f1("minute")?,
        "SECOND_OF_MINUTE" => f1("second")?,
        "FIRST_DAY_OF_MONTH" => f1("first_day")?,
        "LAST_DAY_OF_MONTH" => f1("last_day")?,
        "REMOVE_TIME_FROM_DATE" => f1("to_date")?,
        // Hop uses wall-clock millisecond differences and truncates towards zero.
        "DATE_DIFF" | "DATE_DIFF_HR" | "DATE_DIFF_MN" | "DATE_DIFF_SEC" | "DATE_DIFF_MSEC" => {
            let unit = match ty {
                "DATE_DIFF" => "d",
                "DATE_DIFF_HR" => "h",
                "DATE_DIFF_MN" => "mn",
                "DATE_DIFF_SEC" => "s",
                _ => "ms",
            };
            format!("hop_date_diff({}, {}, '{unit}')", a()?, b()?)
        }
        // Hop: Monday to Friday from B to A, both counted.
        "DATE_WORKING_DIFF" => format!("workdays_between({}, {})", b()?, a()?),
        "BASE64_ENCODE" => format!("regex_replace(base64_encode({}), '=+$', '')", a()?),
        "BASE64_ENCODE_PADDED" => f1("base64_encode")?,
        "BASE64_DECODE" => {
            let decoded = f1("base64_decode")?;
            match txt(c, "value_type").unwrap_or("String") {
                "String" => decoded,
                "Boolean" => format!("to_boolean({decoded})"),
                "Integer" => format!("to_integer({decoded})"),
                "Number" => format!("to_float({decoded})"),
                other => {
                    return Err(format!(
                        "calculation `{name}`: Base64 decoded type `{other}` is not supported yet"
                    ));
                }
            }
        }
        "INIT_CAP" => f1("initcap")?,
        "UPPER_CASE" => f1("upper")?,
        "LOWER_CASE" => f1("lower")?,
        "STRING_LEN" => f1("length")?,
        "GET_ONLY_DIGITS" => f1("only_digits")?,
        "REMOVE_DIGITS" => f1("remove_digits")?,
        "REMOVE_CR" => strip(r"\r")?,
        "REMOVE_LF" => strip(r"\n")?,
        "REMOVE_CRLF" => strip(r"[\r\n]")?,
        "REMOVE_TAB" => strip(r"\t")?,
        other => {
            return Err(format!(
                "calculation `{name}`: {other} is not supported yet"
            ));
        }
    };
    Ok(Some((name.to_string(), expr)))
}

fn calculator(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut columns = Vec::new();
    let mut temporary = Vec::new();
    for c in e.children_named("calculation") {
        if let Some((name, expr)) = calculation(c)? {
            if flag(c, "remove") {
                temporary.push(name.clone());
            }
            columns.push((name, expr));
        }
    }
    if columns.is_empty() {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    if e.children_named("calculation").any(|c| {
        txt(c, "calc_type") == Some("BASE64_DECODE")
            && matches!(txt(c, "value_type"), Some("Boolean" | "Integer" | "Number"))
    }) {
        notes.push(format!("{}: decoded values use Hoppin's type conversions; check locale-specific formats and invalid values against Hop", s.name));
    }
    if e.children_named("calculation").any(|c| {
        matches!(
            txt(c, "calc_type"),
            Some("DATE_TO_JDE_JULIAN" | "JDE_JULIAN_TO_DATE")
        )
    }) {
        notes.push(format!("{}: JDE dates use Hoppin's date range (1900–65535) and whole-number input; Hop accepts a wider range, may convert fractional inputs differently, and uses the local time zone", s.name));
    }
    if e.children_named("calculation").any(|c| {
        matches!(
            txt(c, "calc_type"),
            Some(
                "DATE_DIFF" | "DATE_DIFF_HR" | "DATE_DIFF_MN" | "DATE_DIFF_SEC" | "DATE_DIFF_MSEC"
            )
        )
    }) {
        notes.push(format!("{}: date differences use millisecond-precision local wall-clock values without a time zone; verify Hop's time zone and DST handling. Dates before 1582-10-15 are rejected", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "calc_type") == Some("WEEK_OF_YEAR"))
    {
        notes.push(format!("{}: Hop week numbering depends on the Java locale. Defaults are Sunday/1 day; set HOPPIN_HOP_WEEK_FIRST_DAY (Monday=1, Sunday=7) and HOPPIN_HOP_WEEK_MIN_DAYS to match Hop. Historical calendar and time zone may differ", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "calc_type") == Some("YEAR_OF_DATE_ISO8601"))
    {
        notes.push(format!("{}: ISO week-year uses the proleptic Gregorian calendar; Hop's historical calendar and time zone may differ", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "conversion_mask").is_some())
    {
        notes.push(format!(
            "{}: conversion masks are not applied; format values with format_date() or a cast step",
            s.name
        ));
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }];
    if !temporary.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "temporary fields"),
            kind: StepKind::Remove { columns: temporary },
            note: None,
        });
    }
    Ok(out)
}

/// Hop Regex Evaluation in the subset that can be represented by calc.
fn regex_eval(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
#[path = "string_padding_tests.rs"]
mod string_padding_tests;

fn string_operation(f: &Element) -> Result<(String, String), String> {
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
        x = format!("initcap({x})");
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
        "digits_only" => x = format!("only_digits({x})"),
        "remove_digits" => x = format!("remove_digits({x})"),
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
fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
#[path = "replace_whitespace_tests.rs"]
mod replace_whitespace_tests;

fn replace_string(f: &Element) -> Result<(String, String), String> {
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
        pattern = format!(r"\b(?:{pattern})\b");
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
        text(&if regex {
            // Java's `$1` is `${1}` here (so `$1a` stays group 1 then `a`).
            let mut out = String::new();
            let mut chars = by.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '$' && chars.peek().is_some_and(char::is_ascii_digit) {
                    out.push_str("${");
                    out.push(chars.next().unwrap_or('0'));
                    out.push('}');
                } else {
                    out.push(c);
                }
            }
            out
        } else {
            by.replace('$', "$$")
        })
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

fn string_cut(f: &Element) -> Result<(String, String), String> {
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

/// Formula: each formula becomes a `calc` column (see [`crate::formula`]);
/// one step per formula, so a formula can use the fields made before it.
fn formula(s: &Step) -> Result<Vec<StepDef>, String> {
    let list = s
        .element
        .child("formulas")
        .map(|f| f.children_named("formula").collect::<Vec<_>>())
        .unwrap_or_default();
    let mut columns = Vec::new();
    // A formula that replaces a field is still named by its own field name
    // in the formulas after it.
    let mut aliases: Vec<(String, String)> = Vec::new();
    for f in list {
        let name = txt(f, "field_name").ok_or("a formula without a field name")?;
        let target = txt(f, "replace_field").unwrap_or(name);
        let mut src = f.text_of("formula").unwrap_or("").trim().to_string();
        for (from, to) in &aliases {
            src = src.replace(&format!("[{from}]"), &format!("[{to}]"));
        }
        if target != name {
            aliases.push((name.to_string(), target.to_string()));
        }
        let src = src.as_str();
        let set_na = txt(f, "set_na").is_some_and(|v| v.eq_ignore_ascii_case("Y"));
        let mut expr = crate::formula::translate_with_na(src, set_na)
            .map_err(|e| format!("formula of `{target}` ({src}): {e}"))?;
        // Hop converts numeric formula results to Integer with Java's
        // Math.round (ties toward positive infinity), rather than truncation.
        if txt(f, "value_type") == Some("5") {
            expr = format!("to_integer(floor(({expr}) + 0.5))");
        }
        // Hop Date and Timestamp outputs both carry a time; represent a
        // statically known date at midnight so comparisons use the same type.
        if matches!(txt(f, "value_type"), Some("3" | "9"))
            && hoppin_engine::expr::parse(&expr)
                .is_ok_and(|e| e.data_type() == hoppin_core::data::DataType::Date)
        {
            expr = format!("to_timestamp({expr})");
        }
        columns.push((target.to_string(), expr));
    }
    if columns.is_empty() {
        return Err("no formulas".into());
    }
    let one = columns.len() == 1;
    Ok(columns
        .into_iter()
        .enumerate()
        .map(|(i, c)| StepDef {
            name: if one || i == 0 {
                s.name.clone()
            } else {
                named(&s.name, &(i + 1).to_string())
            },
            kind: StepKind::Calc { columns: vec![c] },
            note: None,
        })
        .collect())
}

/// Get rows from result: the rows the pipeline before handed on, then a
/// `cast` for typed fields (the rows arrive as text).
fn from_result(s: &Step) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
#[path = "value_mapper_whitespace_tests.rs"]
mod value_mapper_whitespace_tests;

fn value_mapper(s: &Step) -> Result<Vec<StepDef>, String> {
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
    let mut out = match target {
        // Hop keeps the original value in the new column: copy it, then
        // map the copy in place.
        Some(t) if keep => vec![
            StepDef {
                name: named(&s.name, "copy"),
                kind: StepKind::Calc {
                    columns: vec![(t.clone(), column(&source))],
                },
                note: None,
            },
            map(t, None),
        ],
        t => vec![map(source, t)],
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

fn if_null(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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

#[path = "hop_ifnull_types.rs"]
mod value_type_null;
#[cfg(test)]
#[path = "hop_ifnull_types_tests.rs"]
mod value_type_null_tests;

#[cfg(test)]
#[path = "sort_unique_tests.rs"]
mod sort_unique_tests;

fn sort_rows(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut columns = Vec::new();
    let mut names = Vec::new();
    let mut ignore_case = Vec::new();
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a sort field without a name")?;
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

/// `ints`: fields the pipeline's inputs declare as Integer; Hop averages
/// them as integers (cut toward zero), so the import does too.
#[cfg(test)]
#[path = "group_ignore_all_tests.rs"]
mod group_ignore_all_tests;

#[cfg(test)]
#[path = "group_ignore_summary_tests.rs"]
mod group_ignore_summary_tests;

pub(crate) fn group_by(
    s: &Step,
    ints: &std::collections::BTreeSet<String>,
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
                format!("avg({})", subject()?)
            }
            "MEDIAN" => format!("median({})", subject()?),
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
            "COUNT_DISTINCT" => format!("count_distinct({})", subject()?),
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
fn column_arg(name: &str) -> String {
    if name == "*" || name.contains([',', '(', ')', '`']) || name.trim() != name {
        format!("`{}`", name.replace('`', "``"))
    } else {
        name.to_string()
    }
}

fn unique(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    if flag(e, "count_rows") && s.type_id != "Unique" {
        return Err("counting duplicates is not supported for this transform".into());
    }
    if flag(e, "reject_duplicate_row") {
        return Err("sending duplicates to error handling is not supported yet".into());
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

fn merge_join(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
mod stream_lookup_default_spaces_test {
    use super::*;
    #[test]
    fn preserves_text_defaults() {
        let xml = r#"<pipeline><info><name>test</name></info><transform><name>lookup</name><type>StreamLookup</type><from>reference</from><lookup><key><name>code</name><field>code</field></key><value><name>label</name><rename>result</rename><default> 未分類 </default><type>String</type></value></lookup></transform></pipeline>"#;
        let file = crate::HopFile::parse(xml.as_bytes()).unwrap();
        let steps = stream_lookup(&file.steps[0], &mut Vec::new()).unwrap();
        match &steps[0].kind {
            StepKind::Lookup { defaults, .. } => {
                assert_eq!(defaults, &vec![("result".into(), " 未分類 ".into())])
            }
            other => panic!("unexpected step {other:?}"),
        }
    }
}

fn stream_lookup(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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
            memory: None,
        },
        note: None,
    }])
}

#[cfg(test)]
#[path = "hop_switch_spaces_tests.rs"]
mod hop_switch_spaces_tests;

fn switch_case(s: &Step) -> Result<Vec<StepDef>, String> {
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
fn escape_regex(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

#[cfg(test)]
#[path = "validator_forbidden_tests.rs"]
mod validator_forbidden_tests;

fn validator(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut rules = Vec::new();
    for v in e.children_named("validator_field") {
        let column = txt(v, "name").ok_or("a validation without a field")?;
        let what = txt(v, "validation_name").unwrap_or(column);
        for k in ["is_sourcing_values", "regular_expression_not_allowed"] {
            let set = if k.ends_with("allowed") && k != "only_null_allowed" {
                txt(v, k).is_some()
            } else {
                flag(v, k)
            };
            if set {
                return Err(format!("validation `{what}`: `{k}` is not supported yet"));
            }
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

fn sequence(s: &Step) -> Result<Vec<StepDef>, String> {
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
        StepKind::Sequence {
            column: txt(e, "valuename")
                .ok_or("no field name for the sequence")?
                .to_string(),
            start: int("start_at", 1)?,
            increment,
            max: txt(e, "max_value")
                .map(|_| int("max_value", 0))
                .transpose()?,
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

#[cfg(test)]
#[path = "field_split_enclosure_tests.rs"]
mod field_split_enclosure_tests;

#[cfg(test)]
#[path = "field_split_combined_tests.rs"]
mod field_split_combined_tests;

#[cfg(test)]
#[path = "field_split_escape_tests.rs"]
mod field_split_escape_tests;

fn field_splitter(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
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
    for f in fields(e) {
        let name = txt(f, "name").ok_or("a field without a name")?;
        if txt(f, "type").is_some_and(|t| t != "String" && t != "None") {
            notes.push(format!(
                "{}: `{name}` is text; add a cast step where its type matters",
                s.name
            ));
        }
        into.push(name.to_string());
    }
    if into.is_empty() {
        return Err("no fields to split into".into());
    }
    Ok(vec![StepDef {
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
    }])
}

/// Field splitter with IDs: each field takes the part that starts with its
/// ID (`a=100` for ID `a=`), wherever it is; the ID is removed when asked.
fn split_by_id(s: &Step, column_name: &str, sep: &str) -> Result<Vec<StepDef>, String> {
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

fn regex_escape(x: &str) -> String {
    let mut o = String::new();
    for c in x.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

#[cfg(test)]
#[path = "hop_nullif_spaces_tests.rs"]
mod hop_nullif_spaces_tests;

fn normaliser(s: &Step) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
#[path = "hop_denormaliser_runs_tests.rs"]
mod hop_denormaliser_runs_tests;

#[cfg(test)]
#[path = "hop_denormaliser_key_spaces_tests.rs"]
mod hop_denormaliser_key_spaces_tests;

fn denormaliser(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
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
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::HopPivot {
            key: key.to_string(),
            group,
            columns,
            memory: None,
        },
        note: None,
    }])
}

#[cfg(test)]
#[path = "hop_analytic_column_tests.rs"]
mod hop_analytic_column_tests;

fn analytic_query(s: &Step) -> Result<Vec<StepDef>, String> {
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

fn merge_rows(s: &Step) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
#[path = "split_global_number_tests.rs"]
mod split_global_number_tests;

fn split_to_rows(s: &Step) -> Result<Vec<StepDef>, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_padded_whole_numbers() {
        assert_eq!(without_leading_zeros("000042"), "42");
        assert_eq!(without_leading_zeros("-007"), "-7");
        assert_eq!(without_leading_zeros("000"), "0");
        assert_eq!(without_leading_zeros(""), "");
        assert_eq!(without_leading_zeros("A01"), "A01");
    }

    fn el(xml: &str) -> Element {
        crate::xml::parse(xml.as_bytes()).unwrap()
    }

    #[test]
    fn string_operations_xml_and_invalid_padding() {
        let field = |extra: &str| {
            el(&format!(
                "<field><in_stream_name>x</in_stream_name>{extra}</field>"
            ))
        };
        assert_eq!(
            string_operation(&field(
                "<mask_xml>escapexml</mask_xml><digits>remove_digits</digits>"
            ))
            .unwrap()
            .1,
            "remove_digits(hop_escape_xml10(x))"
        );
        assert_eq!(
            string_operation(&field("<mask_xml>cdata</mask_xml>"))
                .unwrap()
                .1,
            "hop_xml_cdata(x)"
        );
        assert!(
            string_operation(&field("<mask_xml>escapehtml</mask_xml>"))
                .unwrap_err()
                .contains("escapehtml")
        );
        assert_eq!(
            string_operation(&field(
                "<padding_type>right</padding_type><pad_len>-</pad_len><pad_char>20</pad_char>"
            ))
            .unwrap()
            .1,
            "x"
        );
        assert!(
            string_operation(&field(
                "<padding_type>right</padding_type><pad_len>${LEN}</pad_len>"
            ))
            .is_err()
        );
    }

    #[test]
    fn replace_in_string() {
        let f = el(
            "<field><in_stream_name>電話</in_stream_name><use_regex>no</use_regex>\
            <replace_string>(03)</replace_string><replace_by_string>$1</replace_by_string>\
            <case_sensitive>no</case_sensitive></field>",
        );
        assert_eq!(
            replace_string(&f).unwrap(),
            (
                "電話".into(),
                r#"regex_replace(電話, "(?i)\(03\)", "$1", true)"#.into()
            )
        );
        let f = el(
            "<field><in_stream_name>a b</in_stream_name><out_stream_name>c</out_stream_name>\
            <use_regex>Y</use_regex><replace_string>(\\d+)-(\\d+)</replace_string>\
            <replace_by_string>$2$1x</replace_by_string><case_sensitive>Y</case_sensitive>\
            <whole_word>Y</whole_word></field>",
        );
        assert_eq!(
            replace_string(&f).unwrap().1,
            r#"regex_replace(`a b`, "\b(?:(\d+)-(\d+))\b", "${2}${1}x")"#
        );
    }

    #[test]
    fn calculations() {
        let c = |x: &str| calculation(&el(&format!("<calculation>{x}</calculation>")));
        let e = |x: &str| c(x).unwrap().unwrap().1;
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>YEAR_OF_DATE_ISO8601</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
            ),
            "iso_week_year(日)"
        );
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>WEEK_OF_YEAR</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
            ),
            "hop_week_of_year(日, ${HOPPIN_HOP_WEEK_FIRST_DAY:-7}, ${HOPPIN_HOP_WEEK_MIN_DAYS:-1})"
        );
        assert!(c("<field_name>n</field_name><calc_type>WEEK_OF_YEAR</calc_type><field_a>日</field_a><value_type>String</value_type>").unwrap_err().contains("output type"));
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>DATE_TO_JDE_JULIAN</calc_type><field_a>日</field_a><value_type>Integer</value_type>"
            ),
            "date_to_jde_julian(日)"
        );
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a><value_type>Date</value_type>"
            ),
            "jde_julian_to_date(n)"
        );
        assert!(c("<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a><value_type>String</value_type>").unwrap_err().contains("output type"));
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>n</field_a>"
            ),
            "jde_julian_to_date(n)"
        );
        assert_eq!(
            e(
                "<field_name>n</field_name><calc_type>DATE_WORKING_DIFF</calc_type><field_a>to</field_a><field_b>from</field_b>"
            ),
            "workdays_between(from, to)"
        );
        assert_eq!(
            e("<field_name>n</field_name><calc_type>BASE64_ENCODE</calc_type><field_a>x</field_a>"),
            "regex_replace(base64_encode(x), '=+$', '')"
        );
        assert_eq!(
            c("<field_name>曜日</field_name><calc_type>DAY_OF_WEEK</calc_type><field_a>日</field_a>")
                .unwrap()
                .unwrap()
                .1,
            "day_of_week(日) % 7 + 1"
        );
        assert_eq!(
            c("<field_name>差</field_name><calc_type>DATE_DIFF</calc_type><field_a>a</field_a><field_b>b</field_b>")
                .unwrap()
                .unwrap()
                .1,
            "hop_date_diff(a, b, 'd')"
        );
        assert!(
            c("<field_name>x</field_name><calc_type>SOUNDEX</calc_type><field_a>a</field_a>")
                .unwrap_err()
                .contains("SOUNDEX is not supported yet")
        );
        assert!(
            c("<field_name>x</field_name><calc_type>ADD</calc_type><field_a>a</field_a>")
                .unwrap_err()
                .contains("needs field_b")
        );
    }

    #[test]
    fn string_cut() {
        let f = el(
            "<field><in_stream_name>コード</in_stream_name><cut_from>2</cut_from><cut_to>5</cut_to></field>",
        );
        assert_eq!(
            super::string_cut(&f).unwrap().1,
            "hop_string_cut(コード, 2, 5)"
        );
        let f = el("<field><in_stream_name>x</in_stream_name><cut_from>-1</cut_from></field>");
        assert_eq!(super::string_cut(&f).unwrap().1, "hop_string_cut(x, -1, 0)");
        let f = el("<field><in_stream_name>x</in_stream_name></field>");
        assert_eq!(super::string_cut(&f).unwrap().1, "hop_string_cut(x, 0, 0)");
        let f = el("<field><in_stream_name>x</in_stream_name><cut_to>2147483648</cut_to></field>");
        assert!(super::string_cut(&f).unwrap_err().contains("32-bit"));
    }
}

#[cfg(test)]
#[path = "regex_eval_tests.rs"]
mod regex_eval_tests;

#[cfg(test)]
#[path = "hop_normaliser_label_spaces_tests.rs"]
mod hop_normaliser_label_spaces_tests;
