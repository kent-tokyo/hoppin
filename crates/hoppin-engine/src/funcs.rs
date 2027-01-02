//! Functions for expressions ([`crate::expr`]): text, numbers, dates,
//! NULL handling and conversions.

mod call;
mod dates;
mod eval_calendar;
mod eval_convert;
mod eval_encoding;
mod eval_numbers;
mod eval_patterns;
mod eval_strings;
mod fake;
mod hop_js_ops;
mod hop_js_string;

mod hop_number_range;

mod hop_text_file;
mod java;
mod text;

use call::Call;
pub use dates::check_date_pattern;
pub(crate) use dates::midnight;
use dates::*;
pub(crate) use eval_numbers::uuid;
pub use java::check_java_expression;
use text::*;
pub(crate) use text::{JsonStep, json_follow, json_path};

use hoppin_core::data::{DataType, Value};

use hoppin_core::date::{Date, Timestamp, parse_date, parse_timestamp};

use regex::Regex;

use rust_decimal::{Decimal, RoundingStrategy};

use std::borrow::Cow;

use crate::expr::{Expr, Num, conform_into, dec_value, float_dec, num, numeric, truth, unify};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum F {
    HopJs,
    HopJsLength,
    HopJsCharAt,
    HopJsSubstring,
    HopJsSlice,
    HopJsReplace,
    HopJsIndexOf,
    HopJsLastIndexOf,
    HopJsIncludes,
    HopJsStartsWith,
    HopJsEndsWith,
    Base64Encode,
    Base64Decode,
    WorkdaysBetween,
    HopWorkingDiff,
    HopDivide,
    HopRound,
    HopToInteger,
    HopToString,
    HopJava,
    HopCompare,
    Coalesce,
    HopToBoolean,
    HopEmptyToNull,
    HopTextInputString,
    NullIf,
    If,
    IfError,
    Trim,
    Ltrim,
    Rtrim,
    Upper,
    Lower,
    InitCap,
    Length,
    Left,
    Right,
    Substr,
    HopStringCut,
    JsLength,
    JsSubstring,
    JsCharAt,
    JsIndexOf,
    JsIncludes,
    JsStartsWith,
    JsEndsWith,
    JsReplace,
    HopEscapeXml10,
    HopXmlCdata,
    Replace,
    RegexReplace,
    RegexMatch,
    RegexExtract,
    PadLeft,
    PadRight,
    HopPadLeft,
    HopPadRight,
    HopFixed,
    HopNumberFormat,
    HopStringMask,
    Concat,
    Md5,
    Sha1,
    Sha256,
    Sha384,
    Sha512,
    Crc32,
    Adler32,
    CsvLine,
    JsonValue,
    OnlyDigits,
    RemoveDigits,
    SplitPart,
    NormalizeWidth,
    Round,
    RoundHalfEven,
    RoundUp,
    RoundDown,
    Power,
    Today,
    Now,
    /// The time the step was built, at the start of the run: the same for
    /// every row.
    RunStarted,
    ZonedTime,
    Random,
    VectorText,
    HexBytes,
    RandomInt,
    RandomText,
    Uuid,
    Fake,
    MakeDate,
    Floor,
    Ceil,
    Abs,
    Mod,
    Year,
    Month,
    Day,
    Quarter,
    DayOfWeek,
    DayOfYear,
    WeekOfYear,
    HopWeekOfYear,
    IsoWeekYear,
    DateToJdeJulian,
    JdeJulianToDate,
    Hour,
    Minute,
    Second,
    AddDays,
    AddMonths,
    AddHours,
    AddMinutes,
    AddSeconds,
    DaysBetween,
    HopDateDiff,
    FirstDay,
    LastDay,
    ToDate,
    ToTimestamp,
    ToTimestampHop,
    HopToDate,
    HopToDatetime,
    HopInitCap,
    FormatDate,
    ToText,
    ToNumber,
    ToInteger,
    ToBoolean,
    ToFloat,
    HopNumberRange,
}

/// Whether a Text File Input NULL marker can be compared without ambiguous Unicode case conversion.
pub fn supports_hop_text_null_marker(marker: &str) -> bool {
    hop_text_file::supported_marker(marker)
}

