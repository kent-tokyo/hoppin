//! Import of Hop's value transforms (Calculator, String operations,
//! Replace in string, Value mapper, If null, ...) as `calc`, `map` and
//! `if-null` steps.

mod calc;
mod fields;
mod grid;
pub(crate) mod rows;
mod strings;
#[cfg(test)]
use calc::calculation;
pub(crate) use calc::calculator;
use calc::formula;
pub(crate) use fields::concat_fields;
use fields::{
    checksum, coalesce, fake, field_splitter, if_null, random_value, repeat_fields, sequence,
    value_mapper, without_leading_zeros,
};
use grid::grid;
pub(crate) use rows::group_by;
use rows::{
    analytic_query, denormaliser, from_result, fuzzy_match, json_output, merge_join, merge_rows,
    normaliser, sort_rows, split_to_rows, stream_lookup, switch_case, text_chunker, unique,
    validator,
};
use strings::{regex_eval, replace_string, string_cut, string_operation};

#[cfg(test)]
#[path = "../tests/unit/validator_only_null_tests.rs"]
mod validator_only_null_tests;

#[cfg(test)]
#[path = "../tests/unit/calculator_calendar_tests.rs"]
mod calculator_calendar_tests;

#[cfg(test)]
#[path = "../tests/unit/unique_consecutive_tests.rs"]
mod unique_consecutive_tests;

use hoppin_engine::definition::{PivotColumn, StepDef, StepKind};

use crate::import::{HopTypes, column, hop_type, literal, named};
use crate::model::Step;
use crate::xml::Element;

#[cfg(test)]
#[path = "../tests/unit/week_number_tests.rs"]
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
#[path = "../tests/unit/hop_group_separator_tests.rs"]
mod hop_group_separator_tests;

fn fields(e: &Element) -> Vec<&Element> {
    e.child("fields")
        .map(|f| f.children_named("field").collect())
        .unwrap_or_default()
}

/// Add a checksum: a `calc` with `md5(...)`, `crc32(...)` and so on over
/// the listed fields.
#[cfg(test)]
#[path = "../tests/unit/hop_group_newline_tests.rs"]
mod hop_group_newline_tests;

#[cfg(test)]
#[path = "../tests/unit/coalesce_empty_tests.rs"]
mod coalesce_empty_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_concat_delimiter_spaces_tests.rs"]
mod hop_concat_delimiter_spaces_tests;

/// Concat fields: a `calc` column joining the fields like a CSV line.
#[cfg(test)]
#[path = "../tests/unit/hop_concat_null_tests.rs"]
mod hop_concat_null_tests;

/// Hop's Java expression, for the part of Java `hop_java` runs.
pub(crate) const MERGE_SORTS_NOTE: &str = ": Hoppin sorts both inputs itself, so the sort steps in front of the merge join are no longer needed (they do no harm)";

