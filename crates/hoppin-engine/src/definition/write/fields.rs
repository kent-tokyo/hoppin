//! Writing steps that change columns.

use super::*;

pub(super) fn step(o: &mut String, kind: &StepKind) {
    match kind {
        StepKind::JsonBlockFile {
            file,
            options,
            create_empty,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            let fields =
                toml::Value::try_from(&options.fields).expect("JSON block fields serialize");
            let _ = writeln!(o, "fields = {fields}");
            let _ = writeln!(o, "key = {}", q(&options.key));
            if options.size > 0 {
                let _ = writeln!(o, "size = {}", options.size);
            }
            if *create_empty {
                let _ = writeln!(o, "create-empty = true");
            }
        }
        StepKind::JsonGroupFile {
            file,
            config,
            key_elements,
            newline,
            create_empty,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            let config =
                toml::Value::try_from(config.as_ref()).expect("JSON group config serializes");
            let _ = writeln!(o, "config = {config}");
            if !key_elements.is_empty() {
                let items: Vec<String> = key_elements.iter().map(|v| q(v)).collect();
                let _ = writeln!(o, "key-elements = [{}]", items.join(", "));
            }
            if *newline {
                let _ = writeln!(o, "newline = true");
            }
            if *create_empty {
                let _ = writeln!(o, "create-empty = true");
            }
        }
        StepKind::Select {
            columns,
            keep_unspecified,
        } => {
            arr(o, columns);
            if *keep_unspecified {
                let _ = writeln!(o, "keep-unspecified = true");
            }
        }
        StepKind::Remove { columns } | StepKind::FromResult { columns } => arr(o, columns),
        StepKind::CopyField { from, to } => {
            let _ = writeln!(o, "from = {}", q(from));
            let _ = writeln!(o, "to = {}", q(to));
        }
        StepKind::SetConstant {
            column,
            value,
            resolve,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            opt(o, "value", value);
            if *resolve {
                let _ = writeln!(o, "resolve = true");
            }
        }
        StepKind::Rename { columns } | StepKind::Constant { columns } => table(o, columns),
        StepKind::Cast { columns } => {
            let v: Vec<(String, String)> = columns
                .iter()
                .map(|(c, t)| (c.clone(), type_text(*t)))
                .collect();
            table(o, &v);
        }
        StepKind::Calc { columns } => table(o, columns),
        StepKind::Map {
            column,
            to,
            values,
            default,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            opt(o, "to", to);
            let items: Vec<String> = values
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "values = {{ {} }}", items.join(", "));
            opt(o, "default", default);
        }
        StepKind::IfNull { columns, all } => {
            if !columns.is_empty() {
                table(o, columns);
            }
            opt(o, "all", all);
        }
        StepKind::Split {
            column,
            separator,
            regex,
            into,
            keep,
            append,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            let k = if *regex { "pattern" } else { "separator" };
            let _ = writeln!(o, "{k} = {}", q(separator));
            let items: Vec<String> = into.iter().map(|a| q(a)).collect();
            let _ = writeln!(o, "into = [{}]", items.join(", "));
            if *keep {
                let _ = writeln!(o, "keep = true");
            }
            if *append {
                let _ = writeln!(o, "append = true");
            }
        }
        StepKind::Flatten { column, into } => {
            let _ = writeln!(o, "column = {}", q(column));
            let items: Vec<String> = into.iter().map(|a| q(a)).collect();
            let _ = writeln!(o, "into = [{}]", items.join(", "));
        }
        StepKind::SplitRows {
            column,
            separator,
            regex,
            to,
            number,
            enclosure,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            let k = if *regex { "pattern" } else { "separator" };
            let _ = writeln!(o, "{k} = {}", q(separator));
            opt(o, "to", to);
            opt(o, "number", number);
            opt(o, "enclosure", enclosure);
        }
        StepKind::FileExists {
            column,
            result,
            file_type,
        } => {
            let _ = writeln!(o, "column = {}\nresult = {}", q(column), q(result));
            opt(o, "file-type", file_type);
        }
        StepKind::XmlExplode {
            column,
            r#loop,
            fields,
            from_file,
        } => {
            let _ = writeln!(o, "column = {}\nloop = {}", q(column), q(r#loop));
            let items: Vec<String> = fields
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
            if *from_file {
                let _ = writeln!(o, "from-file = true");
            }
        }
        StepKind::JsonExplode {
            column,
            path,
            fields,
            number,
            keep_empty,
            keep,
        } => {
            let _ = writeln!(o, "column = {}", q(column));
            opt(o, "path", path);
            if !fields.is_empty() {
                let items: Vec<String> = fields
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
            }
            opt(o, "number", number);
            if !*keep_empty {
                let _ = writeln!(o, "keep-empty = false");
            }
            if *keep {
                let _ = writeln!(o, "keep = true");
            }
        }
        StepKind::YamlFields { column, fields } => {
            let _ = writeln!(o, "column = {}", q(column));
            let items: Vec<String> = fields
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
        }
        StepKind::HopFieldSplit {
            column,
            separator,
            enclosure,
            escape,
            into,
            keep,
        } => {
            let _ = writeln!(
                o,
                "column = {}\nseparator = {}\nenclosure = {}",
                q(column),
                q(separator),
                q(enclosure)
            );
            opt(o, "escape", escape);
            let items: Vec<String> = into.iter().map(|v| q(v)).collect();
            let _ = writeln!(o, "into = [{}]", items.join(", "));
            if *keep {
                let _ = writeln!(o, "keep = true");
            }
        }
        StepKind::CsvFields { columns, header } => {
            arr(o, columns);
            let _ = writeln!(o, "header = {header}");
        }
        StepKind::JsonGroup(config) => {
            let config =
                toml::Value::try_from(config.as_ref()).expect("JSON group config serializes");
            let _ = writeln!(o, "config = {config}");
        }
        StepKind::JavaScript(config) => {
            let _ = writeln!(o, "script = {}", q(&config.script));
            if !config.start.is_empty() {
                let _ = writeln!(o, "start = {}", q(&config.start));
            }
            if let Some(seconds) = config.time_limit {
                let _ = writeln!(o, "time-limit = {seconds}");
            }
            if config.hop_columns {
                let _ = writeln!(o, "hop-columns = true");
            }
            let outputs: Vec<String> = config
                .outputs
                .iter()
                .map(|output| {
                    toml::Value::try_from(output)
                        .expect("a script output serializes")
                        .to_string()
                })
                .collect();
            let _ = writeln!(o, "outputs = [{}]", outputs.join(", "));
        }
        StepKind::Mask(columns) => {
            o.push_str(&crate::mask::to_toml(columns, q));
        }
        StepKind::IfNullType { values } => {
            let items: Vec<String> = values
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "values = {{ {} }}", items.join(", "));
        }
        _ => unreachable!("written elsewhere"),
    }
}