/// Name, other accepted names, function, fewest and most arguments.
const FUNCS: &[(&str, &[&str], F, usize, usize)] = &[
    (
        "coalesce",
        &["nvl", "if_null", "ifnull"],
        F::Coalesce,
        2,
        64,
    ),
    ("hop_to_boolean", &[], F::HopToBoolean, 1, 1),
    ("hop_empty_to_null", &[], F::HopEmptyToNull, 1, 1),
    ("hop_text_input_string", &[], F::HopTextInputString, 4, 4),
    ("null_if", &["nullif"], F::NullIf, 2, 2),
    ("if", &["iif"], F::If, 3, 3),
    ("if_error", &["iferror"], F::IfError, 2, 2),
    ("trim", &[], F::Trim, 1, 1),
    ("ltrim", &["trim_left"], F::Ltrim, 1, 1),
    ("rtrim", &["trim_right"], F::Rtrim, 1, 1),
    ("upper", &["ucase"], F::Upper, 1, 1),
    ("lower", &["lcase"], F::Lower, 1, 1),
    ("initcap", &["init_cap", "proper"], F::InitCap, 1, 1),
    ("length", &["len", "char_length"], F::Length, 1, 1),
    ("hop_js", &[], F::HopJs, 2, 4),
    ("hop_js_length", &[], F::HopJsLength, 1, 1),
    ("hop_js_char_at", &[], F::HopJsCharAt, 1, 2),
    ("hop_js_substring", &[], F::HopJsSubstring, 1, 3),
    ("hop_js_slice", &[], F::HopJsSlice, 1, 3),
    ("hop_js_replace", &[], F::HopJsReplace, 3, 3),
    ("hop_js_index_of", &[], F::HopJsIndexOf, 2, 3),
    ("hop_js_last_index_of", &[], F::HopJsLastIndexOf, 2, 3),
    ("hop_js_includes", &[], F::HopJsIncludes, 2, 3),
    ("hop_js_starts_with", &[], F::HopJsStartsWith, 2, 3),
    ("hop_js_ends_with", &[], F::HopJsEndsWith, 2, 3),
    ("left", &[], F::Left, 2, 2),
    ("right", &[], F::Right, 2, 2),
    ("substr", &["substring", "mid"], F::Substr, 2, 3),
    ("hop_string_cut", &[], F::HopStringCut, 3, 3),
    ("js_length", &[], F::JsLength, 1, 1),
    ("js_substring", &[], F::JsSubstring, 2, 3),
    ("js_char_at", &[], F::JsCharAt, 1, 2),
    ("js_index_of", &[], F::JsIndexOf, 2, 3),
    ("js_includes", &[], F::JsIncludes, 2, 2),
    ("js_starts_with", &[], F::JsStartsWith, 2, 2),
    ("js_ends_with", &[], F::JsEndsWith, 2, 2),
    ("js_replace", &[], F::JsReplace, 3, 3),
    ("hop_escape_xml10", &[], F::HopEscapeXml10, 1, 1),
    ("hop_xml_cdata", &[], F::HopXmlCdata, 1, 1),
    ("replace", &[], F::Replace, 3, 3),
    ("regex_replace", &["regexp_replace"], F::RegexReplace, 3, 4),
    (
        "regex_match",
        &["regexp_like", "regex_like"],
        F::RegexMatch,
        2,
        2,
    ),
    (
        "regex_extract",
        &["regexp_substr", "regexp_extract"],
        F::RegexExtract,
        2,
        3,
    ),
    ("pad_left", &["lpad"], F::PadLeft, 2, 3),
    ("pad_right", &["rpad"], F::PadRight, 2, 3),
    ("hop_pad_left", &[], F::HopPadLeft, 3, 3),
    ("hop_pad_right", &[], F::HopPadRight, 3, 3),
    ("hop_fixed", &[], F::HopFixed, 3, 3),
    ("hop_number_format", &[], F::HopNumberFormat, 4, 4),
    ("hop_string_mask", &[], F::HopStringMask, 1, 1),
    ("concat", &[], F::Concat, 1, 64),
    ("hop_number_range", &[], F::HopNumberRange, 2, 3002),
    ("md5", &[], F::Md5, 1, 64),
    ("sha1", &[], F::Sha1, 1, 64),
    ("sha256", &[], F::Sha256, 1, 64),
    ("sha384", &[], F::Sha384, 1, 64),
    ("sha512", &[], F::Sha512, 1, 64),
    ("crc32", &[], F::Crc32, 1, 64),
    ("adler32", &[], F::Adler32, 1, 64),
    ("csv_line", &["join_fields"], F::CsvLine, 3, 64),
    ("json_value", &[], F::JsonValue, 2, 2),
    ("only_digits", &["digits"], F::OnlyDigits, 1, 1),
    ("remove_digits", &[], F::RemoveDigits, 1, 1),
    ("split_part", &[], F::SplitPart, 3, 3),
    ("normalize_width", &[], F::NormalizeWidth, 1, 1),
    ("round", &[], F::Round, 1, 2),
    (
        "round_half_even",
        &["bankers_round"],
        F::RoundHalfEven,
        1,
        2,
    ),
    ("round_up", &[], F::RoundUp, 1, 2),
    ("round_down", &[], F::RoundDown, 1, 2),
    ("power", &["pow"], F::Power, 2, 2),
    ("today", &["current_date"], F::Today, 0, 0),
    ("now", &["current_timestamp"], F::Now, 0, 0),
    ("run_started", &[], F::RunStarted, 0, 0),
    ("zoned_time", &[], F::ZonedTime, 1, 2),
    ("random", &["rand"], F::Random, 0, 0),
    ("vector_text", &[], F::VectorText, 1, 1),
    ("hex_bytes", &[], F::HexBytes, 1, 1),
    ("random_int", &[], F::RandomInt, 0, 0),
    ("random_text", &[], F::RandomText, 0, 0),
    ("uuid", &["uuid4"], F::Uuid, 0, 0),
    ("fake", &[], F::Fake, 1, 1),
    ("make_date", &["date"], F::MakeDate, 3, 3),
    ("floor", &[], F::Floor, 1, 1),
    ("ceil", &["ceiling"], F::Ceil, 1, 1),
    ("abs", &[], F::Abs, 1, 1),
    ("mod", &[], F::Mod, 2, 2),
    ("year", &[], F::Year, 1, 1),
    ("month", &[], F::Month, 1, 1),
    ("day", &["day_of_month"], F::Day, 1, 1),
    ("quarter", &[], F::Quarter, 1, 1),
    ("day_of_week", &["weekday", "dayofweek"], F::DayOfWeek, 1, 1),
    ("day_of_year", &["dayofyear"], F::DayOfYear, 1, 1),
    ("week_of_year", &["week", "iso_week"], F::WeekOfYear, 1, 1),
    ("hop_week_of_year", &[], F::HopWeekOfYear, 3, 3),
    ("iso_week_year", &[], F::IsoWeekYear, 1, 1),
    ("date_to_jde_julian", &[], F::DateToJdeJulian, 1, 1),
    ("jde_julian_to_date", &[], F::JdeJulianToDate, 1, 1),
    ("hour", &[], F::Hour, 1, 1),
    ("minute", &[], F::Minute, 1, 1),
    ("second", &[], F::Second, 1, 1),
    ("add_days", &[], F::AddDays, 2, 2),
    ("add_months", &[], F::AddMonths, 2, 2),
    ("add_hours", &[], F::AddHours, 2, 2),
    ("add_minutes", &[], F::AddMinutes, 2, 2),
    ("add_seconds", &[], F::AddSeconds, 2, 2),
    (
        "days_between",
        &["date_diff", "datediff"],
        F::DaysBetween,
        2,
        2,
    ),
    ("hop_date_diff", &[], F::HopDateDiff, 3, 3),
    (
        "workdays_between",
        &["networkdays", "working_days"],
        F::WorkdaysBetween,
        2,
        2,
    ),
    ("base64_encode", &["to_base64"], F::Base64Encode, 1, 1),
    ("base64_decode", &["from_base64"], F::Base64Decode, 1, 1),
    ("first_day", &["first_day_of_month"], F::FirstDay, 1, 1),
    ("last_day", &["last_day_of_month"], F::LastDay, 1, 1),
    ("to_date", &["date"], F::ToDate, 1, 2),
    ("to_timestamp", &["timestamp"], F::ToTimestamp, 1, 2),
    ("hop_to_timestamp", &[], F::ToTimestampHop, 2, 2),
    ("hop_to_date", &[], F::HopToDate, 2, 2),
    ("hop_to_datetime", &[], F::HopToDatetime, 2, 2),
    ("hop_init_cap", &[], F::HopInitCap, 1, 1),
    ("format_date", &["date_format"], F::FormatDate, 2, 2),
    ("to_text", &["to_string", "text", "string"], F::ToText, 1, 2),
    ("to_number", &["to_decimal", "number"], F::ToNumber, 1, 1),
    ("to_integer", &["to_int", "integer"], F::ToInteger, 1, 1),
    ("to_boolean", &["to_bool"], F::ToBoolean, 1, 1),
    ("hop_working_diff", &[], F::HopWorkingDiff, 2, 2),
    ("hop_divide", &[], F::HopDivide, 2, 2),
    ("hop_round", &[], F::HopRound, 1, 2),
    ("hop_to_integer", &[], F::HopToInteger, 1, 1),
    ("hop_to_string", &[], F::HopToString, 2, 2),
    ("hop_java", &[], F::HopJava, 1, 255),
    ("hop_compare", &[], F::HopCompare, 3, 4),
    ("to_float", &[], F::ToFloat, 1, 1),
];