pub(crate) fn java_expression(s: &Step, types: &HopTypes) -> Result<Vec<StepDef>, String> {
    let mut known: Vec<(String, String)> =
        types.iter().map(|(n, t)| (n.clone(), t.clone())).collect();
    known.sort();
    let mut columns = Vec::new();
    for f in s.element.children_named("formula") {
        let code = f.raw_text_of("formula_string").unwrap_or("").trim();
        let name = txt(f, "replace_field")
            .or_else(|| txt(f, "field_name"))
            .ok_or("a Java expression without a field name")?;
        let ty = txt(f, "value_type").unwrap_or("");
        let (used, result) = hoppin_engine::funcs::check_java_expression(code, &known)
            .map_err(|e| format!("the Java expression of {name} is not supported: {e}"))?;
        if result != ty {
            return Err(format!(
                "the Java expression of {name} gives {result}, not the declared {ty}"
            ));
        }
        let mut args = vec![literal(code, "String")];
        for field in used {
            let ty = types.get(&field).map_or("String", String::as_str);
            args.push(literal(&format!("{field}:{ty}"), "String"));
            args.push(column(&field));
        }
        columns.push((name.to_string(), format!("hop_java({})", args.join(", "))));
        // A later expression can read this one.
        known.retain(|(n, _)| n != name);
        known.push((name.to_string(), ty.to_string()));
    }
    if columns.is_empty() {
        return Err("a Java expression step without expressions".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }])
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
        "Calculator" => calculator(s, notes, &Default::default()),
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
        "GroupBy" | "MemoryGroupBy" => group_by(s, &Default::default(), &Default::default(), notes),
        "Unique" | "UniqueRowsByHashSet" => unique(s, notes),
        "MergeJoin" => merge_join(s, notes),
        "StreamLookup" => stream_lookup(s, notes),
        "FuzzyMatch" => fuzzy_match(s, notes),
        "TextChunker" => text_chunker(s),
        "JsonOutput" => json_output(s, notes),
        "SwitchCase" => switch_case(s),
        "Validator" => validator(s, notes),
        "ConcatFields" => concat_fields(s, notes, None),
        "Coalesce" => coalesce(s),
        "CheckSum" => checksum(s, notes),
        "Sequence" | "FieldsChangeSequence" => {
            if txt(&s.element, "counter_name").is_some() && flag(&s.element, "use_counter") {
                notes.push(format!(
                    "{}: steps with the same counter name share one counter; here each step counts by itself",
                    s.name
                ));
            }
            sequence(s)
        }
        "FieldSplitter" => field_splitter(s, notes),
        "Flattener" => crate::hop_flatten::import(s),
        "SplitFieldToRows3" => split_to_rows(s),
        "Normaliser" => normaliser(s),
        "Denormaliser" => denormaliser(s, notes),
        "AnalyticQuery" => analytic_query(s),
        "MergeRows" => merge_rows(s),
        "DataGrid" | "RowGenerator" => grid(s, notes),
        "RandomValue" => random_value(s, notes),
        "Fake" => fake(s, notes),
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
#[path = "../tests/unit/repeat_indicator_tests.rs"]
mod repeat_indicator_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_generator_text_tests.rs"]
mod hop_generator_text_tests;

#[cfg(test)]
#[path = "../tests/unit/calculator_date_diff_tests.rs"]
mod calculator_date_diff_tests;

#[cfg(test)]
#[path = "../tests/unit/string_padding_tests.rs"]
mod string_padding_tests;

#[cfg(test)]
#[path = "../tests/unit/replace_whitespace_tests.rs"]
mod replace_whitespace_tests;

#[cfg(test)]
#[path = "../tests/unit/value_mapper_whitespace_tests.rs"]
mod value_mapper_whitespace_tests;

#[path = "hop_ifnull_types.rs"]
mod value_type_null;
#[cfg(test)]
#[path = "../tests/unit/hop_ifnull_types_tests.rs"]
mod value_type_null_tests;

#[cfg(test)]
#[path = "../tests/unit/sort_unique_tests.rs"]
mod sort_unique_tests;

/// `ints`: fields the pipeline's inputs declare as Integer; Hop averages
/// them as integers (cut toward zero), so the import does too.
#[cfg(test)]
#[path = "../tests/unit/group_ignore_all_tests.rs"]
mod group_ignore_all_tests;

#[cfg(test)]
#[path = "../tests/unit/group_ignore_summary_tests.rs"]
mod group_ignore_summary_tests;

#[cfg(test)]
#[path = "../tests/unit/import_std_stream_lookup_default_spaces_test.rs"]
mod stream_lookup_default_spaces_test;

#[cfg(test)]
#[path = "../tests/unit/hop_switch_spaces_tests.rs"]
mod hop_switch_spaces_tests;

#[cfg(test)]
#[path = "../tests/unit/validator_forbidden_tests.rs"]
mod validator_forbidden_tests;

#[cfg(test)]
#[path = "../tests/unit/field_split_enclosure_tests.rs"]
mod field_split_enclosure_tests;

#[cfg(test)]
#[path = "../tests/unit/field_split_combined_tests.rs"]
mod field_split_combined_tests;

#[cfg(test)]
#[path = "../tests/unit/field_split_escape_tests.rs"]
mod field_split_escape_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_nullif_spaces_tests.rs"]
mod hop_nullif_spaces_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_denormaliser_runs_tests.rs"]
mod hop_denormaliser_runs_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_denormaliser_key_spaces_tests.rs"]
mod hop_denormaliser_key_spaces_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_analytic_column_tests.rs"]
mod hop_analytic_column_tests;

#[cfg(test)]
#[path = "../tests/unit/split_global_number_tests.rs"]
mod split_global_number_tests;

#[cfg(test)]
#[path = "../tests/unit/import_std_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/regex_eval_tests.rs"]
mod regex_eval_tests;

#[cfg(test)]
#[path = "../tests/unit/hop_normaliser_label_spaces_tests.rs"]
mod hop_normaliser_label_spaces_tests;
