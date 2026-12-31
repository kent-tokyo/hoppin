//! Building the row-by-row transform of a step.

use super::*;

pub(crate) fn transform(step: &StepDef) -> Result<Option<Box<dyn Transform + Send>>, String> {
    let mem = |m: &Option<String>| -> Result<Option<usize>, String> {
        m.as_deref()
            .map(crate::spill::parse_memory)
            .transpose()
            .map_err(|e| format!("step `{}`: {e}", step.name))
    };
    Ok(match &step.kind {
        StepKind::Delay { millis } => Some(Box::new(crate::transform::Delay::new(*millis))),
        StepKind::DynamicDelay {
            amount,
            scale,
            timeout_field,
            scale_field,
        } => Some(Box::new(crate::transform::DynamicDelay::new(
            *amount,
            *scale,
            timeout_field.clone(),
            scale_field.clone(),
        ))),
        StepKind::Select {
            columns,
            keep_unspecified,
        } => Some(Box::new(
            Select::new(columns.clone()).keeping_unspecified(*keep_unspecified),
        )),
        StepKind::Remove { columns } => Some(Box::new(Remove::new(columns.clone()))),
        StepKind::CopyField { from, to } => Some(Box::new(crate::copy_field::CopyField::new(
            from.clone(),
            to.clone(),
        ))),
        StepKind::SetConstant { column, value, .. } => Some(Box::new(
            crate::set_constant::SetConstant::new(column.clone(), value.clone()),
        )),
        StepKind::Rename { columns } => Some(Box::new(Rename::new(columns.clone()))),
        StepKind::Cast { columns } => Some(Box::new(Cast::new(columns.clone()))),
        StepKind::Filter { condition } => {
            Some(Box::new(Where::new(condition).map_err(|e| {
                format!("step `{}`: condition: {e}", step.name)
            })?))
        }
        StepKind::HopRowStatus {
            cases,
            otherwise,
            string_fields,
        } => Some(Box::new(
            crate::hop_row_status::HopRowStatus::new(cases, otherwise, string_fields)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::HopYearGuard {
            field,
            year,
            footer_values,
        } => Some(Box::new(
            crate::hop_year_guard::HopYearGuard::new(field, year, footer_values)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Calc { columns } => Some(Box::new(
            Calc::new(columns.clone()).map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Map {
            column,
            to,
            values,
            default,
        } => Some(Box::new(MapValues::new(
            column.clone(),
            to.clone(),
            values.clone(),
            default.clone(),
        ))),
        StepKind::IfNull { columns, all } => {
            Some(Box::new(IfNull::new(columns.clone(), all.clone())))
        }
        StepKind::Sort { columns, memory } => Some(Box::new(Sort::new(
            columns.iter().map(|c| sort_key(c)).collect(),
            mem(memory)?,
        ))),
        StepKind::GroupBy {
            group,
            aggregates,
            memory,
            ignore_field,
        } => Some(Box::new(
            GroupBy::new(
                group.clone(),
                aggregates
                    .iter()
                    .map(|(c, a)| {
                        Aggregate::parse(a)
                            .map(|a| (c.clone(), a))
                            .map_err(|e| format!("step `{}`: aggregates.{c}: {e}", step.name))
                    })
                    .collect::<Result<_, _>>()?,
                mem(memory)?,
            )
            .with_ignore_field(ignore_field.clone()),
        )),
        StepKind::GroupByAll {
            group,
            aggregates,
            memory,
            line_number,
            ignore_field,
        } => Some(Box::new(
            GroupByAll::new(
                group.clone(),
                aggregates
                    .iter()
                    .map(|(c, a)| {
                        Aggregate::parse(a)
                            .map(|a| (c.clone(), a))
                            .map_err(|e| format!("step `{}`: aggregates.{c}: {e}", step.name))
                    })
                    .collect::<Result<_, _>>()?,
                mem(memory)?,
                line_number.clone(),
            )
            .with_ignore_field(ignore_field.clone()),
        )),
        StepKind::Unique { columns } => Some(Box::new(Unique::new(columns.clone()))),
        StepKind::UniqueConsecutive {
            columns,
            count,
            ignore_case,
        } => Some(Box::new(
            UniqueConsecutive::new(columns.clone(), count.clone())
                .with_ignore_case(ignore_case.clone()),
        )),
        StepKind::Join {
            keys,
            right_keys,
            how,
            memory,
            ..
        } => Some(Box::new(Join::new(
            JoinType::parse(how).map_err(|e| format!("step `{}`: how: {e}", step.name))?,
            keys.clone(),
            if right_keys.is_empty() {
                keys.clone()
            } else {
                right_keys.clone()
            },
            mem(memory)?,
        ))),
        StepKind::Switch {
            column,
            cases,
            default,
            contains,
        } => Some(Box::new(crate::transform::Switch::new(
            column.clone(),
            cases.clone(),
            default.is_some(),
            *contains,
        ))),
        StepKind::Flatten { column, into } => Some(Box::new(crate::flatten::Flatten::new(
            column.clone(),
            into.clone(),
        ))),
        StepKind::Split {
            column,
            separator,
            regex,
            into,
            keep,
            append,
        } => Some(Box::new(
            crate::transform::Split::new(
                column.clone(),
                separator_of(step, separator, *regex)?,
                into.clone(),
                *keep,
            )
            .append_kept(*append),
        )),
        StepKind::DetectLastRow { column } => Some(Box::new(crate::transform::DetectLastRow::new(
            column.clone(),
        ))),
        StepKind::CloneRows {
            count,
            count_column,
            flag,
            number,
        } => Some(Box::new(crate::transform::CloneRows::new(
            *count,
            count_column.clone(),
            flag.clone(),
            number.clone(),
        ))),
        StepKind::SplitRows {
            column,
            separator,
            regex,
            to,
            number,
            enclosure,
        } => Some(Box::new(crate::transform::SplitRows::new(
            column.clone(),
            match enclosure.as_deref().and_then(|e| e.chars().next()) {
                Some(q) => crate::transform::Separator::Enclosed(separator.clone(), q),
                None => separator_of(step, separator, *regex)?,
            },
            to.clone(),
            number.clone(),
        ))),
        StepKind::JsonExplode {
            column,
            path,
            fields,
            number,
            keep_empty,
            keep,
        } => Some(Box::new(
            crate::json::JsonExplode::new(
                column.clone(),
                path.as_deref(),
                fields,
                number.clone(),
                *keep_empty,
                *keep,
            )
            .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::XmlExplode {
            column,
            r#loop,
            fields,
            from_file,
        } => Some(Box::new(
            crate::xml::XmlExplode::new(column.clone(), r#loop.clone(), fields.clone(), *from_file)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::YamlFields { column, fields } => Some(Box::new(
            crate::json::YamlFields::new(column.clone(), fields.clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::HopFieldSplit {
            column,
            separator,
            enclosure,
            escape,
            into,
            keep,
        } => Some(Box::new(
            crate::hop_field_split::HopFieldSplit::new(
                column.clone(),
                separator.clone(),
                enclosure.clone(),
                into.clone(),
                *keep,
            )
            .with_escape(escape.clone()),
        )),
        StepKind::CsvFields { columns, header } => Some(Box::new(
            crate::transform::CsvFields::new(columns.clone(), *header),
        )),
        StepKind::JsonGroup(config) => Some(Box::new(crate::json_group::JsonGroup::new(
            config.as_ref().clone(),
        ))),
        #[cfg(feature = "javascript")]
        StepKind::JavaScript(config) => Some(Box::new(crate::javascript::JavaScript::new(
            config.as_ref().clone(),
        ))),
        StepKind::Mask(columns) => Some(Box::new(crate::mask::Mask::new(columns.to_vec()))),
        StepKind::Sequence {
            column,
            start,
            increment,
            max,
            reset,
        } => Some(Box::new(crate::transform::Sequence::new(
            column.clone(),
            *start,
            *increment,
            *max,
            reset.clone(),
        ))),
        StepKind::Pivot {
            key,
            group,
            columns,
            memory,
        } => Some(Box::new(crate::pivot::Pivot::new(
            key.clone(),
            group.clone(),
            columns
                .iter()
                .map(|c| {
                    Ok(crate::pivot::PivotTarget {
                        name: c.name.clone(),
                        key: c.key.clone(),
                        value: c.value.clone(),
                        func: crate::pivot::agg_fn(&c.aggregate)
                            .map_err(|e| format!("step `{}`: {}: {e}", step.name, c.name))?,
                    })
                })
                .collect::<Result<_, String>>()?,
            mem(memory)?,
        ))),
        StepKind::HopPivot {
            key,
            group,
            columns,
            memory,
        } => Some(Box::new(
            crate::pivot::Pivot::new(
                key.clone(),
                group.clone(),
                columns
                    .iter()
                    .map(|c| {
                        Ok(crate::pivot::PivotTarget {
                            name: c.name.clone(),
                            key: c.key.clone(),
                            value: c.value.clone(),
                            func: crate::pivot::agg_fn(&c.aggregate)
                                .map_err(|e| format!("step `{}`: {}: {e}", step.name, c.name))?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
                mem(memory)?,
            )
            .consecutive(),
        )),
        StepKind::Diff {
            keys,
            values,
            flag,
            changes,
            keep,
            align,
            memory,
            ..
        } => Some(Box::new(
            crate::join::Diff::new(keys.clone(), values.clone(), flag.clone(), mem(memory)?)
                .with_changes(changes.clone())
                .with_keep(keep.clone())
                .aligned(*align),
        )),
        StepKind::Dimension(d) => Some(Box::new(crate::dimension::Dimension::new((**d).clone()))),
        StepKind::KafkaOutput(k) => Some(Box::new(crate::kafka::KafkaOutput::new(
            &step.name,
            (**k).clone(),
        ))),
        StepKind::LdapOutput(l) => Some(Box::new(crate::ldap::LdapOutput::new(
            &step.name,
            (**l).clone(),
        ))),
        StepKind::Neo4jCsv(o) => Some(Box::new(crate::neo4j_csv::Neo4jCsv::new(
            &step.name,
            (**o).clone(),
        ))),
        StepKind::MongoOutput(m) => Some(Box::new(crate::mongo::MongoOutput::new(
            &step.name,
            (**m).clone(),
        ))),
        StepKind::MongoDelete(m) => Some(Box::new(crate::mongo::MongoDelete::new(
            &step.name,
            (**m).clone(),
        ))),
        StepKind::Cypher(c) => Some(Box::new(crate::neo4j::Cypher::new(
            &step.name,
            (**c).clone(),
        ))),
        StepKind::DbQuery(d) => Some(Box::new(crate::db_query::DbQuery::new(
            &step.name,
            (**d).clone(),
        ))),
        StepKind::IfNullType { values } => Some(Box::new(crate::if_null_type::IfNullType::new(
            values.clone(),
        ))),
        StepKind::Repeat { group, columns } => Some(Box::new(
            crate::repeat::Repeat::new(group.clone(), columns.clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Window { group, columns } => Some(Box::new(crate::window::Window::new(
            group.clone(),
            columns
                .iter()
                .map(|(c, f)| {
                    crate::window::WindowFn::parse(c, f)
                        .map_err(|e| format!("step `{}`: columns.{c}: {e}", step.name))
                })
                .collect::<Result<_, _>>()?,
        ))),
        StepKind::Unpivot { key, columns } => Some(Box::new(crate::pivot::Unpivot::new(
            key.clone(),
            columns.clone(),
        ))),
        StepKind::Validate { rules, all } => Some(Box::new(crate::validate::Validate::new(
            rules.clone(),
            *all,
        ))),
        StepKind::Sql(o) => Some(Box::new(
            crate::sql_step::SqlStep::new(&o.sql, &o.functions, mem(&o.memory)?)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Append { memory, .. } => Some(Box::new(Append::new(mem(memory)?))),
        StepKind::Reliability(c) => Some(crate::reliability::build(c)?),
        StepKind::Lookup {
            keys,
            values,
            defaults,
            first,
            options,
            memory,
            ..
        } => {
            let mut l = Lookup::new(keys.clone(), values.clone(), defaults.clone(), mem(memory)?);
            l.keep_first(*first);
            l.options(options.clone());
            Some(Box::new(l))
        }
        StepKind::Constant { columns } => {
            // Several constants: one AddConstant each.
            let mut chain: Vec<Box<dyn Transform + Send>> = Vec::new();
            for (c, v) in columns {
                chain.push(Box::new(AddConstant::new(
                    c.clone(),
                    Value::Text(v.clone()),
                )));
            }
            Some(Box::new(Chain(chain)))
        }
        StepKind::SftpUpload(u) => Some(Box::new(crate::sftp_upload::SftpUpload::new(
            &step.name,
            (**u).clone(),
        ))),
        StepKind::ParquetRead {
            file_column,
            columns,
            base_dir,
        } => Some(Box::new(crate::parquet::ParquetRead::new(
            &step.name,
            file_column.clone(),
            columns.clone(),
            base_dir.clone(),
        ))),
        StepKind::RunEach(r) => Some(Box::new(crate::run_each::RunEach::new(
            &step.name,
            (**r).clone(),
        ))),
        StepKind::Http(h) => Some(Box::new(
            crate::http::Http::new(&step.name, (**h).clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Abort { threshold, message } => Some(Box::new(crate::flow::Abort::new(
            &step.name,
            *threshold,
            message.clone(),
        ))),
        StepKind::Log {
            columns,
            limit,
            message,
        } => Some(Box::new(crate::flow::Log::new(
            &step.name,
            columns.clone(),
            *limit,
            message.clone(),
        ))),
        StepKind::DetectEmpty => Some(Box::new(crate::flow::DetectEmpty::default())),
        // Inputs and outputs pass their rows unchanged.
        _ => None,
    })
}

pub(super) fn separator_of(
    step: &StepDef,
    s: &str,
    regex: bool,
) -> Result<crate::transform::Separator, String> {
    Ok(if regex {
        crate::transform::Separator::Pattern(
            regex::Regex::new(s)
                .map_err(|e| format!("step `{}`: pattern `{s}`: {e}", step.name))?,
        )
    } else {
        crate::transform::Separator::Text(s.to_string())
    })
}

/// Several transforms as one step.
pub(super) struct Chain(Vec<Box<dyn Transform + Send>>);

impl Transform for Chain {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, hoppin_core::data::DataError> {
        let mut s = input.clone();
        for t in &mut self.0 {
            s = t.output_schema(&s)?;
        }
        Ok(s)
    }

    fn apply(
        &mut self,
        mut row: hoppin_core::data::Row,
    ) -> Result<crate::Outcome, hoppin_core::data::DataError> {
        // Only constants: every transform keeps the row.
        for t in &mut self.0 {
            match t.apply(row)? {
                crate::Outcome::Keep(r) => row = r,
                other => return Ok(other),
            }
        }
        Ok(crate::Outcome::Keep(row))
    }
}