/// Names of all functions (for documentation and hints).
pub fn names() -> impl Iterator<Item = &'static str> {
    FUNCS.iter().map(|f| f.0)
}

/// Whether there is a function of that name (or other accepted name).
pub(crate) fn known(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    FUNCS
        .iter()
        .any(|(n, alt, ..)| *n == lower || alt.contains(&lower.as_str()))
}

/// A `hop_java` expression and the (name, Hop type) of its fields.
type JavaCall = (java::Program, Vec<(String, String)>);

/// A function in an expression, with its regular expression or date
/// pattern prepared.
#[derive(Debug, Clone)]
pub struct Func {
    f: F,
    name: &'static str,
    re: Option<Regex>,
    pattern: Option<Vec<Pat>>,
    ranges: Option<Vec<hop_number_range::Rule>>,
    timezone: Option<crate::zones::Tz>,
    started: Option<chrono::NaiveDateTime>,
    text_input: Option<(String, String, String)>,
    /// The compiled `hop_java` expression and its fields.
    java: Option<std::sync::Arc<JavaCall>>,
    /// [`Func::data_type`] of the resolved arguments, so that it isn't
    /// worked out again for every row.
    ty: Option<DataType>,
}

const LEADING_ZEROS: &str = "^([+-]?)0+([0-9])";

