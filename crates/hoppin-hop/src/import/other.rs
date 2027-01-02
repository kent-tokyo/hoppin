//! The other transforms that need more than a few lines.

use super::*;

pub(super) fn step(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    match s.type_id.as_str() {
        "Constant" => {
            let mut columns = Vec::new();
            let mut values = Vec::new();
            let mut casts = Vec::new();
            for f in e
                .child("fields")
                .map(|f| f.children_named("field").collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let name = f
                    .text_of("name")
                    .ok_or("a field without a name")?
                    .to_string();
                // Spaces around the value are part of it.
                let value = f.raw_text_of("nullif").unwrap_or("").to_string();
                // A Timestamp without a format may be written with dashes,
                // which Hop accepts beside its default pattern.
                let iso = f.text_of("type") == Some("Timestamp")
                    && f.text_of("format").is_none_or(str::is_empty)
                    && value.as_bytes().get(4) == Some(&b'-');
                if iso {
                    values.push((
                        name.clone(),
                        format!("hop_empty_to_null({})", column(&name)),
                    ));
                    casts.push((name.clone(), parse_type("timestamp")?));
                } else if let Some(t) = f.text_of("type").filter(|t| *t != "String") {
                    match super::text::text_input_type(f, &name) {
                        Ok(typed) if typed.cast.is_some() => {
                            let (value, cast) = super::text::typed_value(column(&name), &typed);
                            values.push((name.clone(), value));
                            if let Some(cast) = cast {
                                casts.push((name.clone(), cast));
                            }
                        }
                        _ => {
                            let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                                .ok_or_else(|| format!("type {t} is not supported"))?;
                            values.push((
                                name.clone(),
                                format!("hop_empty_to_null({})", column(&name)),
                            ));
                            casts.push((name.clone(), parse_type(&ty)?));
                        }
                    }
                }
                columns.push((name, value));
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::Constant { columns },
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
        "Delay" => {
            let timeout_field = e
                .text_of("timeout_field")
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned);
            let scale_field = if yes(e, "scaletime_from_field") == Some(true) {
                Some(
                    e.text_of("scaletime_field")
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .ok_or("delay scale field is missing")?
                        .to_owned(),
                )
            } else {
                None
            };
            let raw = e.text_of("timeout").unwrap_or("0").trim();
            if raw.contains("${") {
                return Err("delay timeout variables are not supported".into());
            }
            // Hop's static timeout parser falls back to zero and clamps
            // negative values to zero.
            let amount = raw.parse::<i64>().unwrap_or(0).max(0) as u64;
            // Hop DelayMeta recognises these exact static codes and falls
            // back to seconds for every other value. Row scale fields have
            // a separate, more permissive set of aliases.
            let multiplier = match e.text_of("scaletime").unwrap_or("seconds") {
                "milliseconds" => 1,
                "minutes" => 60_000,
                "hours" => 3_600_000,
                _ => 1000,
            };
            if timeout_field.is_some() || scale_field.is_some() {
                one(StepKind::DynamicDelay {
                    amount,
                    scale: multiplier,
                    timeout_field,
                    scale_field,
                })
            } else {
                let millis = amount
                    .checked_mul(multiplier)
                    .filter(|n| *n <= i64::MAX as u64)
                    .ok_or("delay timeout is too large")?;
                one(StepKind::Delay { millis })
            }
        }
        "KafkaProducerOutput" => {
            let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
            kafka_security(e)?;
            let topic_column = if yes(e, "topicInField") == Some(true) {
                Some(
                    t("topicField")
                        .ok_or("the topic comes from a field, but no field is named")?
                        .to_string(),
                )
            } else {
                None
            };
            let servers = t("directBootstrapServers")
                .ok_or("the Kafka servers come from a cluster in metadata; write them in the transform (bootstrap servers)")?;
            one(StepKind::KafkaOutput(Box::new(
                hoppin_engine::kafka::KafkaOutputOptions {
                    servers: servers.to_string(),
                    topic: match &topic_column {
                        Some(_) => String::new(),
                        None => t("topic").ok_or("no topic is set")?.to_string(),
                    },
                    topic_column,
                    key: t("keyField").map(str::to_string),
                    message: t("messageField")
                        .ok_or("no message field is set")?
                        .to_string(),
                },
            )))
        }
        other => unreachable!("`{other}` is imported elsewhere"),
    }
}
