//! Reading steps that filter, order, combine or control rows.

use super::*;

pub(super) fn step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let columns_list = || f.columns_list();
    let columns_pairs = || f.columns_pairs();
    let what = &f.what;
    Ok(match f.ty.as_str() {
        "filter" => {
            let condition =
                text(req("condition")?, "condition").map_err(|e| format!("{what}: {e}"))?;
            f.functions
                .check(&condition)
                .map_err(|e| format!("{what}: condition: {e}"))?;
            StepKind::Filter { condition }
        }
        "hop-row-status" => hop_row_status_step(f)?,
        "hop-year-guard" => hop_year_guard_step(f)?,
        "sort" => StepKind::Sort {
            columns: columns_list()?,
            memory: memory(opt("memory")?)?,
        },
        "group-by" | "group-by-all" => group_by_step(f)?,
        "unique" => StepKind::Unique {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "unique-consecutive" => StepKind::UniqueConsecutive {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
            count: opt("count")?,
            ignore_case: match get("ignore-case") {
                Some(v) => list(v, "ignore-case").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "join" => join_step(f)?,
        "lookup" | "db-lookup" => lookup_step(f)?,
        "switch" => switch_step(f)?,
        "append" => append_step(f)?,
        "detect-last-row" => StepKind::DetectLastRow {
            column: opt("column")?,
        },
        "clone-rows" => clone_rows_step(f)?,
        "sequence" => sequence_step(f)?,
        "window" => window_step(f)?,
        "sql" => sql_step(f)?,
        "repeat" => repeat_step(f)?,
        "pivot" | "hop-pivot" | "unpivot" => pivot_step(f)?,
        "validate" => validate_step(f)?,
        "delay" => StepKind::Delay {
            millis: match get("millis") {
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                _ => return Err(format!("{what}: `millis` must be a non-negative integer")),
            },
        },
        "delay-fields" => StepKind::DynamicDelay {
            amount: match get("amount") {
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                _ => return Err(format!("{what}: invalid delay amount")),
            },
            scale: match get("scale") {
                Some(Value::Integer(n)) if [1, 1000, 60000, 3600000].contains(n) => *n as u64,
                _ => return Err(format!("{what}: invalid delay scale")),
            },
            timeout_field: opt("timeout-field")?,
            scale_field: opt("scale-field")?,
        },
        "abort" => StepKind::Abort {
            threshold: match get("threshold") {
                None => 0,
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                Some(_) => {
                    return Err(format!(
                        "{what}: `threshold` must be a whole number (0: stop at the first row)"
                    ));
                }
            },
            message: opt("message")?,
        },
        "log" => StepKind::Log {
            columns: match get("columns") {
                None => Vec::new(),
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
            },
            limit: match get("limit") {
                None => None,
                Some(Value::Integer(n)) if *n >= 0 => Some(*n as u64),
                Some(_) => return Err(format!("{what}: `limit` must be a whole number")),
            },
            message: opt("message")?,
        },
        "detect-empty" => StepKind::DetectEmpty,
        "to-result" => StepKind::ToResult,
        "from-result" => StepKind::FromResult {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "set-variables" => StepKind::SetVariables {
            columns: columns_pairs()?,
            defaults: match get("defaults") {
                None => Vec::new(),
                Some(v) => pairs(v, "defaults").map_err(|e| format!("{what}: {e}"))?,
            },
        },
        other => unreachable!("`{other}` is read elsewhere"),
    })
}

fn hop_row_status_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let what = &f.what;
    let allowed = |value: &str| matches!(value, "continue" | "skip" | "error");
    let otherwise = text(req("otherwise")?, "otherwise")?;
    if !allowed(&otherwise) {
        return Err(format!(
            "{what}: otherwise must be continue, skip, or error"
        ));
    }
    let rows = req("cases")?
        .as_array()
        .ok_or_else(|| format!("{what}: cases must be an array"))?;
    if rows.is_empty() || rows.len() > 64 {
        return Err(format!("{what}: cases must contain 1 to 64 decisions"));
    }
    let mut cases = Vec::new();
    for row in rows {
        let table = row
            .as_table()
            .ok_or_else(|| format!("{what}: each case must be a table"))?;
        if table
            .keys()
            .any(|k| !matches!(k.as_str(), "condition" | "status"))
        {
            return Err(format!("{what}: unknown case field"));
        }
        let condition = text(
            table.get("condition").ok_or("case needs condition")?,
            "condition",
        )?;
        let status = text(table.get("status").ok_or("case needs status")?, "status")?;
        if !allowed(&status) {
            return Err(format!("{what}: invalid case status"));
        }
        crate::expr::parse(&condition).map_err(|e| format!("{what}: condition: {e}"))?;
        cases.push((condition, status));
    }
    let string_fields = get("string-fields")
        .map(|v| list(v, "string-fields"))
        .transpose()?
        .unwrap_or_default();
    let unique: std::collections::BTreeSet<_> = string_fields.iter().collect();
    if unique.len() != string_fields.len() || string_fields.iter().any(String::is_empty) {
        return Err(format!(
            "{what}: string-fields must have distinct nonempty names"
        ));
    }
    Ok(StepKind::HopRowStatus {
        cases,
        otherwise,
        string_fields,
    })
}

fn hop_year_guard_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let what = &f.what;
    let field = text(req("field")?, "field")?;
    let year = text(req("year")?, "year")?;
    if field.is_empty() {
        return Err(format!("{what}: field must not be empty"));
    }
    if !year.contains("${") {
        crate::hop_year_guard::parse_year(&year)?;
    }
    let footer_values = get("footer-values")
        .map(|v| list(v, "footer-values"))
        .transpose()?
        .unwrap_or_default();
    let unique: std::collections::BTreeSet<_> = footer_values.iter().collect();
    if unique.len() != footer_values.len() || footer_values.iter().any(String::is_empty) {
        return Err(format!(
            "{what}: footer-values must be distinct nonempty strings"
        ));
    }
    Ok(StepKind::HopYearGuard {
        field,
        year,
        footer_values,
    })
}

fn group_by_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let ty = f.ty.as_str();
    Ok({
        let group = match get("group") {
            Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        };
        let aggregates = match get("aggregates") {
            Some(v) => pairs(v, "aggregates").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        };
        if group.is_empty() && aggregates.is_empty() {
            return Err(format!(
                "{what}: a group-by step needs `group` (group = [\"区分\"]) and / or `aggregates` (aggregates = {{ \"合計\" = \"sum(金額)\" }})"
            ));
        }
        for (c, a) in &aggregates {
            crate::blocking::Aggregate::parse(a)
                .map_err(|e| format!("{what}: aggregates.{c}: {e}"))?;
        }
        let memory = memory(opt("memory")?)?;
        if ty == "group-by-all" {
            StepKind::GroupByAll {
                group,
                aggregates,
                memory,
                line_number: opt("line-number")?,
                ignore_field: opt("ignore-field")?,
            }
        } else {
            StepKind::GroupBy {
                group,
                aggregates,
                memory,
                ignore_field: opt("ignore-field")?,
            }
        }
    })
}

