//! Writing steps that filter, order, combine or control rows.

use super::*;

pub(super) fn step(o: &mut String, kind: &StepKind) {
    match kind {
        StepKind::SetVariables { columns, defaults } => {
            table(o, columns);
            if !defaults.is_empty() {
                let items: Vec<String> = defaults
                    .iter()
                    .map(|(k, v)| format!("{} = {}", q(k), q(v)))
                    .collect();
                let _ = writeln!(o, "defaults = {{ {} }}", items.join(", "));
            }
        }
        StepKind::Filter { condition } => {
            let _ = writeln!(o, "condition = {}", q(condition));
        }
        StepKind::HopRowStatus {
            cases,
            otherwise,
            string_fields,
        } => {
            let entries = cases
                .iter()
                .map(|(condition, status)| {
                    format!("{{ condition = {}, status = {} }}", q(condition), q(status))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(o, "cases = [{entries}]");
            let _ = writeln!(o, "otherwise = {}", q(otherwise));
            if !string_fields.is_empty() {
                let entries = string_fields
                    .iter()
                    .map(|name| q(name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(o, "string-fields = [{entries}]");
            }
        }
        StepKind::HopYearGuard {
            field,
            year,
            footer_values,
        } => {
            let _ = writeln!(o, "field = {}", q(field));
            let _ = writeln!(o, "year = {}", q(year));
            if !footer_values.is_empty() {
                let entries = footer_values
                    .iter()
                    .map(|value| q(value))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(o, "footer-values = [{entries}]");
            }
        }
        StepKind::Sort { columns, memory } => {
            arr(o, columns);
            opt(o, "memory", memory);
        }
        StepKind::GroupBy {
            group,
            aggregates,
            memory,
            ignore_field,
        } => {
            if !group.is_empty() {
                let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
            if !aggregates.is_empty() {
                let items: Vec<String> = aggregates
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "aggregates = {{ {} }}", items.join(", "));
            }
            opt(o, "memory", memory);
            opt(o, "ignore-field", ignore_field);
        }
        StepKind::GroupByAll {
            group,
            aggregates,
            memory,
            line_number,
            ignore_field,
        } => {
            if !group.is_empty() {
                let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
            if !aggregates.is_empty() {
                let items: Vec<String> = aggregates
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "aggregates = {{ {} }}", items.join(", "));
            }
            opt(o, "memory", memory);
            opt(o, "line-number", line_number);
            opt(o, "ignore-field", ignore_field);
        }
        StepKind::Unique { columns } => {
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        StepKind::UniqueConsecutive {
            columns,
            count,
            ignore_case,
        } => {
            if !columns.is_empty() {
                arr(o, columns);
            }
            opt(o, "count", count);
            if !ignore_case.is_empty() {
                let items: Vec<String> = ignore_case.iter().map(|v| q(v)).collect();
                let _ = writeln!(o, "ignore-case = [{}]", items.join(", "));
            }
        }
        StepKind::Join {
            left,
            right,
            keys,
            right_keys,
            how,
            memory,
        } => {
            let _ = writeln!(o, "left = {}\nright = {}", q(left), q(right));
            let list =
                |v: &[String]| -> String { v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ") };
            if !keys.is_empty() {
                let _ = writeln!(o, "keys = [{}]", list(keys));
            }
            if !right_keys.is_empty() {
                let _ = writeln!(o, "right-keys = [{}]", list(right_keys));
            }
            if how != "inner" {
                let _ = writeln!(o, "how = {}", q(how));
            }
            opt(o, "memory", memory);
        }
        StepKind::Lookup {
            from: _,
            keys,
            values,
            defaults,
            memory,
            ..
        }
        | StepKind::DbLookup {
            keys,
            values,
            defaults,
            memory,
            ..
        } => {
            match kind {
                StepKind::Lookup { from, .. } => {
                    let _ = writeln!(o, "from = {}", q(from));
                }
                StepKind::DbLookup {
                    url, table, query, ..
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    opt(o, "table", table);
                    opt(o, "query", query);
                }
                _ => {}
            }
            let mut named = |k: &str, v: &[(String, String)]| {
                if v.iter().all(|(a, b)| a == b) {
                    let items: Vec<String> = v.iter().map(|(a, _)| q(a)).collect();
                    let _ = writeln!(o, "{k} = [{}]", items.join(", "));
                } else {
                    let items: Vec<String> = v
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                }
            };
            named("keys", keys);
            named("values", values);
            if !defaults.is_empty() {
                let items: Vec<String> = defaults
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "defaults = {{ {} }}", items.join(", "));
            }
            if matches!(kind, StepKind::Lookup { first: true, .. }) {
                let _ = writeln!(o, "keep = \"first\"");
            }
            if let StepKind::Lookup { options, .. } = kind {
                let table = toml::Table::try_from(options).expect("lookup options serialize");
                let defaults =
                    toml::Table::try_from(crate::join::LookupOptions::default()).unwrap();
                for (k, v) in table {
                    if defaults.get(&k) != Some(&v) {
                        let _ = writeln!(o, "{k} = {v}");
                    }
                }
            }
            opt(o, "memory", memory);
        }
        StepKind::Switch {
            column,
            cases,
            default,
            contains,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            let items: Vec<String> = cases
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "cases = {{ {} }}", items.join(", "));
            opt(o, "default", default);
            if *contains {
                let _ = writeln!(o, "contains = true");
            }
        }
        StepKind::Sql(s) => {
            let _ = writeln!(o, "sql = {}", multiline(&s.sql));
            opt(o, "with", &s.with);
            opt(o, "memory", &s.memory);
        }
        StepKind::Append { head, tail, memory } => {
            let _ = writeln!(o, "head = {}\ntail = {}", q(head), q(tail));
            opt(o, "memory", memory);
        }
        StepKind::DetectLastRow { column } => opt(o, "column", column),
        StepKind::CloneRows {
            count,
            count_column,
            flag,
            number,
        } => {
            if count_column.is_none() {
                let _ = writeln!(o, "count = {count}");
            }
            opt(o, "count-column", count_column);
            opt(o, "flag", flag);
            opt(o, "number", number);
        }
        StepKind::Sequence {
            column,
            start,
            increment,
            max,
            reset,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            if *start != 1 {
                let _ = writeln!(o, "start = {start}");
            }
            if *increment != 1 {
                let _ = writeln!(o, "increment = {increment}");
            }
            if let Some(m) = max {
                let _ = writeln!(o, "max = {m}");
            }
            if !reset.is_empty() {
                let items: Vec<String> = reset.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "reset = [{}]", items.join(", "));
            }
        }
        StepKind::Pivot {
            key: k,
            group,
            columns,
            memory,
        }
        | StepKind::HopPivot {
            key: k,
            group,
            columns,
            memory,
        } => {
            let _ = writeln!(o, "key = {}", q(k));
            let one = |f: fn(&PivotColumn) -> &String| {
                columns
                    .iter()
                    .all(|c| f(c) == f(&columns[0]))
                    .then(|| f(&columns[0]).clone())
            };
            let value = one(|c| &c.value);
            let aggregate = one(|c| &c.aggregate);
            opt(o, "value", &value);
            if let Some(a) = aggregate.as_ref().filter(|a| *a != "last") {
                let _ = writeln!(o, "aggregate = {}", q(a));
            }
            let items: Vec<String> = columns
                .iter()
                .map(|c| {
                    let mut parts = vec![format!("key = {}", q(&c.key))];
                    if c.name != c.key {
                        parts.push(format!("name = {}", q(&c.name)));
                    }
                    if value.is_none() {
                        parts.push(format!("value = {}", q(&c.value)));
                    }
                    if aggregate.is_none() {
                        parts.push(format!("aggregate = {}", q(&c.aggregate)));
                    }
                    if parts.len() == 1 {
                        q(&c.key)
                    } else {
                        format!("{{ {} }}", parts.join(", "))
                    }
                })
                .collect();
            let _ = writeln!(o, "columns = [{}]", items.join(", "));
            if !group.is_empty() {
                let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
            opt(o, "memory", memory);
        }
        StepKind::Repeat { group, columns } => {
            if !group.is_empty() {
                let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
            let items: Vec<String> = columns
                .iter()
                .map(|c| match &c.take {
                    crate::repeat::Take::HopWhen { indicator, value } => format!(
                        "  {{ to = {}, from = {}, hop-indicator = {}, hop-value = {} }},",
                        q(&c.to),
                        q(&c.from),
                        q(indicator),
                        q(value)
                    ),
                    _ => format!(
                        "  {{ to = {}, from = {}, when = {} }},",
                        q(&c.to),
                        q(&c.from),
                        q(&c.take.text())
                    ),
                })
                .collect();
            let _ = writeln!(o, "columns = [\n{}\n]", items.join("\n"));
        }
        StepKind::Window { group, columns } => {
            table(o, columns);
            if !group.is_empty() {
                let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "group = [{}]", items.join(", "));
            }
        }
        StepKind::Unpivot { key: k, columns } => {
            let _ = writeln!(o, "key = {}", q(k));
            let value = columns
                .iter()
                .all(|c| c.2 == columns[0].2)
                .then(|| columns[0].2.clone());
            opt(o, "value", &value);
            let items: Vec<String> = columns
                .iter()
                .map(|(c, l, v)| {
                    if c == l && value.is_some() {
                        return q(c);
                    }
                    let mut parts = vec![format!("column = {}", q(c))];
                    if c != l {
                        parts.push(format!("key = {}", q(l)));
                    }
                    if value.is_none() {
                        parts.push(format!("value = {}", q(v)));
                    }
                    format!("{{ {} }}", parts.join(", "))
                })
                .collect();
            let _ = writeln!(o, "columns = [{}]", items.join(", "));
        }
        StepKind::Validate { rules, all } => {
            let _ = writeln!(o, "rules = [");
            for r in rules {
                let mut items = vec![format!("column = {}", q(&r.column))];
                if r.required {
                    items.push("required = true".into());
                }
                if r.only_null {
                    items.push("only-null = true".into());
                }
                if let Some(t) = r.ty {
                    items.push(format!("type = {}", q(&type_text(t))));
                }
                for (k, v) in [
                    ("min", &r.min),
                    ("max", &r.max),
                    ("pattern", &r.pattern),
                    ("not-pattern", &r.not_pattern),
                    ("not-starts-with", &r.not_starts_with),
                    ("not-ends-with", &r.not_ends_with),
                    ("message", &r.message),
                ] {
                    if let Some(v) = v {
                        items.push(format!("{k} = {}", q(v)));
                    }
                }
                for (k, v) in [("min-length", r.min_length), ("max-length", r.max_length)] {
                    if let Some(v) = v {
                        items.push(format!("{k} = {v}"));
                    }
                }
                if !r.allowed.is_empty() {
                    let a: Vec<String> = r.allowed.iter().map(|x| q(x)).collect();
                    items.push(format!("allowed = [{}]", a.join(", ")));
                }
                let _ = writeln!(o, "  {{ {} }},", items.join(", "));
            }
            let _ = writeln!(o, "]");
            if *all {
                let _ = writeln!(o, "all = true");
            }
        }
        StepKind::DynamicDelay {
            amount,
            scale,
            timeout_field,
            scale_field,
        } => {
            let _ = writeln!(o, "amount = {amount}\nscale = {scale}");
            opt(o, "timeout-field", timeout_field);
            opt(o, "scale-field", scale_field);
        }
        StepKind::Delay { millis } => {
            let _ = writeln!(o, "millis = {millis}");
        }
        StepKind::Pass | StepKind::DetectEmpty | StepKind::ToResult => {}
        StepKind::Abort { threshold, message } => {
            if *threshold != 0 {
                let _ = writeln!(o, "threshold = {threshold}");
            }
            opt(o, "message", message);
        }
        StepKind::Log {
            columns,
            limit,
            message,
        } => {
            if !columns.is_empty() {
                let c: Vec<String> = columns.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "columns = [{}]", c.join(", "));
            }
            if let Some(n) = limit {
                let _ = writeln!(o, "limit = {n}");
            }
            opt(o, "message", message);
        }
        _ => unreachable!("written elsewhere"),
    }
}
