//! Import of Hop's value transforms (Calculator, String operations,
//! Replace in string, Value mapper, If null, ...) as `calc`, `map` and
//! `if-null` steps.

mod calc;
mod fields;
mod grid;
mod rows;
mod strings;
#[cfg(test)]
use calc::calculation;
pub(crate) use calc::calculator;
use calc::formula;
pub(crate) use fields::concat_fields;
use fields::{
    checksum, coalesce, field_splitter, if_null, random_value, repeat_fields, sequence,
    value_mapper, without_leading_zeros,
};
use grid::grid;
pub(crate) use rows::group_by;
use rows::{
    analytic_query, denormaliser, from_result, merge_join, merge_rows, normaliser, sort_rows,
    split_to_rows, stream_lookup, switch_case, unique, validator,
};
use strings::{regex_eval, replace_string, string_cut, string_operation};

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

#[cfg(test)]
#[path = "coalesce_empty_tests.rs"]
mod coalesce_empty_tests;

#[cfg(test)]
#[path = "hop_concat_delimiter_spaces_tests.rs"]
mod hop_concat_delimiter_spaces_tests;

/// Concat fields: a `calc` column joining the fields like a CSV line.
#[cfg(test)]
#[path = "hop_concat_null_tests.rs"]
mod hop_concat_null_tests;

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
        "GroupBy" | "MemoryGroupBy" => group_by(s, &Default::default(), notes),
        "Unique" | "UniqueRowsByHashSet" => unique(s, notes),
        "MergeJoin" => merge_join(s, notes),
        "StreamLookup" => stream_lookup(s, notes),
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

#[cfg(test)]
#[path = "hop_generator_text_tests.rs"]
mod hop_generator_text_tests;

#[cfg(test)]
#[path = "calculator_date_diff_tests.rs"]
mod calculator_date_diff_tests;

#[cfg(test)]
#[path = "string_padding_tests.rs"]
mod string_padding_tests;

#[cfg(test)]
#[path = "replace_whitespace_tests.rs"]
mod replace_whitespace_tests;

#[cfg(test)]
#[path = "value_mapper_whitespace_tests.rs"]
mod value_mapper_whitespace_tests;

#[path = "hop_ifnull_types.rs"]
mod value_type_null;
#[cfg(test)]
#[path = "hop_ifnull_types_tests.rs"]
mod value_type_null_tests;

#[cfg(test)]
#[path = "sort_unique_tests.rs"]
mod sort_unique_tests;

/// `ints`: fields the pipeline's inputs declare as Integer; Hop averages
/// them as integers (cut toward zero), so the import does too.
#[cfg(test)]
#[path = "group_ignore_all_tests.rs"]
mod group_ignore_all_tests;

#[cfg(test)]
#[path = "group_ignore_summary_tests.rs"]
mod group_ignore_summary_tests;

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

#[cfg(test)]
#[path = "hop_switch_spaces_tests.rs"]
mod hop_switch_spaces_tests;

#[cfg(test)]
#[path = "validator_forbidden_tests.rs"]
mod validator_forbidden_tests;

#[cfg(test)]
#[path = "field_split_enclosure_tests.rs"]
mod field_split_enclosure_tests;

#[cfg(test)]
#[path = "field_split_combined_tests.rs"]
mod field_split_combined_tests;

#[cfg(test)]
#[path = "field_split_escape_tests.rs"]
mod field_split_escape_tests;

#[cfg(test)]
#[path = "hop_nullif_spaces_tests.rs"]
mod hop_nullif_spaces_tests;

#[cfg(test)]
#[path = "hop_denormaliser_runs_tests.rs"]
mod hop_denormaliser_runs_tests;

#[cfg(test)]
#[path = "hop_denormaliser_key_spaces_tests.rs"]
mod hop_denormaliser_key_spaces_tests;

#[cfg(test)]
#[path = "hop_analytic_column_tests.rs"]
mod hop_analytic_column_tests;

#[cfg(test)]
#[path = "split_global_number_tests.rs"]
mod split_global_number_tests;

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
            r"regex_replace(hop_escape_xml10(x), '\p{Nd}', '')"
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
        let c = |x: &str| {
            calculation(
                &el(&format!("<calculation>{x}</calculation>")),
                &Default::default(),
            )
        };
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
            "hop_working_diff(to, from)"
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