fn join_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let names = |k: &str| -> Result<Vec<String>, String> {
        let v = list(req(k)?, k).map_err(|e| format!("{what}: {e}"))?;
        if v.is_empty() {
            return Err(format!("{what}: `{k}` is empty"));
        }
        Ok(v)
    };
    let left = text(req("left")?, "left").map_err(|e| format!("{what}: {e}"))?;
    let right = text(req("right")?, "right").map_err(|e| format!("{what}: {e}"))?;
    if left == right {
        return Err(format!(
            "{what}: `left` and `right` are both `{left}`; a join needs two different steps"
        ));
    }
    let how = opt("how")?.unwrap_or_else(|| "inner".to_string());
    let cross = how.trim().eq_ignore_ascii_case("cross");
    let keys = if cross {
        if get("keys").is_some() || get("right-keys").is_some() {
            return Err(format!(
                "{what}: a cross join pairs every row with every row, so it takes no `keys`"
            ));
        }
        Vec::new()
    } else {
        names("keys")?
    };
    let right_keys = match get("right-keys") {
        Some(_) => names("right-keys")?,
        None => Vec::new(),
    };
    if !right_keys.is_empty() && right_keys.len() != keys.len() {
        return Err(format!(
            "{what}: {} `keys` but {} `right-keys`; give one right key for each key",
            keys.len(),
            right_keys.len()
        ));
    }
    if !how.contains("${") {
        crate::join::JoinType::parse(&how).map_err(|e| format!("{what}: how: {e}"))?;
    }
    Ok(StepKind::Join {
        left,
        right,
        keys,
        right_keys,
        how,
        memory: memory(opt("memory")?)?,
    })
}