/// Whether [`LEADING_ZEROS`] matches `text`.
fn leading_zeros(text: &str) -> bool {
    let t = text.as_bytes();
    let t = match t {
        [b'+' | b'-', rest @ ..] => rest,
        _ => t,
    };
    matches!(t, [b'0', d, ..] if d.is_ascii_digit())
}

impl Expr {
    /// [`Func::keeps`] for an expression: the column itself, or calls that
    /// leave its text as it is.
    pub(crate) fn keeps(&self, col: usize, text: &str) -> bool {
        match self {
            Expr::Idx(i, ..) => *i == col,
            Expr::Call(f, args) => f.keeps(args, col, text),
            _ => false,
        }
    }
}

impl Func {
    /// Looks up `name` and checks the number of arguments.
    pub fn new(name: &str, args: &[Expr]) -> Result<Func, String> {
        let lower = name.to_ascii_lowercase();
        let Some(&(canon, _, f, min, max)) = FUNCS
            .iter()
            .find(|(n, alt, ..)| *n == lower || alt.contains(&lower.as_str()))
        else {
            let hint = crate::suggest::closest(&lower, names())
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "unknown function `{name}` ({hint}functions: {})",
                names().collect::<Vec<_>>().join(", ")
            ));
        };
        if args.len() < min || args.len() > max {
            let want = if min == max {
                format!("{min}")
            } else if max >= 64 {
                format!("{min} or more")
            } else {
                format!("{min} to {max}")
            };
            return Err(format!(
                "{canon}() takes {want} arguments, not {}{}",
                args.len(),
                usage(f)
                    .map(|u| format!(" (for example {u})"))
                    .unwrap_or_default()
            ));
        }
        let lit = |i: usize, what: &str| -> Result<String, String> {
            match args.get(i) {
                Some(Expr::Lit(Value::Text(s))) => Ok(s.clone()),
                _ => Err(format!("{canon}(): the {what} must be text in quotes")),
            }
        };
        let mut func = Func {
            f,
            name: canon,
            re: None,
            pattern: None,
            ranges: None,
            timezone: None,
            started: (f == F::RunStarted).then(|| chrono::Local::now().naive_local()),
            text_input: None,
            java: None,
            ty: None,
        };
        match f {
            F::ZonedTime => {
                if let Some(Expr::Lit(Value::Text(zone))) = args.first() {
                    func.timezone = zone.parse().ok();
                }
            }
            F::HopTextInputString => {
                let marker = lit(1, "NULL marker")?;
                let default = lit(2, "default value")?;
                let trim = lit(3, "trim mode")?;
                if !hop_text_file::supported_marker(&marker) {
                    return Err(
                        "TextFileInput NULL marker has unsupported Unicode case behavior".into(),
                    );
                }
                if !matches!(trim.as_str(), "none" | "left" | "right" | "both") {
                    return Err("TextFileInput has an invalid trim setting".into());
                }
                func.text_input = Some((marker, default, trim));
            }
            F::HopJava => {
                let code = lit(0, "expression")?;
                let fields = (1..args.len())
                    .step_by(2)
                    .map(|i| {
                        let spec = lit(i, "field")?;
                        let (name, ty) = spec
                            .rsplit_once(':')
                            .ok_or("hop_java(): a field is written `name:Type`")?;
                        Ok((name.to_string(), ty.to_string()))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if args.len() != 1 + 2 * fields.len() {
                    return Err("hop_java(): each field needs a value".into());
                }
                let program =
                    java::Program::new(&code, &fields).map_err(|e| format!("hop_java(): {e}"))?;
                func.java = Some(std::sync::Arc::new((program, fields)));
            }
            F::HopNumberRange => func.ranges = Some(hop_number_range::compile(args)?),
            F::RegexReplace | F::RegexMatch | F::RegexExtract => {
                let p = lit(1, "pattern")?;
                let re =
                    Regex::new(&p).map_err(|e| format!("{canon}(): bad pattern `{p}`: {e}"))?;
                // A replacement written in the expression is checked now,
                // not on the first row that matches.
                if f == F::RegexReplace
                    && let Some(Expr::Lit(Value::Text(to))) = args.get(2)
                    && !matches!(args.get(3), Some(Expr::Lit(Value::Bool(true))))
                {
                    text::group_references(&re, to).map_err(|e| format!("{canon}(): {e}"))?;
                }
                func.re = Some(re);
            }
            F::FormatDate => func.pattern = Some(date_pattern(&lit(1, "date pattern")?)?),
            // `java` is not a date pattern: it asks for Java's own text.
            F::HopToString => {
                let mask = lit(1, "date pattern")?;
                func.pattern = Some(if mask == "java" {
                    Vec::new()
                } else {
                    date_pattern(&mask)?
                })
            }
            F::ToDate | F::ToTimestamp | F::ToTimestampHop if args.len() == 2 => {
                func.pattern = Some(date_pattern(&lit(1, "date pattern")?)?)
            }
            F::HopToDate | F::HopToDatetime => {
                func.pattern = Some(any_width(date_pattern(&lit(1, "date pattern")?)?))
            }
            _ => {}
        }
        Ok(func)
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Checks resolved arguments (nothing to check yet beyond parsing).
    pub fn check(&self, _args: &[Expr]) -> Result<(), String> {
        Ok(())
    }

    /// Notes the result type once the arguments are resolved.
    pub(crate) fn set_type(&mut self, args: &[Expr]) {
        self.ty = None;
        self.ty = Some(self.data_type(args));
    }

    /// The result type: noted at resolve time, or worked out.
    pub fn result_type(&self, args: &[Expr]) -> DataType {
        self.ty.unwrap_or_else(|| self.data_type(args))
    }

    pub fn data_type(&self, args: &[Expr]) -> DataType {
        let a = || args[0].data_type();
        match self.f {
            F::HopJs => Func::js_type(args),
            F::Coalesce => unify(&args.iter().collect::<Vec<_>>()),
            F::If => unify(&[&args[1], &args[2]]),
            F::IfError => unify(&[&args[0], &args[1]]),
            F::NullIf | F::HopEmptyToNull => a(),
            F::HopJsCharAt
            | F::HopJsSubstring
            | F::HopJsSlice
            | F::HopJsReplace
            | F::HopTextInputString
            | F::Trim
            | F::Ltrim
            | F::Rtrim
            | F::Upper
            | F::Lower
            | F::InitCap
            | F::HopInitCap
            | F::Left
            | F::Right
            | F::Substr
            | F::HopStringCut
            | F::JsSubstring
            | F::JsCharAt
            | F::JsReplace
            | F::HopEscapeXml10
            | F::HopXmlCdata
            | F::Replace
            | F::RegexReplace
            | F::RegexExtract
            | F::PadLeft
            | F::PadRight
            | F::HopPadLeft
            | F::HopPadRight
            | F::HopFixed
            | F::Concat
            | F::HopNumberRange
            | F::Md5
            | F::Sha1
            | F::Sha256
            | F::Sha384
            | F::Sha512
            | F::CsvLine
            | F::JsonValue
            | F::OnlyDigits
            | F::RemoveDigits
            | F::Base64Encode
            | F::Base64Decode
            | F::SplitPart
            | F::NormalizeWidth
            | F::FormatDate
            | F::ToText
            | F::HopNumberFormat
            | F::HopStringMask => DataType::String,
            F::HopJsIncludes
            | F::HopJsStartsWith
            | F::HopJsEndsWith
            | F::RegexMatch
            | F::JsIncludes
            | F::JsStartsWith
            | F::JsEndsWith
            | F::ToBoolean
            | F::HopCompare => DataType::Boolean,
            F::HopToBoolean => DataType::Boolean,
            F::ToFloat => DataType::Float,
            F::HopJsLength
            | F::HopJsIndexOf
            | F::HopJsLastIndexOf
            | F::Length
            | F::JsLength
            | F::JsIndexOf
            | F::Crc32
            | F::Adler32
            | F::Year
            | F::Month
            | F::Day
            | F::Quarter
            | F::DayOfWeek
            | F::DayOfYear
            | F::WeekOfYear
            | F::HopWeekOfYear
            | F::IsoWeekYear
            | F::DateToJdeJulian
            | F::Hour
            | F::Minute
            | F::Second
            | F::DaysBetween
            | F::HopDateDiff
            | F::WorkdaysBetween
            | F::HopWorkingDiff
            | F::HopToInteger
            | F::ToInteger => DataType::Integer,
            F::HopToString => DataType::String,
            F::HopJava => match self.java.as_ref().map(|j| j.0.result_type()) {
                Some("Integer") => DataType::Integer,
                Some("Number") => DataType::Float,
                Some("Boolean") => DataType::Boolean,
                _ => DataType::String,
            },
            // Hop divides two Integers into an Integer.
            F::HopDivide => match (numeric(a()), numeric(args[1].data_type())) {
                (DataType::Integer, DataType::Integer) => DataType::Integer,
                (DataType::Float, _) | (_, DataType::Float) => DataType::Float,
                _ => DataType::Decimal {
                    precision: 38,
                    scale: crate::expr::DIV_SCALE as u8,
                },
            },
            F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown | F::HopRound => {
                match numeric(a()) {
                    DataType::Decimal { .. } => DataType::Decimal {
                        precision: 38,
                        scale: match args.get(1) {
                            Some(Expr::Lit(Value::Int(n))) => (*n).clamp(0, 28) as u8,
                            None => 0,
                            _ => crate::expr::DIV_SCALE as u8,
                        },
                    },
                    t => t,
                }
            }
            F::Floor | F::Ceil => match numeric(a()) {
                DataType::Decimal { .. } => DataType::Decimal {
                    precision: 38,
                    scale: 0,
                },
                t => t,
            },
            F::Abs => numeric(a()),
            F::Power => match (numeric(a()), exact_exponent(args)) {
                (DataType::Integer, Some(_)) => DataType::Integer,
                (DataType::Decimal { scale, .. }, Some(n)) => DataType::Decimal {
                    precision: 38,
                    scale: (u32::from(scale) * n).min(28) as u8,
                },
                _ => DataType::Float,
            },
            F::Today | F::MakeDate => DataType::Date,
            F::Now | F::ZonedTime | F::RunStarted => DataType::Timestamp,
            F::Random => DataType::Float,
            F::RandomInt => DataType::Integer,
            F::RandomText | F::Uuid | F::Fake | F::VectorText | F::HexBytes => DataType::String,
            F::Mod => {
                let (x, y) = (numeric(a()), numeric(args[1].data_type()));
                if x == y { x } else { numeric(DataType::String) }
            }
            F::AddDays | F::AddMonths | F::FirstDay | F::LastDay => match a() {
                DataType::Timestamp => DataType::Timestamp,
                _ => DataType::Date,
            },
            F::AddHours
            | F::AddMinutes
            | F::AddSeconds
            | F::ToTimestamp
            | F::ToTimestampHop
            | F::HopToDatetime => DataType::Timestamp,
            F::ToDate | F::HopToDate | F::JdeJulianToDate => DataType::Date,
            F::ToNumber => match a() {
                t @ (DataType::Decimal { .. } | DataType::Integer | DataType::Float) => t,
                _ => numeric(DataType::String),
            },
        }
    }

    /// Whether the call certainly gives back `text`, the value of column
    /// `col`, when `args` hand it through: nothing to replace, no match.
    /// Such a value need not be copied or built again. `false` means only
    /// that the call has to be run to know.
    fn keeps(&self, args: &[Expr], col: usize, text: &str) -> bool {
        let word = |e: &Expr| matches!(e, Expr::Lit(Value::Text(_)));
        match (self.f, args) {
            (F::HopEmptyToNull, [inner]) => !text.is_empty() && inner.keeps(col, text),
            (F::Replace, [inner, Expr::Lit(Value::Text(from)), to]) => {
                word(to)
                    && (from.is_empty() || !text.contains(from.as_str()))
                    && inner.keeps(col, text)
            }
            (F::RegexReplace, [inner, pattern, to]) => {
                word(pattern)
                    && word(to)
                    && inner.keeps(col, text)
                    && match pattern {
                        // Leading zeros, as the Hop importer writes the
                        // pattern: looked for without the regex engine.
                        Expr::Lit(Value::Text(p)) if p == LEADING_ZEROS => !leading_zeros(text),
                        _ => self.re.as_ref().is_some_and(|re| !re.is_match(text)),
                    }
            }
            _ => false,
        }
    }

    /// Calls the function on a row. The result has [`Func::data_type`].
    pub fn call(&self, args: &[Expr], row: &[Value]) -> Result<Value, String> {
        let v = self.raw(args, row)?;
        // JavaScript's values keep their own type: `+` may give text or a
        // number from one row to the next.
        if self.f == F::HopJs {
            return Ok(v);
        }
        Ok(conform_into(v, self.result_type(args)))
    }

    fn raw(&self, args: &[Expr], row: &[Value]) -> Result<Value, String> {
        let c = Call { f: self, args, row };
        match self.f {
            F::HopJsLength
            | F::HopJsCharAt
            | F::HopJsSubstring
            | F::HopJsSlice
            | F::HopJsReplace
            | F::HopJsIndexOf
            | F::HopJsLastIndexOf
            | F::HopJsIncludes
            | F::HopJsStartsWith
            | F::HopJsEndsWith
            | F::Trim
            | F::Ltrim
            | F::Rtrim
            | F::Upper
            | F::Lower
            | F::InitCap
            | F::HopInitCap
            | F::Length
            | F::Left
            | F::Right
            | F::Substr
            | F::JsLength
            | F::JsSubstring
            | F::JsCharAt
            | F::JsIndexOf
            | F::JsIncludes
            | F::JsStartsWith
            | F::JsEndsWith
            | F::JsReplace
            | F::HopStringCut
            | F::HopEscapeXml10
            | F::HopXmlCdata => self.eval_strings(&c),
            F::HopJs => self.eval_js(&c),
            F::Coalesce
            | F::HopEmptyToNull
            | F::HopTextInputString
            | F::NullIf
            | F::If
            | F::IfError
            | F::HopNumberFormat
            | F::HopStringMask
            | F::ToText
            | F::ToNumber
            | F::ToBoolean
            | F::ToFloat
            | F::HopToBoolean
            | F::ToInteger
            | F::HopDivide
            | F::HopToInteger => self.eval_convert(&c),
            F::Replace
            | F::RegexReplace
            | F::RegexMatch
            | F::RegexExtract
            | F::PadLeft
            | F::PadRight
            | F::HopPadLeft
            | F::HopPadRight
            | F::HopFixed
            | F::HopNumberRange
            | F::Concat
            | F::CsvLine
            | F::JsonValue
            | F::OnlyDigits
            | F::RemoveDigits
            | F::SplitPart
            | F::HopJava
            | F::NormalizeWidth => self.eval_patterns(&c),
            F::Md5
            | F::Sha1
            | F::Sha256
            | F::Sha384
            | F::Sha512
            | F::Crc32
            | F::Adler32
            | F::Base64Encode
            | F::Base64Decode
            | F::VectorText
            | F::HexBytes => self.eval_encoding(&c),
            F::Round
            | F::HopRound
            | F::RoundHalfEven
            | F::RoundUp
            | F::RoundDown
            | F::Floor
            | F::Ceil
            | F::Abs
            | F::Power
            | F::Random
            | F::RandomInt
            | F::RandomText
            | F::Uuid
            | F::Fake
            | F::Mod
            | F::HopCompare => self.eval_numbers(&c),
            F::Today
            | F::Now
            | F::ZonedTime
            | F::RunStarted
            | F::MakeDate
            | F::Year
            | F::Month
            | F::Day
            | F::Quarter
            | F::DayOfWeek
            | F::DayOfYear
            | F::WeekOfYear
            | F::HopWeekOfYear
            | F::IsoWeekYear
            | F::DateToJdeJulian
            | F::JdeJulianToDate
            | F::Hour
            | F::Minute
            | F::Second
            | F::AddDays
            | F::AddMonths
            | F::AddHours
            | F::AddMinutes
            | F::AddSeconds
            | F::HopDateDiff
            | F::DaysBetween
            | F::WorkdaysBetween
            | F::HopWorkingDiff
            | F::HopToString
            | F::FirstDay
            | F::LastDay
            | F::ToDate
            | F::ToTimestamp
            | F::ToTimestampHop
            | F::HopToDate
            | F::HopToDatetime
            | F::FormatDate => self.eval_calendar(&c),
        }
    }

    fn re(&self) -> &Regex {
        self.re.as_ref().expect("compiled in Func::new")
    }
}

fn usage(f: F) -> Option<&'static str> {
    Some(match f {
        F::Coalesce => "coalesce(備考, '')",
        F::NullIf => "null_if(区分, '-')",
        F::If => "if(金額 < 0, '返品', '売上')",
        F::IfError => "if_error(売上 / 数量, 0)",
        F::Left => "left(コード, 3)",
        F::Right => "right(コード, 3)",
        F::Substr => "substr(コード, 2, 3)",
        F::Replace => "replace(電話, '-', '')",
        F::RegexReplace => "regex_replace(電話, '[^0-9]', '')",
        F::RegexMatch => "regex_match(コード, '^[A-Z]{2}[0-9]+$')",
        F::RegexExtract => "regex_extract(住所, '(東京都|大阪府)')",
        F::PadLeft => "pad_left(コード, 6, '0')",
        F::PadRight => "pad_right(名前, 10)",
        F::SplitPart => "split_part(氏名, ' ', 1)",
        F::JsonValue => "json_value(応答, '$.data.items[0].name')",
        F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown | F::HopRound => {
            "round(金額 * 1.1, 0)"
        }
        F::Mod => "mod(番号, 2)",
        F::Power => "power(金額, 2)",
        F::MakeDate => "make_date(年, 月, 1)",
        F::AddDays => "add_days(売上日, 30)",
        F::AddMonths => "add_months(売上日, -1)",
        F::DaysBetween => "days_between(受注日, 出荷日)",
        F::WorkdaysBetween => "workdays_between(受注日, 出荷日)",
        F::FormatDate => "format_date(売上日, 'yyyyMM')",
        _ => return None,
    })
}

