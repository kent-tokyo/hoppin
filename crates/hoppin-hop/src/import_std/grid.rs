//! Data Grid.

use super::*;

pub(super) fn grid(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let fields = fields(e);
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    let mut dates: Vec<(String, String)> = Vec::new();
    let mut fixed: Vec<(usize, usize, usize)> = Vec::new();
    // Whole numbers written with leading zeros (format `000000`).
    let mut padded: Vec<usize> = Vec::new();
    // Numbers written with their own decimal symbol (`1.234,50`).
    let mut localized: Vec<(usize, String, String)> = Vec::new();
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
            // Hop reads `02` as 2, with a `000000` mask or without one.
            let zeros = t == "Integer"
                && txt(f, "format").is_none_or(|m| m.chars().all(|c| "#0".contains(c)));
            if matches!(t, "Number" | "BigNumber")
                && let Some(decimal) = txt(f, "decimal").filter(|d| *d != ".")
            {
                let group = txt(f, "group").filter(|g| *g != decimal).unwrap_or("");
                localized.push((columns.len(), decimal.to_string(), group.to_string()));
            }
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
    let mut limit_variable = None;
    // Numbers as written in the file, made into the plain form.
    let normalize = |items: &mut [String]| {
        for &i in &padded {
            items[i] = without_leading_zeros(&items[i]);
        }
        for (i, decimal, group) in &localized {
            if !group.is_empty() {
                items[*i] = items[*i].replace(group.as_str(), "");
            }
            items[*i] = items[*i].replace(decimal.as_str(), ".");
        }
    };
    let (rows, repeat) = if s.type_id == "DataGrid" {
        let rows: Vec<Vec<String>> = e
            .child("data")
            .map(|d| {
                d.children_named("line")
                    .map(|l| {
                        let mut items: Vec<String> =
                            l.children_named("item").map(|i| i.text.clone()).collect();
                        items.resize(columns.len(), String::new());
                        normalize(&mut items);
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
        // A variable as the limit is read when the pipeline runs.
        let variable = limit.starts_with("${") && limit.find('}') == Some(limit.len() - 1);
        let repeat: u64 = if variable {
            limit_variable = Some(limit.to_string());
            1
        } else {
            limit
                .parse()
                .map_err(|_| format!("the row limit `{limit}` is not a whole number"))?
        };
        let mut row: Vec<String> = fields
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
        normalize(&mut row);
        (vec![row], repeat)
    };
    if columns.is_empty() {
        // Rows with no fields, used to trigger the next step.
        let rows = vec![Vec::new(); rows.len().max(1)];
        let out = vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::DataGrid {
                columns,
                rows,
                repeat,
            },
            note: None,
        }];
        return limited(s, out, limit_variable);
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
    limited(s, out, limit_variable)
}

/// Repeats the generated row as many times as `limit` (a `${...}` variable)
/// says when the pipeline runs; none for zero.
fn limited(s: &Step, mut out: Vec<StepDef>, limit: Option<String>) -> Result<Vec<StepDef>, String> {
    let Some(limit) = limit else {
        return Ok(out);
    };
    const ROWS: &str = "_hoppin_rows";
    const COPIES: &str = "_hoppin_copies";
    let Some(StepKind::DataGrid { columns, rows, .. }) = out.first_mut().map(|s| &mut s.kind)
    else {
        return Err("the generated rows cannot be limited by a variable".into());
    };
    columns.push(ROWS.into());
    for row in rows.iter_mut() {
        row.push(limit.clone());
    }
    let int = hoppin_engine::definition::parse_type("integer")?;
    let step = |name: &str, kind: StepKind| StepDef {
        name: named(&s.name, name),
        kind,
        note: None,
    };
    out.extend([
        step(
            "limit",
            StepKind::Cast {
                columns: vec![(ROWS.into(), int)],
            },
        ),
        step(
            "any rows",
            StepKind::Filter {
                condition: format!("{ROWS} > 0"),
            },
        ),
        step(
            "copies",
            StepKind::Calc {
                columns: vec![(COPIES.into(), format!("{ROWS} - 1"))],
            },
        ),
        step(
            "repeat",
            StepKind::CloneRows {
                count: 0,
                count_column: Some(COPIES.into()),
                flag: None,
                number: None,
            },
        ),
        step(
            "helper columns",
            StepKind::Remove {
                columns: vec![ROWS.into(), COPIES.into()],
            },
        ),
    ]);
    Ok(out)
}