fn lookup_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let ty = f.ty.as_str();
    Ok({
        let from = if ty == "lookup" {
            text(req("from")?, "from").map_err(|e| format!("{what}: {e}"))?
        } else {
            String::new()
        };
        let keys = list_or_pairs(req("keys")?, "keys").map_err(|e| format!("{what}: {e}"))?;
        let values = get("values")
            .map(|v| list_or_pairs(v, "values"))
            .transpose()?
            .unwrap_or_default();
        if keys.is_empty() || (values.is_empty() && opt("mode")?.as_deref() != Some("count")) {
            return Err(format!(
                "{what}: a lookup step needs `keys` (keys = {{ \"商品コード\" = \"コード\" }}) and `values` (values = [\"商品名\"])"
            ));
        }
        let defaults = match get("defaults") {
            Some(v) => pairs(v, "defaults").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        };
        if ty == "lookup" {
            let first = match opt("keep")?.as_deref() {
                None | Some("last") => false,
                Some("first") => true,
                Some(other) => {
                    return Err(format!(
                        "{what}: keep = \"{other}\": write \"first\" or \"last\" (which row a key found more than once takes)"
                    ));
                }
            };
            let mut settings = toml::Table::new();
            for key in crate::join::LOOKUP_OPTION_KEYS {
                if let Some(v) = get(key) {
                    settings.insert((*key).into(), v.clone());
                }
            }
            let options: crate::join::LookupOptions = toml::Value::Table(settings)
                .try_into()
                .map_err(|e| format!("{what}: {e}"))?;
            options.validate().map_err(|e| format!("{what}: {e}"))?;
            if get("keep").is_some() && options.mode.is_some() {
                return Err(format!("{what}: use either keep or mode, not both"));
            }
            StepKind::Lookup {
                options,
                from,
                keys,
                values,
                defaults,
                first,
                memory: memory(opt("memory")?)?,
            }
        } else {
            let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
            let (query, table) = (opt("query")?, opt("table")?);
            if query.is_some() == table.is_some() {
                return Err(format!(
                    "{what}: a db-lookup step needs either `table` (table = \"products\") or `query` (query = \"SELECT ...\"), not both"
                ));
            }
            StepKind::DbLookup {
                url,
                table,
                query,
                keys,
                values,
                defaults,
                memory: memory(opt("memory")?)?,
            }
        }
    })
}

fn switch_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
    let cases = pairs(req("cases")?, "cases").map_err(|e| format!("{what}: {e}"))?;
    if cases.is_empty() {
        return Err(format!(
            "{what}: `cases` is empty; for example cases = {{ \"通常\" = \"通常処理\", \"返品\" = \"返品処理\" }}"
        ));
    }
    let contains = match get("contains") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `contains` is true or false")),
    };
    Ok(StepKind::Switch {
        column,
        cases,
        default: opt("default")?,
        contains,
    })
}

fn sql_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let sql = text(f.req("sql")?, "sql").map_err(|e| format!("{what}: {e}"))?;
    // With a `${NAME}` in it, only once that is filled in.
    if !sql.contains("${") {
        crate::sql_step::check_syntax(&sql).map_err(|e| format!("{what}: sql: {e}"))?;
    }
    Ok(StepKind::Sql(Box::new(crate::sql_step::SqlOptions {
        sql,
        with: f.opt("with")?,
        memory: memory(f.opt("memory")?)?,
        functions: Vec::new(),
    })))
}

fn append_step(f: &Fields) -> Result<StepKind, String> {
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let head = text(req("head")?, "head").map_err(|e| format!("{what}: {e}"))?;
    let tail = text(req("tail")?, "tail").map_err(|e| format!("{what}: {e}"))?;
    if head == tail {
        return Err(format!(
            "{what}: `head` and `tail` are both `{head}`; an append needs two different steps"
        ));
    }
    Ok(StepKind::Append {
        head,
        tail,
        memory: memory(opt("memory")?)?,
    })
}

