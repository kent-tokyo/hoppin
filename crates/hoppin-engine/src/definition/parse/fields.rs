//! Reading steps that change columns.

use super::*;

pub(super) fn step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let columns_list = || f.columns_list();
    let columns_pairs = || f.columns_pairs();
    let what = &f.what;
    Ok(match f.ty.as_str() {
        "select" => StepKind::Select {
            keep_unspecified: match get("keep-unspecified") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `keep-unspecified` must be true or false")),
            },
            columns: columns_list()?,
        },
        "remove" => StepKind::Remove {
            columns: columns_list()?,
        },
        "copy-field" => StepKind::CopyField {
            from: text(req("from")?, "from").map_err(|e| format!("{what}: {e}"))?,
            to: text(req("to")?, "to").map_err(|e| format!("{what}: {e}"))?,
        },
        "set-constant" => StepKind::SetConstant {
            column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
            value: opt("value")?,
            resolve: match get("resolve") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `resolve` must be true or false")),
            },
        },
        "rename" => StepKind::Rename {
            columns: columns_pairs()?,
        },
        "constant" => StepKind::Constant {
            columns: columns_pairs()?,
        },
        "cast" => StepKind::Cast {
            columns: columns_pairs()?
                .into_iter()
                .map(|(c, ty)| {
                    parse_type(&ty)
                        .map(|t| (c.clone(), t))
                        .map_err(|e| format!("{what}: column `{c}`: {e}"))
                })
                .collect::<Result<_, _>>()?,
        },
        "calc" => {
            let columns = columns_pairs()?;
            for (c, e) in &columns {
                f.functions
                    .check(e)
                    .map_err(|err| format!("{what}: column `{c}`: {err}"))?;
            }
            StepKind::Calc { columns }
        }
        "map" => StepKind::Map {
            column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
            to: opt("to")?,
            values: {
                let v = pairs(req("values")?, "values").map_err(|e| format!("{what}: {e}"))?;
                if v.is_empty() {
                    return Err(format!("{what}: `values` is empty"));
                }
                v
            },
            default: opt("default")?,
        },
        "if-null" => {
            let columns = match get("columns") {
                Some(v) => pairs(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            let all = opt("all")?;
            if columns.is_empty() && all.is_none() {
                return Err(format!(
                    "{what}: an if-null step needs `columns` (columns = {{ \"備考\" = \"なし\" }}) or `all` (all = \"0\")"
                ));
            }
            StepKind::IfNull { columns, all }
        }
        "flatten" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let into = list(req("into")?, "into").map_err(|e| format!("{what}: {e}"))?;
            if into.is_empty() {
                return Err(format!("{what}: flatten needs at least one target"));
            }
            StepKind::Flatten { column, into }
        }
        "split" | "split-rows" => split_step(f)?,
        "file-exists" => StepKind::FileExists {
            column: text(req("column")?, "column")?,
            result: text(req("result")?, "result")?,
            file_type: opt("file-type")?,
        },
        "json-explode" => json_explode_step(f)?,
        "xml-explode" => xml_explode_step(f)?,
        "yaml-fields" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let fields = pairs(req("fields")?, "fields").map_err(|e| format!("{what}: {e}"))?;
            crate::json::YamlFields::new(column.clone(), fields.clone())
                .map_err(|e| format!("{what}: {e}"))?;
            StepKind::YamlFields { column, fields }
        }
        "hop-field-split" => hop_field_split_step(f)?,
        "csv-fields" => {
            let columns = list(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
            if columns.is_empty() || columns.iter().collect::<BTreeSet<_>>().len() != columns.len()
            {
                return Err(format!("{what}: columns must be nonempty and unique"));
            }
            let header = match get("header") {
                None => true,
                Some(Value::Boolean(v)) => *v,
                _ => return Err(format!("{what}: header must be true or false")),
            };
            StepKind::CsvFields { columns, header }
        }
        "json-group" => {
            let config: crate::json_group::JsonGroupConfig = req("config")?
                .clone()
                .try_into()
                .map_err(|e| format!("{what}: invalid JSON group config: {e}"))?;
            if config.output.trim().is_empty() {
                return Err(format!("{what}: JSON output column is empty"));
            }
            StepKind::JsonGroup(Box::new(config))
        }
        "javascript" => {
            let mut table = toml::map::Map::new();
            for key in ["script", "start", "outputs", "time-limit", "hop-columns"] {
                if let Some(v) = f.get(key) {
                    table.insert(key.into(), v.clone());
                }
            }
            let config: crate::javascript::JavaScriptConfig = toml::Value::Table(table)
                .try_into()
                .map_err(|e| format!("{what}: invalid javascript step: {e}"))?;
            if config.outputs.is_empty() {
                return Err(format!("{what}: `outputs` is empty"));
            }
            if let Some(o) = config
                .outputs
                .iter()
                .find(|o| !crate::javascript::TYPES.contains(&o.kind.as_str()))
            {
                return Err(format!(
                    "{what}: output type `{}` is not one of {}",
                    o.kind,
                    crate::javascript::TYPES.join(", ")
                ));
            }
            StepKind::JavaScript(Box::new(config))
        }
        "mask" => StepKind::Mask(Box::new(crate::mask::parse(req("columns")?, what)?)),
        "if-null-type" => if_null_type_step(f)?,
        other => unreachable!("`{other}` is read elsewhere"),
    })
}