fn round(n: Num, places: i64, strategy: RoundingStrategy) -> Result<Value, String> {
    // To tens, hundreds and so on: from the exact remainder, as dividing
    // first could round twice (formal/rounding/Rounding.lean).
    let to_multiple = |d: Decimal, p: u32| -> Option<Decimal> {
        let f = Decimal::try_from_i128_with_scale(10i128.checked_pow(p)?, 0).ok()?;
        let rest = d.checked_rem(f)?;
        let toward_zero = d.checked_sub(rest)?;
        let (over, half) = (rest.abs(), f.checked_div(Decimal::TWO)?);
        let away = match strategy {
            RoundingStrategy::ToZero => false,
            RoundingStrategy::AwayFromZero => !rest.is_zero(),
            RoundingStrategy::MidpointAwayFromZero => over >= half,
            RoundingStrategy::MidpointTowardZero => over > half,
            RoundingStrategy::MidpointNearestEven => {
                over > half
                    || (over == half
                        && !toward_zero
                            .checked_div(f)?
                            .checked_rem(Decimal::TWO)?
                            .is_zero())
            }
            _ => return None,
        };
        match away {
            false => Some(toward_zero),
            true if d.is_sign_negative() => toward_zero.checked_sub(f),
            true => toward_zero.checked_add(f),
        }
    };
    let shift = |d: Decimal, p: i64| -> Option<Decimal> {
        if p >= 0 {
            return Some(d.round_dp_with_strategy(p.min(28) as u32, strategy));
        }
        let mut r = to_multiple(d, u32::try_from(p.unsigned_abs()).ok()?)?;
        r.rescale(0);
        Some(r)
    };
    Ok(match n {
        Num::Int(i) if places >= 0 => Value::Int(i),
        Num::Int(i) => {
            let d = shift(Decimal::from(i), places).ok_or("round(): too many places")?;
            Value::Int(
                d.normalize()
                    .to_string()
                    .parse()
                    .map_err(|_| "round(): out of range")?,
            )
        }
        Num::Float(f) if f.is_nan() => Value::Float(f),
        Num::Float(f) => {
            let d = float_dec(f).ok_or("round(): the number is out of range")?;
            let r = shift(d, places).ok_or("round(): too many places")?;
            Value::Float(r.to_string().parse().unwrap_or(f))
        }
        Num::Wide(w) => wide_value(w.round(places, strategy))?,
        Num::Dec(d) => dec_value(eval_numbers::unsigned_zero(
            shift(d, places).ok_or("round(): too many places")?,
        )),
    })
}