fn clone_rows_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let count_column = opt("count-column")?;
    let count = match get("count") {
        Some(Value::Integer(n)) => *n,
        None if count_column.is_some() => 0,
        _ => return Err(format!("{what}: specify an integer count or count-column")),
    };
    if count_column.is_some() && get("count").is_some() {
        return Err(format!("{what}: specify count or count-column, not both"));
    }
    Ok(StepKind::CloneRows {
        count,
        count_column,
        flag: opt("flag")?,
        number: opt("number")?,
    })
}

fn sequence_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let what = &f.what;
    let int = |k: &str| -> Result<Option<i64>, String> {
        match get(k) {
            None => Ok(None),
            Some(Value::Integer(i)) => Ok(Some(*i)),
            Some(_) => Err(format!(
                "{what}: `{k}` is a whole number, for example {k} = 1"
            )),
        }
    };
    let increment = int("increment")?.unwrap_or(1);
    if increment == 0 {
        return Err(format!("{what}: `increment` cannot be 0"));
    }
    Ok(StepKind::Sequence {
        column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
        start: int("start")?.unwrap_or(1),
        increment,
        max: int("max")?,
        reset: match get("reset") {
            Some(v) => list(v, "reset").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
    })
}

fn window_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let columns_pairs = || f.columns_pairs();
    let what = &f.what;
    let columns = columns_pairs()?;
    for (c, f) in &columns {
        crate::window::WindowFn::parse(c, f).map_err(|e| format!("{what}: columns.{c}: {e}"))?;
    }
    Ok(StepKind::Window {
        group: match get("group") {
            Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
        columns,
    })
}

fn repeat_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let what = &f.what;
    let example = r#"columns = [{ to = "店舗", from = "店舗", when = "not-null" }]"#;
    let Some(Value::Array(items)) = get("columns") else {
        return Err(format!(
            "{what}: `columns` is a list of {{ to, from, when }}, for example {example}"
        ));
    };
    let mut columns = Vec::new();
    for (n, it) in items.iter().enumerate() {
        let Value::Table(t) = it else {
            return Err(format!(
                "{what}: columns[{n}] must be {{ to, from, when }}, for example {example}"
            ));
        };
        let s = |k: &str| -> Result<Option<String>, String> {
            match t.get(k) {
                None => Ok(None),
                Some(Value::String(v)) => Ok(Some(v.clone())),
                Some(_) => Err(format!("{what}: columns[{n}].{k} must be text")),
            }
        };
        for k in t.keys() {
            if !matches!(
                k.as_str(),
                "to" | "from" | "when" | "hop-indicator" | "hop-value"
            ) {
                return Err(format!(
                    "{what}: columns[{n}] has an unknown key `{k}` (keys: to, from, when, hop-indicator, hop-value)"
                ));
            }
        }
        let from = s("from")?
            .ok_or_else(|| format!("{what}: columns[{n}] needs `from` (the column to repeat)"))?;
        let indicator = s("hop-indicator")?;
        let indicator_value = s("hop-value")?;
        let when = s("when")?;
        let take = match (indicator, indicator_value, when) {
            (Some(indicator), Some(value), None) if !indicator.is_empty() => {
                crate::repeat::Take::HopWhen { indicator, value }
            }
            (None, None, when) => crate::repeat::Take::parse(&when.unwrap_or_default()),
            _ => {
                return Err(format!(
                    "{what}: columns[{n}] needs both `hop-indicator` and `hop-value`, without `when`"
                ));
            }
        };
        columns.push(crate::repeat::RepeatColumn {
            to: s("to")?.unwrap_or_else(|| from.clone()),
            from,
            take,
        });
    }
    if columns.is_empty() {
        return Err(format!("{what}: `columns` is empty"));
    }
    Ok(StepKind::Repeat {
        group: match get("group") {
            Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
        columns,
    })
}