fn split_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let ty = f.ty.as_str();
    Ok({
        let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
        let (separator, regex) = match (opt("separator")?, opt("pattern")?) {
            (Some(s), None) if !s.is_empty() => (s, false),
            (None, Some(p)) => {
                if !p.contains("${") {
                    regex::Regex::new(&p).map_err(|e| format!("{what}: pattern `{p}`: {e}"))?;
                }
                (p, true)
            }
            _ => {
                return Err(format!(
                    "{what}: a {ty} step needs `separator` (separator = \",\") or `pattern` (a regular expression, pattern = \"[,、]\"), not both"
                ));
            }
        };
        if ty == "split" {
            let into = list(req("into")?, "into").map_err(|e| format!("{what}: {e}"))?;
            if into.is_empty() {
                return Err(format!("{what}: `into` is empty"));
            }
            let keep = match get("keep") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `keep` is true or false")),
            };
            let append = match get("append") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `append` is true or false")),
            };
            if append && !keep {
                return Err(format!("{what}: `append` requires `keep = true`"));
            }
            StepKind::Split {
                column,
                separator,
                regex,
                into,
                keep,
                append,
            }
        } else {
            let enclosure = opt("enclosure")?.filter(|e| !e.is_empty());
            if let Some(e) = &enclosure {
                if e.chars().count() != 1 {
                    return Err(format!(
                        "{what}: `enclosure` is one character (enclosure = '\"'), not `{e}`"
                    ));
                }
                if regex {
                    return Err(format!(
                        "{what}: `enclosure` works with `separator`, not with `pattern`"
                    ));
                }
            }
            StepKind::SplitRows {
                column,
                separator,
                regex,
                to: opt("to")?,
                number: opt("number")?,
                enclosure,
            }
        }
    })
}

fn xml_explode_step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let column = text(f.req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
    let r#loop = text(f.req("loop")?, "loop").map_err(|e| format!("{what}: {e}"))?;
    let fields = pairs(f.req("fields")?, "fields").map_err(|e| format!("{what}: {e}"))?;
    let from_file = match f.get("from-file") {
        None => false,
        Some(toml::Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `from-file` is true or false")),
    };
    if !r#loop.contains("${") && !fields.iter().any(|(_, p)| p.contains("${")) {
        crate::xml::check(&r#loop, &fields).map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(StepKind::XmlExplode {
        column,
        r#loop,
        fields,
        from_file,
    })
}

fn json_explode_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
    let fields = match get("fields") {
        None => Vec::new(),
        Some(v) => pairs(v, "fields").map_err(|e| {
            format!(
                "{what}: {e}; for example fields = {{ sku = \"sku\", \"品名\" = \"product.name\" }}"
            )
        })?,
    };
    let keep_empty = match get("keep-empty") {
        None => true,
        Some(Value::Boolean(b)) => *b,
        Some(_) => {
            return Err(format!(
                "{what}: `keep-empty` is true (a row with an empty array stays, default) or false"
            ));
        }
    };
    let keep = match get("keep") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `keep` is true or false")),
    };
    let path = opt("path")?;
    if !path.as_deref().unwrap_or("").contains("${")
        && !fields.iter().any(|(_, p)| p.contains("${"))
    {
        crate::json::JsonExplode::new(
            column.clone(),
            path.as_deref(),
            &fields,
            None,
            keep_empty,
            keep,
        )
        .map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(StepKind::JsonExplode {
        column,
        path,
        fields,
        number: opt("number")?,
        keep_empty,
        keep,
    })
}

fn hop_field_split_step(f: &Fields) -> Result<StepKind, String> {
    let get = |k: &str| f.get(k);
    let req = |k: &str| f.req(k);
    let opt = |k: &str| f.opt(k);
    let what = &f.what;
    let column = text(req("column")?, "column")?;
    let separator = text(req("separator")?, "separator")?;
    let enclosure = opt("enclosure")?.unwrap_or_default();
    let escape = opt("escape")?.filter(|v| !v.is_empty());
    let into = list(req("into")?, "into")?;
    let keep = match get("keep") {
        None => false,
        Some(Value::Boolean(v)) => *v,
        _ => return Err(format!("{what}: keep must be true or false")),
    };
    if separator.is_empty() || into.is_empty() || (enclosure.is_empty() && escape.is_none()) {
        return Err(format!(
            "{what}: separator and output fields are required, and at least one of enclosure or escape"
        ));
    }
    Ok(StepKind::HopFieldSplit {
        column,
        separator,
        enclosure,
        escape,
        into,
        keep,
    })
}

fn if_null_type_step(f: &Fields) -> Result<StepKind, String> {
    let req = |k: &str| f.req(k);
    let what = &f.what;
    let values = pairs(req("values")?, "values").map_err(|e| format!("{what}: {e}"))?;
    if values.is_empty() {
        return Err(format!("{what}: at least one type is required"));
    }
    for (kind, _) in &values {
        if ![
            "String",
            "Integer",
            "Number",
            "BigNumber",
            "Boolean",
            "Date",
            "Timestamp",
        ]
        .contains(&kind.as_str())
        {
            return Err(format!("{what}: unsupported value type `{kind}`"));
        }
    }
    Ok(StepKind::IfNullType { values })
}