/// The result of rounding a number of more than 28 digits.
fn wide_value(w: Result<crate::wide::Wide, crate::wide::Error>) -> Result<Value, String> {
    w.map(|w| Value::Decimal(w.to_string()))
        .map_err(|_| crate::expr::TOO_MANY_DIGITS.into())
}

/// The exponent of `power(x, n)` when it is a whole number from 0 to 64
/// written in the expression, so the result can be computed exactly.
fn exact_exponent(args: &[Expr]) -> Option<u32> {
    match args.get(1) {
        Some(Expr::Lit(Value::Int(n))) if (0..=64).contains(n) => Some(*n as u32),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../tests/unit/funcs_tests.rs"]
mod tests;

/// Java's parser reads `2026/1/5` with `yyyy/MM/dd`: a two-letter field
/// followed by text, or ending the pattern, takes one or two digits.
fn any_width(mut p: Vec<Pat>) -> Vec<Pat> {
    for i in 0..p.len() {
        if !matches!(p.get(i + 1), None | Some(Pat::Lit(_))) {
            continue;
        }
        p[i] = match p[i].clone() {
            Pat::Month(_) => Pat::Month(false),
            Pat::Day(_) => Pat::Day(false),
            Pat::Hour(_) => Pat::Hour(false),
            Pat::Minute(_) => Pat::Minute(false),
            Pat::Second(_) => Pat::Second(false),
            other => other,
        };
    }
    p
}