fn pivot_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let ty = f.ty.as_str();
    Ok({
        let key = text(req("key")?, "key").map_err(|e| format!("{what}: {e}"))?;
        let value = opt("value")?;
        let aggregate = opt("aggregate")?.unwrap_or_else(|| "last".into());
        let example = if ty != "unpivot" {
            "columns = [\"4月\", \"5月\"] with value = \"金額\", or columns = [{ key = \"4月\", name = \"4月売上\", value = \"金額\", aggregate = \"sum\" }]"
        } else {
            "columns = [\"4月\", \"5月\"] with value = \"金額\", or columns = [{ column = \"4月売上\", key = \"4月\", value = \"売上\" }]"
        };
        let Some(Value::Array(items)) = get("columns") else {
            return Err(format!(
                "{what}: a {ty} step needs `columns`, for example {example}"
            ));
        };
        if items.is_empty() {
            return Err(format!("{what}: `columns` is empty"));
        }
        let no_value = |w: &str| {
            format!(
                "{what}: {w} needs a value column; set `value = \"金額\"` on the step or in the entry"
            )
        };
        let mut entries = Vec::new();
        for (k, item) in items.iter().enumerate() {
            let w = format!("columns[{}]", k + 1);
            let (column, label, val, agg, name) = match item {
                Value::Table(t) => {
                    let allowed: &[&str] = if ty != "unpivot" {
                        &["key", "name", "value", "aggregate"]
                    } else {
                        &["column", "key", "value"]
                    };
                    if let Some(bad) = t.keys().find(|k| !allowed.contains(&k.as_str())) {
                        return Err(format!(
                            "{what}: {w}: {}",
                            unknown_key(bad, allowed, "an entry")
                        ));
                    }
                    let s = |k: &str| -> Result<Option<String>, String> {
                        t.get(k)
                            .map(|v| text(v, &format!("{w}.{k}")))
                            .transpose()
                            .map_err(|e| format!("{what}: {e}"))
                    };
                    let column = s("column")?;
                    let label = match (s("key")?, &column) {
                        (Some(l), _) => l,
                        (None, Some(c)) if ty == "unpivot" => c.clone(),
                        _ => {
                            return Err(format!("{what}: {w} needs `key`, for example {example}"));
                        }
                    };
                    if ty == "unpivot" && column.is_none() {
                        return Err(format!("{what}: {w} needs `column`, for example {example}"));
                    }
                    (column, label, s("value")?, s("aggregate")?, s("name")?)
                }
                v => {
                    let c = text(v, &w).map_err(|e| format!("{what}: {e}"))?;
                    (Some(c.clone()), c, None, None, None)
                }
            };
            let val = val.or_else(|| value.clone()).ok_or_else(|| no_value(&w))?;
            entries.push((column, label, val, agg, name));
        }
        if ty != "unpivot" {
            let mut columns = Vec::new();
            for (k, (_, label, val, agg, name)) in entries.into_iter().enumerate() {
                let agg = agg.unwrap_or_else(|| aggregate.clone());
                crate::pivot::agg_fn(&agg)
                    .map_err(|e| format!("{what}: columns[{}]: {e}", k + 1))?;
                columns.push(PivotColumn {
                    name: name.unwrap_or_else(|| label.clone()),
                    key: label,
                    value: val,
                    aggregate: agg,
                });
            }
            let group = match get("group") {
                Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            let memory = memory(opt("memory")?)?;
            if ty == "hop-pivot" {
                StepKind::HopPivot {
                    key,
                    group,
                    columns,
                    memory,
                }
            } else {
                StepKind::Pivot {
                    key,
                    group,
                    columns,
                    memory,
                }
            }
        } else {
            if get("aggregate").is_some() || get("group").is_some() || get("memory").is_some() {
                return Err(format!(
                    "{what}: `aggregate`, `group` and `memory` belong to pivot steps"
                ));
            }
            StepKind::Unpivot {
                key,
                columns: entries
                    .into_iter()
                    .map(|(c, l, v, _, _)| (c.unwrap_or_default(), l, v))
                    .collect(),
            }
        }
    })
}

fn validate_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let what = &f.what;
    let Some(Value::Array(list)) = get("rules") else {
        return Err(format!(
            "{what}: a validate step needs `rules`, for example rules = [{{ column = \"金額\", required = true, min = \"0\" }}]"
        ));
    };
    let mut rules = Vec::new();
    for (k, r) in list.iter().enumerate() {
        let w = format!("{what}: rules[{}]", k + 1);
        rules.push(rule(r, &w)?);
    }
    let all = match get("all") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `all` is true or false")),
    };
    Ok(StepKind::Validate { rules, all })
}
