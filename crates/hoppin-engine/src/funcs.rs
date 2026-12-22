//! Functions for expressions ([`crate::expr`]): text, numbers, dates,
//! NULL handling and conversions.

mod hop_js_string;
mod hop_number_range;
mod hop_text_file;

use hoppin_core::data::{DataType, Value};
use hoppin_core::date::{Date, Timestamp, parse_date, parse_timestamp};
use regex::Regex;
use rust_decimal::{Decimal, RoundingStrategy};

use crate::expr::{Expr, Num, conform_into, dec_value, num, numeric, truth, unify};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum F {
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
    Coalesce,
    HopEmptyToNull,
    HopTextInputString,
    NullIf,
    If,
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
    HopNumberFormat,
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
    ZonedTime,
    Random,
    VectorText,
    HexBytes,
    RandomInt,
    RandomText,
    Uuid,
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
    ("hop_empty_to_null", &[], F::HopEmptyToNull, 1, 1),
    ("hop_text_input_string", &[], F::HopTextInputString, 4, 4),
    ("null_if", &["nullif"], F::NullIf, 2, 2),
    ("if", &["iif"], F::If, 3, 3),
    ("trim", &[], F::Trim, 1, 1),
    ("ltrim", &["trim_left"], F::Ltrim, 1, 1),
    ("rtrim", &["trim_right"], F::Rtrim, 1, 1),
    ("upper", &["ucase"], F::Upper, 1, 1),
    ("lower", &["lcase"], F::Lower, 1, 1),
    ("initcap", &["init_cap", "proper"], F::InitCap, 1, 1),
    ("length", &["len", "char_length"], F::Length, 1, 1),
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
    ("hop_number_format", &[], F::HopNumberFormat, 4, 4),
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
    ("zoned_time", &[], F::ZonedTime, 1, 2),
    ("random", &["rand"], F::Random, 0, 0),
    ("vector_text", &[], F::VectorText, 1, 1),
    ("hex_bytes", &[], F::HexBytes, 1, 1),
    ("random_int", &[], F::RandomInt, 0, 0),
    ("random_text", &[], F::RandomText, 0, 0),
    ("uuid", &["uuid4"], F::Uuid, 0, 0),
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
    ("format_date", &["date_format"], F::FormatDate, 2, 2),
    ("to_text", &["to_string", "text", "string"], F::ToText, 1, 2),
    ("to_number", &["to_decimal", "number"], F::ToNumber, 1, 1),
    ("to_integer", &["to_int", "integer"], F::ToInteger, 1, 1),
    ("to_boolean", &["to_bool"], F::ToBoolean, 1, 1),
    ("to_float", &[], F::ToFloat, 1, 1),
];

/// Names of all functions (for documentation and hints).
pub fn names() -> impl Iterator<Item = &'static str> {
    FUNCS.iter().map(|f| f.0)
}

/// A function in an expression, with its regular expression or date
/// pattern prepared.
#[derive(Debug, Clone)]
pub struct Func {
    f: F,
    name: &'static str,
    re: Option<Regex>,
    pattern: Option<Vec<Pat>>,
    ranges: Option<Vec<hop_number_range::Rule>>,
    timezone: Option<chrono_tz::Tz>,
    text_input: Option<(String, String, String)>,
    /// [`Func::data_type`] of the resolved arguments, so that it isn't
    /// worked out again for every row.
    ty: Option<DataType>,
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
            text_input: None,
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
            F::HopNumberRange => func.ranges = Some(hop_number_range::compile(args)?),
            F::RegexReplace | F::RegexMatch | F::RegexExtract => {
                let p = lit(1, "pattern")?;
                func.re =
                    Some(Regex::new(&p).map_err(|e| format!("{canon}(): bad pattern `{p}`: {e}"))?);
            }
            F::FormatDate => func.pattern = Some(date_pattern(&lit(1, "date pattern")?)?),
            F::ToDate | F::ToTimestamp | F::ToTimestampHop if args.len() == 2 => {
                func.pattern = Some(date_pattern(&lit(1, "date pattern")?)?)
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
            F::Coalesce => unify(&args.iter().collect::<Vec<_>>()),
            F::If => unify(&[&args[1], &args[2]]),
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
            | F::HopNumberFormat => DataType::String,
            F::HopJsIncludes
            | F::HopJsStartsWith
            | F::HopJsEndsWith
            | F::RegexMatch
            | F::JsIncludes
            | F::JsStartsWith
            | F::JsEndsWith
            | F::ToBoolean => DataType::Boolean,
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
            | F::ToInteger => DataType::Integer,
            F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown => match numeric(a()) {
                DataType::Decimal { .. } => DataType::Decimal {
                    precision: 38,
                    scale: match args.get(1) {
                        Some(Expr::Lit(Value::Int(n))) => (*n).clamp(0, 28) as u8,
                        None => 0,
                        _ => crate::expr::DIV_SCALE as u8,
                    },
                },
                t => t,
            },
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
            F::Now | F::ZonedTime => DataType::Timestamp,
            F::Random => DataType::Float,
            F::RandomInt => DataType::Integer,
            F::RandomText | F::Uuid | F::VectorText | F::HexBytes => DataType::String,
            F::Mod => {
                let (x, y) = (numeric(a()), numeric(args[1].data_type()));
                if x == y { x } else { numeric(DataType::String) }
            }
            F::AddDays | F::AddMonths | F::FirstDay | F::LastDay => match a() {
                DataType::Timestamp => DataType::Timestamp,
                _ => DataType::Date,
            },
            F::AddHours | F::AddMinutes | F::AddSeconds | F::ToTimestamp | F::ToTimestampHop => {
                DataType::Timestamp
            }
            F::ToDate | F::JdeJulianToDate => DataType::Date,
            F::ToNumber => match a() {
                t @ (DataType::Decimal { .. } | DataType::Integer | DataType::Float) => t,
                _ => numeric(DataType::String),
            },
        }
    }

    /// Calls the function on a row. The result has [`Func::data_type`].
    pub fn call(&self, args: &[Expr], row: &[Value]) -> Result<Value, String> {
        let v = self.raw(args, row)?;
        Ok(conform_into(v, self.result_type(args)))
    }

    fn raw(&self, args: &[Expr], row: &[Value]) -> Result<Value, String> {
        let arg = |i: usize| args[i].value(row).map(|v| v.into_owned());
        // Text of argument `i`; `None` for NULL.
        let text = |i: usize| -> Result<Option<String>, String> {
            let v = args[i].value(row)?;
            Ok((!v.is_null()).then(|| v.to_string()))
        };
        let js_source = || -> Result<String, String> {
            match arg(0)? {
                Value::Text(value) => Ok(value),
                _ => Err("JavaScript string method requires a text value".into()),
            }
        };
        let int = |i: usize| -> Result<Option<i64>, String> {
            let v = args[i].value(row)?;
            match num(&args[i], &v)? {
                None => Ok(None),
                Some(Num::Int(n)) => Ok(Some(n)),
                Some(n) => match n.dec() {
                    Some(d) if d.fract().is_zero() => Ok(d.to_string().parse().ok()),
                    _ => Err(format!(
                        "{}(): {} is `{v}`, not a whole number",
                        self.name,
                        args[i].describe()
                    )),
                },
            }
        };
        let s = |f: &dyn Fn(String) -> String| -> Result<Value, String> {
            Ok(match text(0)? {
                Some(t) => Value::Text(f(t)),
                None => Value::Null,
            })
        };
        let date = |i: usize| -> Result<Option<Timestamp>, String> {
            let v = args[i].value(row)?;
            to_ts(&v).map_err(|_| {
                format!(
                    "{}(): {} is `{v}`, not a date",
                    self.name,
                    args[i].describe()
                )
            })
        };
        let part = |f: &dyn Fn(Timestamp) -> i64| -> Result<Value, String> {
            Ok(date(0)?.map(|t| Value::Int(f(t))).unwrap_or(Value::Null))
        };
        let keep = |orig: &Value, t: Timestamp| -> Value {
            match orig {
                Value::Timestamp(_) => Value::Timestamp(t),
                Value::Text(s) if parse_date(s).is_none() => Value::Timestamp(t),
                _ => Value::Date(t.date),
            }
        };
        Ok(match self.f {
            F::HopJsLength
            | F::HopJsCharAt
            | F::HopJsSubstring
            | F::HopJsSlice
            | F::HopJsReplace
            | F::HopJsIndexOf
            | F::HopJsLastIndexOf
            | F::HopJsIncludes
            | F::HopJsStartsWith
            | F::HopJsEndsWith => {
                let values = args
                    .iter()
                    .map(|a| a.value(row).map(|v| v.into_owned()))
                    .collect::<Result<Vec<_>, _>>()?;
                hop_js_string::eval(self.name, &values)?
            }
            F::Coalesce => {
                for a in args {
                    let v = a.value(row)?;
                    if !v.is_null() {
                        return Ok(v.into_owned());
                    }
                }
                Value::Null
            }
            F::HopEmptyToNull => match arg(0)? {
                Value::Text(s) if s.is_empty() => Value::Null,
                value => value,
            },
            F::HopTextInputString => {
                let (marker, default, trim) = self
                    .text_input
                    .as_ref()
                    .expect("prepared TextFileInput settings");
                hop_text_file::convert(arg(0)?, marker, default, trim)?
            }
            F::NullIf => {
                let v = arg(0)?;
                let same = crate::expr::Expr::Compare(
                    Box::new(args[0].clone()),
                    crate::expr::Op::Eq,
                    Box::new(args[1].clone()),
                )
                .eval(row)?;
                if same { Value::Null } else { v }
            }
            F::If => {
                if truth(&args[0], &arg(0)?)? {
                    arg(1)?
                } else {
                    arg(2)?
                }
            }
            F::Trim => s(&|t| t.trim().to_string())?,
            F::Ltrim => s(&|t| t.trim_start().to_string())?,
            F::Rtrim => s(&|t| t.trim_end().to_string())?,
            F::Upper => s(&|t| t.to_uppercase())?,
            F::Lower => s(&|t| t.to_lowercase())?,
            F::InitCap => s(&initcap)?,
            F::Length => match text(0)? {
                Some(t) => Value::Int(t.chars().count() as i64),
                None => Value::Null,
            },
            F::Left | F::Right => {
                let (Some(t), Some(n)) = (text(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let n = n.max(0) as usize;
                let len = t.chars().count();
                Value::Text(if self.f == F::Left {
                    t.chars().take(n).collect()
                } else {
                    t.chars().skip(len.saturating_sub(n)).collect()
                })
            }
            F::Substr => {
                let (Some(t), Some(start)) = (text(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let skip = (start.max(1) - 1) as usize;
                let it = t.chars().skip(skip);
                Value::Text(match args.get(2) {
                    Some(_) => match int(2)? {
                        Some(n) => it.take(n.max(0) as usize).collect(),
                        None => return Ok(Value::Null),
                    },
                    None => it.collect(),
                })
            }
            F::JsLength => Value::Int(js_source()?.encode_utf16().count() as i64),
            F::JsSubstring | F::JsCharAt | F::JsIndexOf => {
                let source = js_source()?;
                let units: Vec<u16> = source.encode_utf16().collect();
                let clamp = |n: i64| n.max(0).min(units.len() as i64) as usize;
                match self.f {
                    F::JsSubstring => {
                        let start = clamp(int(1)?.unwrap_or(0));
                        let end = if args.len() == 3 {
                            clamp(int(2)?.unwrap_or(0))
                        } else {
                            units.len()
                        };
                        let (start, end) = (start.min(end), start.max(end));
                        Value::Text(String::from_utf16(&units[start..end]).map_err(
                            |_| "JavaScript substring produced an unpaired UTF-16 surrogate",
                        )?)
                    }
                    F::JsCharAt => {
                        let index = if args.len() == 2 {
                            int(1)?.unwrap_or(0)
                        } else {
                            0
                        };
                        if index < 0 || index as usize >= units.len() {
                            Value::Text(String::new())
                        } else {
                            Value::Text(String::from_utf16(&units[index as usize..index as usize + 1]).map_err(|_| "JavaScript charAt produced an unpaired UTF-16 surrogate")?)
                        }
                    }
                    _ => {
                        let search = text(1)?.unwrap_or_else(|| "null".into());
                        let needle: Vec<u16> = search.encode_utf16().collect();
                        let start = if args.len() == 3 {
                            clamp(int(2)?.unwrap_or(0))
                        } else {
                            0
                        };
                        let pos = if needle.is_empty() {
                            Some(start)
                        } else {
                            units[start..]
                                .windows(needle.len())
                                .position(|w| w == needle)
                                .map(|p| p + start)
                        };
                        Value::Int(pos.map_or(-1, |p| p as i64))
                    }
                }
            }
            F::JsIncludes | F::JsStartsWith | F::JsEndsWith => {
                let source = js_source()?;
                let search = text(1)?.unwrap_or_else(|| "null".into());
                Value::Bool(match self.f {
                    F::JsIncludes => source.contains(&search),
                    F::JsStartsWith => source.starts_with(&search),
                    _ => source.ends_with(&search),
                })
            }
            F::JsReplace => {
                let source = js_source()?;
                let search = text(1)?.unwrap_or_else(|| "null".into());
                let replacement = text(2)?.unwrap_or_else(|| "null".into());
                Value::Text(js_replace_first(&source, &search, &replacement))
            }
            F::HopStringCut => {
                let (Some(t), Some(from), Some(to)) = (text(0)?, int(1)?, int(2)?) else {
                    return Ok(Value::Null);
                };
                hop_string_cut(&t, from, to)?
            }
            F::HopEscapeXml10 => s(&|t| hop_escape_xml10(&t))?,
            F::HopXmlCdata => s(&|t| {
                if t.is_empty() {
                    t
                } else {
                    format!("<![CDATA[{t}]]>")
                }
            })?,
            F::Replace => {
                let (Some(t), Some(from)) = (text(0)?, text(1)?) else {
                    return Ok(Value::Null);
                };
                let to = text(2)?.unwrap_or_default();
                if from.is_empty() {
                    Value::Text(t)
                } else {
                    Value::Text(t.replace(&from, &to))
                }
            }
            F::RegexReplace => {
                let Some(t) = text(0)? else {
                    return Ok(Value::Null);
                };
                let to = text(2)?.unwrap_or_default();
                // A 4th argument `true` takes the replacement as written
                // (`$1` is not a group).
                let literal = match args.get(3) {
                    Some(a) => crate::expr::truth(a, &*a.value(row)?)?,
                    None => false,
                };
                Value::Text(replace_all(self.re(), &t, &to, literal))
            }
            F::RegexMatch => match text(0)? {
                Some(t) => Value::Bool(self.re().is_match(&t)),
                None => Value::Null,
            },
            F::RegexExtract => {
                let Some(t) = text(0)? else {
                    return Ok(Value::Null);
                };
                let re = self.re();
                let group = match args.get(2) {
                    Some(_) => int(2)?.unwrap_or(0).max(0) as usize,
                    None if re.captures_len() > 1 => 1,
                    None => 0,
                };
                re.captures(&t)
                    .and_then(|c| c.get(group))
                    .map(|m| Value::Text(m.as_str().to_string()))
                    .unwrap_or(Value::Null)
            }
            F::PadLeft | F::PadRight => {
                let (Some(t), Some(n)) = (text(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let fill = match args.get(2) {
                    Some(_) => text(2)?.unwrap_or_default(),
                    None => " ".into(),
                };
                let Some(c) = fill.chars().next() else {
                    return Ok(Value::Text(t));
                };
                let len = t.chars().count();
                let pad: String =
                    std::iter::repeat_n(c, (n.max(0) as usize).saturating_sub(len)).collect();
                Value::Text(if self.f == F::PadLeft {
                    pad + &t
                } else {
                    t + &pad
                })
            }
            F::HopPadLeft | F::HopPadRight => {
                let (Some(value), Some(size)) = (text(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let filler = text(2)?.unwrap_or_default();
                if value.is_empty() || filler.is_empty() || size <= 0 {
                    return Ok(Value::Text(value));
                }
                let original: Vec<u16> = value.encode_utf16().collect();
                let size = usize::try_from(size).map_err(|_| "Hop padding length is too large")?;
                if original.len() >= size {
                    return Ok(Value::Text(value));
                }
                if size > 1_000_000 {
                    return Err("Hop padding length exceeds 1000000 UTF-16 units".into());
                }
                let needed = size - original.len();
                let mut padding: Vec<u16> = filler.encode_utf16().collect();
                while padding.len() < needed {
                    padding.extend_from_within(..);
                }
                let units = if self.f == F::HopPadLeft {
                    let mut units = padding[padding.len() - needed..].to_vec();
                    units.extend(original);
                    units
                } else {
                    let mut units = original;
                    units.extend_from_slice(&padding[..needed]);
                    units
                };
                Value::Text(
                    String::from_utf16(&units)
                        .map_err(|_| "Hop padding would split a UTF-16 surrogate pair")?,
                )
            }
            F::HopNumberRange => hop_number_range::evaluate(
                &arg(0)?,
                arg(1)?,
                self.ranges.as_deref().expect("compiled rules"),
            )?,
            F::Concat => {
                let mut out = String::new();
                for i in 0..args.len() {
                    out.push_str(&text(i)?.unwrap_or_default());
                }
                Value::Text(out)
            }
            F::Md5 | F::Sha1 | F::Sha256 | F::Sha384 | F::Sha512 | F::Crc32 | F::Adler32 => {
                // The values one after another (NULL as nothing), as UTF-8;
                // NULL when every value is NULL (as Hop).
                let mut all = String::new();
                let mut any = false;
                for i in 0..args.len() {
                    if let Some(t) = text(i)? {
                        all.push_str(&t);
                        any = true;
                    }
                }
                if !any {
                    return Ok(Value::Null);
                }
                checksum(&self.f, all.as_bytes())
            }
            F::CsvLine => {
                // csv_line(separator, enclosure, values...): enclosed when
                // a value holds the separator, the enclosure or a line
                // break (enclosure doubled), as in a CSV file.
                let sep = text(0)?.unwrap_or_default();
                let enc = text(1)?.unwrap_or_default();
                let mut out = String::new();
                for i in 2..args.len() {
                    if i > 2 {
                        out.push_str(&sep);
                    }
                    let t = text(i)?.unwrap_or_default();
                    let quote = !enc.is_empty()
                        && ((!sep.is_empty() && t.contains(sep.as_str()))
                            || t.contains(enc.as_str())
                            || t.contains(['\n', '\r']));
                    if quote {
                        out.push_str(&enc);
                        out.push_str(&t.replace(enc.as_str(), &format!("{enc}{enc}")));
                        out.push_str(&enc);
                    } else {
                        out.push_str(&t);
                    }
                }
                Value::Text(out)
            }
            F::JsonValue => {
                let (Some(doc), Some(path)) = (text(0)?, text(1)?) else {
                    return Ok(Value::Null);
                };
                let steps = json_path(&path).map_err(|e| {
                    format!(
                        "json_value(): {e} (for example {})",
                        usage(F::JsonValue).unwrap_or_default()
                    )
                })?;
                let parsed: serde_json::Value = serde_json::from_str(&doc)
                    .map_err(|e| format!("json_value(): the text is not JSON: {e}"))?;
                let Some(cur) = json_follow(&parsed, &steps) else {
                    return Ok(Value::Null);
                };
                match cur {
                    serde_json::Value::Null => Value::Null,
                    serde_json::Value::String(t) => Value::Text(t.clone()),
                    other => Value::Text(other.to_string()),
                }
            }
            F::OnlyDigits => s(&|t| t.chars().filter(char::is_ascii_digit).collect())?,
            F::Base64Encode => s(&|t| base64_encode(t.as_bytes()))?,
            F::Base64Decode => {
                let Some(t) = text(0)? else {
                    return Ok(Value::Null);
                };
                let bytes = base64_decode(&t).ok_or_else(|| {
                    format!(
                        "base64_decode(): `{}` is not Base64 text",
                        t.chars().take(40).collect::<String>()
                    )
                })?;
                Value::Text(String::from_utf8(bytes).map_err(|_| {
                    "base64_decode(): the decoded bytes are not UTF-8 text".to_string()
                })?)
            }
            F::RemoveDigits => s(&|t| t.chars().filter(|c| !c.is_ascii_digit()).collect())?,
            F::SplitPart => {
                let (Some(t), Some(sep), Some(n)) = (text(0)?, text(1)?, int(2)?) else {
                    return Ok(Value::Null);
                };
                if n < 1 || sep.is_empty() {
                    return Err(format!(
                        "split_part(): the part number starts at 1 and the separator can't be empty (for example {})",
                        usage(F::SplitPart).unwrap_or_default()
                    ));
                }
                t.split(sep.as_str())
                    .nth(n as usize - 1)
                    .map(|p| Value::Text(p.to_string()))
                    .unwrap_or(Value::Null)
            }
            F::NormalizeWidth => {
                s(&|t| hoppin_encoding::normalize::normalize_width(&t).into_owned())?
            }
            F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown => {
                let v = arg(0)?;
                let Some(n) = num(&args[0], &v)? else {
                    return Ok(Value::Null);
                };
                let places = match args.get(1) {
                    Some(_) => match int(1)? {
                        Some(p) => p,
                        None => return Ok(Value::Null),
                    },
                    None => 0,
                };
                let strategy = match self.f {
                    F::Round => RoundingStrategy::MidpointAwayFromZero,
                    F::RoundUp => RoundingStrategy::AwayFromZero,
                    F::RoundDown => RoundingStrategy::ToZero,
                    _ => RoundingStrategy::MidpointNearestEven,
                };
                round(n, places, strategy)?
            }
            F::Floor | F::Ceil => {
                let v = arg(0)?;
                match num(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => Value::Int(i),
                    Some(Num::Float(f)) => Value::Float(if self.f == F::Floor {
                        f.floor()
                    } else {
                        f.ceil()
                    }),
                    Some(Num::Dec(d)) => dec_value(if self.f == F::Floor {
                        d.floor()
                    } else {
                        d.ceil()
                    }),
                }
            }
            F::Abs => {
                let v = arg(0)?;
                match num(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => match i.checked_abs() {
                        Some(a) => Value::Int(a),
                        None => dec_value(Decimal::from(i).abs()),
                    },
                    Some(Num::Float(f)) => Value::Float(f.abs()),
                    Some(Num::Dec(d)) => dec_value(d.abs()),
                }
            }
            F::Power
                if exact_exponent(args).is_some() && self.data_type(args) != DataType::Float =>
            {
                // A whole-number exponent written in the expression: exact
                // (0.1 ^ 3 is 0.001, not 0.0010000000000000002).
                let n = exact_exponent(args).expect("checked");
                let v = args[0].value(row)?;
                match num(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => Value::Int(i.checked_pow(n).ok_or_else(|| {
                        format!("power(): {i} to the power {n} is too large for an integer")
                    })?),
                    Some(x) => {
                        let d = x.dec().ok_or("power(): not a number")?;
                        let mut r = rust_decimal::Decimal::ONE;
                        for _ in 0..n {
                            r = r.checked_mul(d).ok_or_else(|| {
                                format!("power(): {d} to the power {n} is too large for a decimal")
                            })?;
                        }
                        Num::Dec(r.normalize()).value()
                    }
                }
            }
            F::Power => {
                let f = |i: usize| -> Result<Option<f64>, String> {
                    let v = args[i].value(row)?;
                    Ok(match num(&args[i], &v)? {
                        None => None,
                        Some(Num::Int(n)) => Some(n as f64),
                        Some(Num::Float(f)) => Some(f),
                        Some(Num::Dec(d)) => d.to_string().parse().ok(),
                    })
                };
                match (f(0)?, f(1)?) {
                    (Some(a), Some(b)) => {
                        let r = a.powf(b);
                        if !r.is_finite() {
                            return Err(format!("power(): {a} to the power {b} is not a number"));
                        }
                        Value::Float(r)
                    }
                    _ => Value::Null,
                }
            }
            F::Random => Value::Float(fastrand::f64()),
            F::VectorText => {
                let Some(t) = text(0)? else {
                    return Ok(Value::Null);
                };
                let inner = t.trim().trim_start_matches('[').trim_end_matches(']');
                let mut parts = Vec::new();
                for p in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    let f: f32 = p
                        .parse()
                        .map_err(|_| format!("vector_text(): `{p}` in `{t}` is not a number"))?;
                    let s = f.to_string();
                    parts.push(if s.contains(['.', 'e', 'E', 'N', 'i']) {
                        s
                    } else {
                        format!("{s}.0")
                    });
                }
                Value::Text(format!("[{}]", parts.join(",")))
            }
            F::HexBytes => {
                // Hex text as its bytes in decimal, joined with `-`
                // (`e3b0` → `227-176`), as Hop writes a checksum as text.
                let Some(t) = text(0)? else {
                    return Ok(Value::Null);
                };
                let t = t.trim();
                if t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!(
                        "hex_bytes(): `{t}` is not hex text (pairs of 0-9 and a-f, as md5() gives)"
                    ));
                }
                let parts: Vec<String> = (0..t.len())
                    .step_by(2)
                    .map(|i| {
                        u8::from_str_radix(&t[i..i + 2], 16)
                            .unwrap_or(0)
                            .to_string()
                    })
                    .collect();
                Value::Text(parts.join("-"))
            }
            F::RandomInt => Value::Int(i64::from(fastrand::i32(..))),
            // 26 characters of 0-9a-v (130 random bits in base 32, as Hop).
            F::RandomText => Value::Text(
                (0..26)
                    .map(|_| char::from_digit(fastrand::u32(0..32), 32).unwrap_or('0'))
                    .collect(),
            ),
            F::Uuid => {
                let mut b = [0u8; 16];
                fastrand::fill(&mut b);
                b[6] = (b[6] & 0x0f) | 0x40;
                b[8] = (b[8] & 0x3f) | 0x80;
                let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
                Value::Text(format!(
                    "{}-{}-{}-{}-{}",
                    &h[0..8],
                    &h[8..12],
                    &h[12..16],
                    &h[16..20],
                    &h[20..]
                ))
            }
            F::Today | F::Now | F::ZonedTime => {
                use chrono::{Datelike, Timelike};
                let n = if self.f == F::ZonedTime {
                    let zone = match self.timezone {
                        Some(zone) => zone,
                        None => {
                            let Some(zone) = text(0)? else {
                                return Ok(Value::Null);
                            };
                            zone.parse::<chrono_tz::Tz>()
                                .map_err(|_| format!("zoned_time(): unknown time zone {zone:?}"))?
                        }
                    };
                    let instant = if args.len() == 2 {
                        let Some(input) = text(1)? else {
                            return Ok(Value::Null);
                        };
                        chrono::DateTime::parse_from_rfc3339(&input)
                            .map_err(|e| format!("zoned_time(): expected RFC 3339 timestamp: {e}"))?
                            .to_utc()
                    } else {
                        chrono::Utc::now()
                    };
                    instant.with_timezone(&zone).naive_local()
                } else {
                    chrono::Local::now().naive_local()
                };
                let date = Date::new(n.year() as u16, n.month() as u8, n.day() as u8)
                    .ok_or("today(): the date is out of range")?;
                if self.f == F::Today {
                    Value::Date(date)
                } else {
                    Value::Timestamp(Timestamp {
                        date,
                        hour: n.hour() as u8,
                        minute: n.minute() as u8,
                        second: n.second() as u8,
                        nanos: n.nanosecond().min(999_999_999),
                    })
                }
            }
            F::MakeDate => {
                let (Some(y), Some(m), Some(d)) = (int(0)?, int(1)?, int(2)?) else {
                    return Ok(Value::Null);
                };
                let date = u16::try_from(y)
                    .ok()
                    .zip(u8::try_from(m).ok())
                    .zip(u8::try_from(d).ok())
                    .and_then(|((y, m), d)| Date::new(y, m, d))
                    .ok_or_else(|| format!("make_date(): {y}-{m}-{d} is not a date"))?;
                Value::Date(date)
            }
            F::Mod => {
                let e = Expr::Arith(
                    Box::new(args[0].clone()),
                    crate::expr::Arith::Rem,
                    Box::new(args[1].clone()),
                );
                e.value(row)?.into_owned()
            }
            F::Year => part(&|t| t.date.year as i64)?,
            F::Month => part(&|t| t.date.month as i64)?,
            F::Day => part(&|t| t.date.day as i64)?,
            F::Quarter => part(&|t| (t.date.month as i64 - 1) / 3 + 1)?,
            F::DayOfWeek => part(&|t| iso_weekday(t.date))?,
            F::DayOfYear => {
                part(&|t| days(t.date) - days(Date::new(t.date.year, 1, 1).unwrap()) + 1)?
            }
            F::WeekOfYear => part(&|t| iso_week(t.date))?,
            F::HopWeekOfYear => {
                let (Some(t), Some(first), Some(minimum)) = (date(0)?, int(1)?, int(2)?) else {
                    return Ok(Value::Null);
                };
                if !(1..=7).contains(&first) || !(1..=7).contains(&minimum) {
                    return Err(
                        "hop_week_of_year(): first day and minimum days must be 1 through 7".into(),
                    );
                }
                Value::Int(hop_week_of_year(t.date, first, minimum))
            }
            F::IsoWeekYear => part(&|t| {
                let year = i64::from(t.date.year);
                let thursday = i64::from(t.date.day) + 4 - iso_weekday(t.date);
                if t.date.month == 1 && thursday < 1 {
                    year - 1
                } else if t.date.month == 12 && thursday > 31 {
                    year + 1
                } else {
                    year
                }
            })?,
            F::DateToJdeJulian => match date(0)? {
                None => Value::Null,
                Some(t) if t.date.year < 1900 => {
                    return Err(format!(
                        "date_to_jde_julian(): date {} is before 1900",
                        t.date
                    ));
                }
                Some(t) => {
                    let first = Date::new(t.date.year, 1, 1).expect("valid year");
                    Value::Int(
                        (i64::from(t.date.year) - 1900) * 1000 + days(t.date) - days(first) + 1,
                    )
                }
            },
            F::JdeJulianToDate => match int(0)? {
                None => match arg(0)? {
                    Value::Null => Value::Null,
                    Value::Text(s) if s.trim().is_empty() => Value::Null,
                    _ => {
                        return Err(
                            "jde_julian_to_date(): input is outside the integer range".into()
                        );
                    }
                },
                Some(julian) => {
                    let year = 1900_i64.checked_add(julian / 1000);
                    let ordinal = julian % 1000;
                    let result = year
                        .and_then(|y| u16::try_from(y).ok())
                        .filter(|y| julian >= 1 && *y >= 1900)
                        .and_then(|y| {
                            let jan1 = Date::new(y, 1, 1)?;
                            let date = from_days(days(jan1) + ordinal - 1)?;
                            (ordinal >= 1 && date.year == y).then_some(date)
                        });
                    Value::Date(result.ok_or_else(|| {
                        format!("jde_julian_to_date(): invalid Julian date `{julian}`")
                    })?)
                }
            },
            F::Hour => part(&|t| t.hour as i64)?,
            F::Minute => part(&|t| t.minute as i64)?,
            F::Second => part(&|t| t.second as i64)?,
            F::AddDays | F::AddMonths => {
                let orig = arg(0)?;
                let (Some(t), Some(n)) = (date(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let d = if self.f == F::AddDays {
                    from_days(days(t.date) + n)
                } else {
                    add_months(t.date, n)
                }
                .ok_or_else(|| format!("{}(): the date is out of range", self.name))?;
                keep(&orig, Timestamp { date: d, ..t })
            }
            F::AddHours | F::AddMinutes | F::AddSeconds => {
                let (Some(t), Some(n)) = (date(0)?, int(1)?) else {
                    return Ok(Value::Null);
                };
                let unit = match self.f {
                    F::AddHours => 3600,
                    F::AddMinutes => 60,
                    _ => 1,
                };
                let secs = days(t.date) * 86400
                    + t.hour as i64 * 3600
                    + t.minute as i64 * 60
                    + t.second as i64
                    + n.saturating_mul(unit);
                let d = from_days(secs.div_euclid(86400))
                    .ok_or_else(|| format!("{}(): the date is out of range", self.name))?;
                let r = secs.rem_euclid(86400);
                Value::Timestamp(Timestamp {
                    date: d,
                    hour: (r / 3600) as u8,
                    minute: (r % 3600 / 60) as u8,
                    second: (r % 60) as u8,
                    nanos: t.nanos,
                })
            }
            F::HopDateDiff => {
                let (value_a, value_b) = (arg(0)?, arg(1)?);
                if value_a.is_null() || value_b.is_null() {
                    return Ok(Value::Null);
                }
                let parse = |v: &Value| {
                    to_ts(v).map_err(|_| format!("hop_date_diff(): `{v}` is not a date"))
                };
                let (Some(a), Some(b)) = (parse(&value_a)?, parse(&value_b)?) else {
                    return Ok(Value::Null);
                };
                let cutover = Date::new(1582, 10, 15).expect("valid cutover");
                if a.date < cutover || b.date < cutover {
                    return Err("hop_date_diff(): dates before 1582-10-15 are not supported".into());
                }
                let millis = |t: Timestamp| {
                    days(t.date) * 86_400_000
                        + i64::from(t.hour) * 3_600_000
                        + i64::from(t.minute) * 60_000
                        + i64::from(t.second) * 1_000
                        + i64::from(t.nanos / 1_000_000)
                };
                let divisor = match arg(2)? {
                    Value::Text(unit) => match unit.as_str() {
                        "d" => 86_400_000,
                        "h" => 3_600_000,
                        "mn" => 60_000,
                        "s" => 1_000,
                        "ms" => 1,
                        _ => return Err(format!("hop_date_diff(): unsupported unit `{unit}`")),
                    },
                    _ => return Err("hop_date_diff(): unit must be d, h, mn, s or ms".into()),
                };
                Value::Int((millis(a) - millis(b)) / divisor)
            }
            F::DaysBetween => {
                let (Some(a), Some(b)) = (date(0)?, date(1)?) else {
                    return Ok(Value::Null);
                };
                Value::Int(days(b.date) - days(a.date))
            }
            F::WorkdaysBetween => {
                let (Some(a), Some(b)) = (date(0)?, date(1)?) else {
                    return Ok(Value::Null);
                };
                Value::Int(workdays(days(a.date), days(b.date)))
            }
            F::FirstDay | F::LastDay => {
                let orig = arg(0)?;
                let Some(t) = date(0)? else {
                    return Ok(Value::Null);
                };
                let d = t.date;
                let day = if self.f == F::FirstDay {
                    1
                } else {
                    month_days(d.year, d.month)
                };
                keep(
                    &orig,
                    Timestamp {
                        date: Date::new(d.year, d.month, day).unwrap_or(d),
                        ..t
                    },
                )
            }
            F::ToDate | F::ToTimestamp | F::ToTimestampHop => {
                let v = arg(0)?;
                if v.is_null() {
                    return Ok(Value::Null);
                }
                // Dates and timestamps need no pattern.
                let t = match (&self.pattern, &v) {
                    (Some(p), v) if !matches!(v, Value::Date(_) | Value::Timestamp(_)) => {
                        let s = v.to_string();
                        (if self.f == F::ToTimestampHop {
                            hop_jdbc_timestamp(&s)
                        } else {
                            None
                        })
                        .or_else(|| parse_with(p, s.trim()))
                        .ok_or_else(|| {
                            format!(
                                "{}(): {} is `{s}`, which does not match the pattern",
                                self.name,
                                args[0].describe()
                            )
                        })?
                    }
                    _ => match to_ts(&v) {
                        Ok(Some(t)) => t,
                        _ => {
                            return Err(format!(
                                "{}(): {} is `{v}`, not a date (give the pattern, for example to_date(列, 'yyyy/MM/dd'))",
                                self.name,
                                args[0].describe()
                            ));
                        }
                    },
                };
                if self.f == F::ToDate {
                    Value::Date(t.date)
                } else {
                    Value::Timestamp(t)
                }
            }
            F::FormatDate => match date(0)? {
                Some(t) => Value::Text(format_with(self.pattern.as_deref().unwrap_or(&[]), t)),
                None => Value::Null,
            },
            F::ToText if args.len() == 2 => {
                // A number with exactly `places` decimals (60 -> "60.0").
                let v = arg(0)?;
                let Some(n) = num(&args[0], &v)? else {
                    return Ok(Value::Null);
                };
                let Some(places) = int(1)? else {
                    return Ok(Value::Null);
                };
                if !(0..=28).contains(&places) {
                    return Err(format!(
                        "to_text(): the number of decimals must be 0 to 28, not {places}"
                    ));
                }
                if let Num::Float(f) = n
                    && f.is_nan()
                {
                    return Ok(Value::Text("NaN".into()));
                }
                let d = match n {
                    Num::Int(i) => Decimal::from(i),
                    Num::Dec(d) => d,
                    Num::Float(f) => Decimal::try_from(f)
                        .map_err(|_| "to_text(): the number is out of range".to_string())?,
                };
                let d =
                    d.round_dp_with_strategy(places as u32, RoundingStrategy::MidpointNearestEven);
                Value::Text(format!("{d:.prec$}", prec = places as usize))
            }
            F::HopNumberFormat => {
                let v = arg(0)?;
                if v.is_null() {
                    return Ok(Value::Null);
                }
                let mask = text(1)?.unwrap_or_default();
                let pattern = crate::hop_number_format::parse(&mask)
                    .ok_or_else(|| format!("number mask `{mask}` is not supported"))?;
                let (decimal, group) = (text(2)?.unwrap_or_default(), text(3)?.unwrap_or_default());
                Value::Text(
                    crate::hop_number_format::format(&v, &pattern, &decimal, &group)
                        .ok_or_else(|| format!("`{v}` is not a number"))?,
                )
            }
            F::ToText => match arg(0)? {
                Value::Null => Value::Null,
                v => Value::Text(v.to_string()),
            },
            F::ToNumber => {
                let v = arg(0)?;
                if let Value::Text(t) = &v
                    && let Some(n) = crate::transform::parse_scientific(t)
                    && let Some(d) = Value::decimal(&n)
                {
                    return Ok(d);
                }
                match num(&args[0], &v)? {
                    None => Value::Null,
                    Some(n) => n.value(),
                }
            }
            F::ToBoolean => crate::transform::cast(&arg(0)?, DataType::Boolean)?,
            F::ToFloat => crate::transform::cast(&arg(0)?, DataType::Float)?,
            F::ToInteger => match int(0)? {
                Some(i) => Value::Int(i),
                None => Value::Null,
            },
        })
    }

    fn re(&self) -> &Regex {
        self.re.as_ref().expect("compiled in Func::new")
    }
}

/// JavaScript String.replace with a string search: only the first match is replaced.
fn js_replace_first(source: &str, search: &str, replacement: &str) -> String {
    let Some(at) = source.find(search) else {
        return source.into();
    };
    let after = at + search.len();
    let mut out = String::from(&source[..at]);
    let mut chars = replacement.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            match chars.peek().copied() {
                Some('$') => {
                    out.push('$');
                    chars.next();
                    continue;
                }
                Some('&') => {
                    out.push_str(search);
                    chars.next();
                    continue;
                }
                Some('`') => {
                    out.push_str(&source[..at]);
                    chars.next();
                    continue;
                }
                Some('\'') => {
                    out.push_str(&source[after..]);
                    chars.next();
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out.push_str(&source[after..]);
    out
}

fn usage(f: F) -> Option<&'static str> {
    Some(match f {
        F::Coalesce => "coalesce(備考, '')",
        F::NullIf => "null_if(区分, '-')",
        F::If => "if(金額 < 0, '返品', '売上')",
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
        F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown => "round(金額 * 1.1, 0)",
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

/// Monday to Friday from day `a` to day `b` (days since 1970-01-01), both
/// counted; negative when `b` is before `a` (Hop's working days diff).
fn workdays(a: i64, b: i64) -> i64 {
    let (from, to, sign) = if a <= b { (a, b, 1) } else { (b, a, -1) };
    // 1970-01-01 was a Thursday: weekday 0 = Monday.
    let weekday = |d: i64| (d + 3).rem_euclid(7);
    let span = to - from + 1;
    let mut n = span / 7 * 5;
    for k in 0..span % 7 {
        if weekday(from + span / 7 * 7 + k) < 5 {
            n += 1;
        }
    }
    sign * n
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard or URL-safe Base64, with or without padding; `None` if it
/// is not Base64.
fn base64_decode(t: &str) -> Option<Vec<u8>> {
    let t = t.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (bits < 6).then_some(out)
}

/// Replaces every match like Java and Python do: an empty match right
/// after another match counts too (`\s*` → " " turns "a b" into " a  b ").
fn replace_all(re: &regex::Regex, t: &str, to: &str, literal: bool) -> String {
    let mut out = String::with_capacity(t.len());
    let (mut at, mut copied) = (0, 0);
    while at <= t.len() {
        let Some(c) = re.captures_at(t, at) else {
            break;
        };
        let m = c.get(0).map_or(at..at, |m| m.range());
        out.push_str(&t[copied..m.start]);
        if literal {
            out.push_str(to);
        } else {
            c.expand(to, &mut out);
        }
        copied = m.end;
        at = if m.is_empty() {
            match t[m.end..].chars().next() {
                Some(ch) => m.end + ch.len_utf8(),
                None => break,
            }
        } else {
            m.end
        };
    }
    out.push_str(&t[copied..]);
    out
}

fn initcap(t: String) -> String {
    let mut out = String::with_capacity(t.len());
    let mut start = true;
    for c in t.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphanumeric();
    }
    out
}

fn round(n: Num, places: i64, strategy: RoundingStrategy) -> Result<Value, String> {
    let shift = |d: Decimal, p: i64| -> Option<Decimal> {
        if p >= 0 {
            return Some(d.round_dp_with_strategy(p.min(28) as u32, strategy));
        }
        let f = Decimal::from(10i64.checked_pow((-p).min(18) as u32)?);
        Some((d / f).round_dp_with_strategy(0, strategy) * f)
    };
    Ok(match n {
        Num::Int(i) if places >= 0 => Value::Int(i),
        Num::Int(i) => {
            let d = shift(Decimal::from(i), places).ok_or("round(): too many places")?;
            Value::Int(d.to_string().parse().map_err(|_| "round(): out of range")?)
        }
        Num::Float(f) if f.is_nan() => Value::Float(f),
        Num::Float(f) => {
            let d = Decimal::try_from(f).map_err(|_| "round(): the number is out of range")?;
            let r = shift(d, places).ok_or("round(): too many places")?;
            Value::Float(r.to_string().parse().unwrap_or(f))
        }
        Num::Dec(d) => dec_value(shift(d, places).ok_or("round(): too many places")?),
    })
}

/// Apache Hop String Cut indexes Java UTF-16 code units, with an exclusive
/// end. Rust strings cannot hold a lone surrogate, so reject such a cut.
// Matches Apache Commons Text escapeXml10, used by Hop String Operations.
fn hop_escape_xml10(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{fffe}'
            | '\u{ffff}' => {}
            '\u{7f}'..='\u{84}' | '\u{86}'..='\u{9f}' => out.push_str(&format!("&#{};", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

fn hop_string_cut(text: &str, from: i64, mut to: i64) -> Result<Value, String> {
    if text.is_empty() {
        return Ok(Value::Text(String::new()));
    }
    if i32::try_from(from).is_err() || i32::try_from(to).is_err() {
        return Err("hop_string_cut(): positions must fit a 32-bit integer".into());
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let len = i64::try_from(units.len()).map_err(|_| "hop_string_cut(): input too long")?;
    if (from >= 0 && to >= 0 && (from > len || to < from))
        || (from < 0 && to < 0 && (from < -len || from < to))
    {
        return Ok(Value::Null);
    }
    // Hop's Java negation of Integer.MIN_VALUE overflows and leads to an
    // invalid substring range instead of clamping to the start.
    if from <= 0 && to == i32::MIN as i64 {
        return Err("hop_string_cut(): invalid UTF-16 range".into());
    }
    if to > len {
        to = len;
    }
    if to < 0 && from <= 0 && to < -len {
        to = -len;
    }
    let range = if from >= 0 && to > 0 {
        Some((from, to))
    } else if from < 0 && to < 0 {
        Some((len + to, len + from))
    } else if from == 0 && to < 0 {
        Some((len + to, len))
    } else {
        None
    };
    match range {
        None => Ok(Value::Text(text.to_owned())),
        Some((start, end)) => {
            let slice = units
                .get(start as usize..end as usize)
                .ok_or("hop_string_cut(): invalid UTF-16 range")?;
            String::from_utf16(slice)
                .map(Value::Text)
                .map_err(|_| "hop_string_cut(): cut splits a UTF-16 surrogate pair".into())
        }
    }
}

/// Midnight on `d`.
pub(crate) fn midnight(d: Date) -> Timestamp {
    Timestamp {
        date: d,
        hour: 0,
        minute: 0,
        second: 0,
        nanos: 0,
    }
}

/// The valid, non-overflowing JDBC timestamp subset that Hop tries before
/// the declared mask. Java also normalizes overflow and depends on the JVM
/// time zone; importers warn that those cases can differ.
fn hop_jdbc_timestamp(value: &str) -> Option<Timestamp> {
    fn digits(s: &str, min: usize, max: usize) -> Option<u32> {
        if (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse().ok()
        } else {
            None
        }
    }
    let (date, time) = value.trim().split_once(' ')?;
    let mut date = date.split('-');
    let year = digits(date.next()?, 4, 4)?;
    let month = digits(date.next()?, 1, 2)?;
    let day = digits(date.next()?, 1, 2)?;
    if date.next().is_some() {
        return None;
    }
    let (whole, fraction) = match time.split_once('.') {
        Some((hms, fraction)) => (hms, Some(fraction)),
        None => (time, None),
    };
    let mut time = whole.split(':');
    let hour = digits(time.next()?, 1, 2)?;
    let minute = digits(time.next()?, 1, 2)?;
    let second = digits(time.next()?, 1, 2)?;
    if time.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let nanos = match fraction {
        Some(f) => digits(f, 1, 9)? * 10u32.pow(9 - f.len() as u32),
        None => 0,
    };
    Some(Timestamp {
        date: Date::new(year as u16, month as u8, day as u8)?,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        nanos,
    })
}

/// A date or timestamp from a value; text is read like input files
/// (`2026/11/4`, `令和8年11月4日`, ...).
fn to_ts(v: &Value) -> Result<Option<Timestamp>, ()> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Date(d) => midnight(*d),
        Value::Timestamp(t) => *t,
        Value::Text(s) if s.trim().is_empty() => return Ok(None),
        Value::Text(s) => match parse_date(s) {
            Some(d) => midnight(d),
            None => parse_timestamp(s).ok_or(())?,
        },
        Value::Int(i) if (10000101..=99991231).contains(i) => {
            midnight(parse_date(&i.to_string()).ok_or(())?)
        }
        _ => return Err(()),
    }))
}

fn month_days(y: u16, m: u8) -> u8 {
    (28..=31)
        .rev()
        .find(|&d| Date::new(y, m, d).is_some())
        .unwrap_or(28)
}

/// Days since 1970-01-01.
fn days(d: Date) -> i64 {
    let (y, m, d) = (d.year as i64, d.month as i64, d.day as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn from_days(z: i64) -> Option<Date> {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    Date::new(u16::try_from(y).ok()?, m as u8, d as u8)
}

fn add_months(d: Date, n: i64) -> Option<Date> {
    let total = d.year as i64 * 12 + (d.month as i64 - 1) + n;
    let y = u16::try_from(total.div_euclid(12)).ok()?;
    let m = (total.rem_euclid(12) + 1) as u8;
    Date::new(y, m, d.day.min(month_days(y, m)))
}

/// Monday = 1 … Sunday = 7.
fn iso_weekday(d: Date) -> i64 {
    (days(d) + 3).rem_euclid(7) + 1
}

fn iso_week(d: Date) -> i64 {
    let wd = iso_weekday(d);
    let thursday = days(d) - wd + 4;
    let y = from_days(thursday).map(|t| t.year).unwrap_or(d.year);
    let jan1 = Date::new(y, 1, 1).map(days).unwrap_or(thursday);
    (thursday - jan1) / 7 + 1
}

/// Gregorian week numbering with locale-specific first weekday and minimum days.
/// Weekdays use ISO numbering: Monday 1 through Sunday 7.
fn hop_week_of_year(date: Date, first: i64, minimum: i64) -> i64 {
    fn first_week(jan1: i64, first: i64, minimum: i64) -> i64 {
        let jan_weekday = (jan1 + 3).rem_euclid(7) + 1;
        let offset = (jan_weekday - first).rem_euclid(7);
        jan1 - offset + if 7 - offset < minimum { 7 } else { 0 }
    }
    fn year_days(year: i64) -> i64 {
        if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
            366
        } else {
            365
        }
    }
    let day = days(date);
    let year = i64::from(date.year);
    let jan1 = days(Date::new(date.year, 1, 1).expect("valid year"));
    let start = first_week(jan1, first, minimum);
    let next = first_week(jan1 + year_days(year), first, minimum);
    if day >= next {
        1
    } else if day < start {
        (day - first_week(jan1 - year_days(year - 1), first, minimum)) / 7 + 1
    } else {
        (day - start) / 7 + 1
    }
}

/// A piece of a date pattern.
#[derive(Debug, Clone, PartialEq)]
enum Pat {
    Year4,
    Year2,
    Month(bool),
    Day(bool),
    Hour(bool),
    Minute(bool),
    Second(bool),
    Fraction(usize),
    Lit(String),
}

/// Whether `to_date` / `to_timestamp` / `format_date` understand a
/// pattern (for importers).
pub fn check_date_pattern(p: &str) -> Result<(), String> {
    date_pattern(p).map(|_| ())
}

/// Parses a Java-style date pattern: `yyyy`, `yy`, `MM`, `M`, `dd`, `d`,
/// `HH`, `mm`, `ss`, `SSS`, text in single quotes; other characters
/// (`/`, `-`, `年`, ...) stand for themselves.
fn date_pattern(p: &str) -> Result<Vec<Pat>, String> {
    let chars: Vec<char> = p.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let lit = |out: &mut Vec<Pat>, c: char| match out.last_mut() {
        Some(Pat::Lit(s)) => s.push(c),
        _ => out.push(Pat::Lit(c.to_string())),
    };
    while i < chars.len() {
        let c = chars[i];
        let mut n = 1;
        while i + n < chars.len() && chars[i + n] == c {
            n += 1;
        }
        let two = n >= 2;
        let pat = match c {
            'y' if n == 2 => Pat::Year2,
            'y' => Pat::Year4,
            'M' => Pat::Month(two),
            'd' => Pat::Day(two),
            'H' => Pat::Hour(two),
            'm' => Pat::Minute(two),
            's' => Pat::Second(two),
            'S' => Pat::Fraction(n),
            '\'' => {
                let end = chars[i + 1..]
                    .iter()
                    .position(|&d| d == '\'')
                    .ok_or_else(|| format!("date pattern `{p}`: a ' is missing its closing '"))?;
                if end == 0 {
                    lit(&mut out, '\'');
                } else {
                    for &d in &chars[i + 1..i + 1 + end] {
                        lit(&mut out, d);
                    }
                }
                i += end + 2;
                continue;
            }
            c if c.is_ascii_alphabetic() => {
                return Err(format!(
                    "date pattern `{p}`: unknown letter `{c}` (yyyy, yy, MM, M, dd, d, HH, mm, ss, SSS; put other text in single quotes)"
                ));
            }
            c => {
                lit(&mut out, c);
                i += 1;
                continue;
            }
        };
        out.push(pat);
        i += n;
    }
    Ok(out)
}

fn format_with(p: &[Pat], t: Timestamp) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(p.len() * 4);
    for x in p {
        // Writing to a String does not fail.
        let _ = match x {
            Pat::Year4 => write!(s, "{:04}", t.date.year),
            Pat::Year2 => write!(s, "{:02}", t.date.year as u32 % 100),
            Pat::Month(w) => two(&mut s, t.date.month as u32, *w),
            Pat::Day(w) => two(&mut s, t.date.day as u32, *w),
            Pat::Hour(w) => two(&mut s, t.hour as u32, *w),
            Pat::Minute(w) => two(&mut s, t.minute as u32, *w),
            Pat::Second(w) => two(&mut s, t.second as u32, *w),
            Pat::Fraction(n) => {
                let f = format!("{:09}", t.nanos);
                s.push_str(&f[..(*n).min(9)]);
                Ok(())
            }
            Pat::Lit(l) => {
                s.push_str(l);
                Ok(())
            }
        };
    }
    s
}

/// `v` with two digits at least when `two`.
fn two(s: &mut String, v: u32, two: bool) -> std::fmt::Result {
    use std::fmt::Write as _;
    if two {
        write!(s, "{v:02}")
    } else {
        write!(s, "{v}")
    }
}

fn parse_with(p: &[Pat], s: &str) -> Option<Timestamp> {
    let mut rest = s;
    let (mut y, mut mo, mut d) = (1970u16, 1u8, 1u8);
    let (mut h, mut mi, mut se, mut ns) = (0u8, 0u8, 0u8, 0u32);
    let digits = |rest: &mut &str, min: usize, max: usize| -> Option<u32> {
        let n = rest
            .bytes()
            .take(max)
            .take_while(u8::is_ascii_digit)
            .count();
        if n < min {
            return None;
        }
        let v = rest[..n].parse().ok()?;
        *rest = &rest[n..];
        Some(v)
    };
    for x in p {
        match x {
            Pat::Year4 => y = digits(&mut rest, 4, 4)? as u16,
            Pat::Year2 => y = 2000 + digits(&mut rest, 2, 2)? as u16,
            Pat::Month(w) => mo = digits(&mut rest, if *w { 2 } else { 1 }, 2)? as u8,
            Pat::Day(w) => d = digits(&mut rest, if *w { 2 } else { 1 }, 2)? as u8,
            Pat::Hour(w) => h = digits(&mut rest, if *w { 2 } else { 1 }, 2)? as u8,
            Pat::Minute(w) => mi = digits(&mut rest, if *w { 2 } else { 1 }, 2)? as u8,
            Pat::Second(w) => se = digits(&mut rest, if *w { 2 } else { 1 }, 2)? as u8,
            Pat::Fraction(n) => {
                let before = rest.len();
                let v = digits(&mut rest, 1, 9)?;
                let got = before - rest.len();
                ns = v * 10u32.pow(9 - got as u32);
                let _ = n;
            }
            Pat::Lit(l) => rest = rest.strip_prefix(l.as_str())?,
        }
    }
    if !rest.is_empty() || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    Some(Timestamp {
        date: Date::new(y, mo, d)?,
        hour: h,
        minute: mi,
        second: se,
        nanos: ns,
    })
}

/// The value `steps` lead to inside `doc`, if there is one.
pub(crate) fn json_follow<'a>(
    doc: &'a serde_json::Value,
    steps: &[JsonStep],
) -> Option<&'a serde_json::Value> {
    let mut cur = doc;
    for st in steps {
        cur = match (st, cur) {
            (JsonStep::Key(k), serde_json::Value::Object(m)) => m.get(k)?,
            (JsonStep::Index(i), serde_json::Value::Array(a)) => {
                let i = if *i < 0 { a.len() as i64 + i } else { *i };
                a.get(usize::try_from(i).ok()?)?
            }
            _ => return None,
        };
    }
    Some(cur)
}

/// One step of a `json_value` path.
#[derive(Debug, PartialEq)]
pub(crate) enum JsonStep {
    Key(String),
    Index(i64),
}

/// `$.a.b[0]`, `a.b`, `$['a b'][-1]`: keys and array positions (negative
/// counts from the end). Wildcards and functions are not paths of one value.
pub(crate) fn json_path(path: &str) -> Result<Vec<JsonStep>, String> {
    let p = path.trim();
    let p = p.strip_prefix('$').unwrap_or(p);
    let mut out = Vec::new();
    let mut chars = p.chars().peekable();
    let mut key = String::new();
    let flush = |key: &mut String, out: &mut Vec<JsonStep>| {
        if !key.is_empty() {
            out.push(JsonStep::Key(std::mem::take(key)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '.' if chars.peek() == Some(&'.') => {
                return Err(format!(
                    "path `{path}` searches at every depth (`..`); name each key instead"
                ));
            }
            '.' => flush(&mut key, &mut out),
            '[' => {
                flush(&mut key, &mut out);
                let mut inner = String::new();
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                    inner.push(c);
                }
                let inner = inner.trim();
                if let Some(q) = inner
                    .strip_prefix('\'')
                    .and_then(|x| x.strip_suffix('\''))
                    .or_else(|| inner.strip_prefix('"').and_then(|x| x.strip_suffix('"')))
                {
                    out.push(JsonStep::Key(q.to_string()));
                } else {
                    let n = inner
                        .parse::<i64>()
                        .map_err(|_| format!("`[{inner}]` in path `{path}` is not one position"))?;
                    out.push(JsonStep::Index(n));
                }
            }
            '*' | '(' | '?' => {
                return Err(format!(
                    "path `{path}` names several values; use a path to one value"
                ));
            }
            c => key.push(c),
        }
    }
    flush(&mut key, &mut out);
    Ok(out)
}

/// A digest as lowercase hex text, or a CRC-32 / Adler-32 as a number.
fn checksum(f: &F, b: &[u8]) -> Value {
    use sha2::Digest as _;
    fn hex(d: &[u8]) -> Value {
        let mut s = String::with_capacity(d.len() * 2);
        for x in d {
            s.push_str(&format!("{x:02x}"));
        }
        Value::Text(s)
    }
    match f {
        F::Md5 => hex(&<md5::Md5 as md5::Digest>::digest(b)),
        F::Sha1 => hex(&<sha1::Sha1 as sha1::Digest>::digest(b)),
        F::Sha256 => hex(&sha2::Sha256::digest(b)),
        F::Sha384 => hex(&sha2::Sha384::digest(b)),
        F::Sha512 => hex(&sha2::Sha512::digest(b)),
        F::Crc32 => Value::Int(i64::from(crc32fast::hash(b))),
        F::Adler32 => {
            let (mut a, mut s) = (1u32, 0u32);
            for x in b {
                a = (a + u32::from(*x)) % 65521;
                s = (s + a) % 65521;
            }
            Value::Int(i64::from((s << 16) | a))
        }
        _ => unreachable!("checksum functions only"),
    }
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
mod tests {
    use super::*;
    use crate::expr::parse;
    use hoppin_core::data::{Field, Schema};

    fn schema() -> Schema {
        Schema::new(vec![
            Field::new("名", DataType::String),
            Field::new(
                "金額",
                DataType::Decimal {
                    precision: 12,
                    scale: 2,
                },
            ),
            Field::new("日", DataType::Date),
            Field::new("空", DataType::String),
            Field::new("数", DataType::Integer),
        ])
    }

    fn row() -> Vec<Value> {
        vec![
            Value::Text("　山田 太郎 ".into()),
            Value::Decimal("1234.565".into()),
            Value::Date(Date::new(2024, 1, 31).unwrap()),
            Value::Null,
            Value::Int(-7),
        ]
    }

    fn calc(e: &str) -> Value {
        let mut x = parse(e).unwrap_or_else(|err| panic!("{e}: {err}"));
        x.resolve(&schema())
            .unwrap_or_else(|err| panic!("{e}: {err}"));
        x.value(&row())
            .unwrap_or_else(|err| panic!("{e}: {err}"))
            .into_owned()
    }

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn javascript_string_operations_preserve_hop_semantics() {
        let cases = [
            ("js_length('A😀B')", Value::Int(4)),
            ("js_substring('abcdef', 4, 1)", Value::Text("bcd".into())),
            ("js_substring('A😀B', 1, 3)", Value::Text("😀".into())),
            ("js_char_at('abc', 9)", Value::Text("".into())),
            ("js_char_at('abc')", Value::Text("a".into())),
            ("js_index_of('A😀B😀', 'B')", Value::Int(3)),
            ("js_index_of('abcabc', 'a', 2)", Value::Int(3)),
            ("js_index_of('abc', '', 99)", Value::Int(3)),
            ("js_includes('abc', 'bc')", Value::Bool(true)),
            ("js_starts_with('abc', 'ab')", Value::Bool(true)),
            ("js_ends_with('abc', 'bc')", Value::Bool(true)),
            ("js_replace('a-a-a', '-', 'X')", Value::Text("aXa-a".into())),
            ("js_replace('abc', '', 'X')", Value::Text("Xabc".into())),
            ("js_replace('abc', 'b', '$&$$')", Value::Text("ab$c".into())),
            ("js_replace('abc', 'b', '$`')", Value::Text("aac".into())),
        ];
        for (expression, expected) in cases {
            assert_eq!(calc(expression), expected, "{expression}");
        }
        for expression in [
            "js_substring('😀', 0, 1)",
            "js_char_at('😀', 0)",
            "js_length(null)",
        ] {
            let mut parsed = parse(expression).unwrap();
            parsed.resolve(&schema()).unwrap();
            assert!(parsed.value(&row()).is_err(), "{expression}");
        }
    }

    #[test]
    fn zoned_time_preserves_constant_and_per_row_timezones() {
        let instant = "2026-12-20T15:00:00.012Z";
        assert_eq!(
            calc(&format!(
                "format_date(zoned_time('Asia/Tokyo', '{instant}'), 'yyyy/MM/dd HH:mm:ss.SSS')"
            )),
            t("2026/12/21 00:00:00.012")
        );
        let mut expr = parse(&format!(
            "format_date(zoned_time(名, '{instant}'), 'yyyy/MM/dd HH:mm:ss.SSS')"
        ))
        .unwrap();
        expr.resolve(&schema()).unwrap();
        let mut values = row();
        values[0] = t("Asia/Tokyo");
        assert_eq!(
            expr.value(&values).unwrap().into_owned(),
            t("2026/12/21 00:00:00.012")
        );
        values[0] = t("Asia/Shanghai");
        assert_eq!(
            expr.value(&values).unwrap().into_owned(),
            t("2026/12/20 23:00:00.012")
        );
        values[0] = t("Invalid/Zone");
        assert!(
            expr.value(&values)
                .unwrap_err()
                .to_string()
                .contains("unknown time zone")
        );
    }

    #[test]
    fn hop_empty_to_null_preserves_nonempty_and_nontext_values() {
        assert_eq!(calc("hop_empty_to_null('')"), Value::Null);
        assert_eq!(calc("hop_empty_to_null(' ')"), t(" "));
        assert_eq!(calc("hop_empty_to_null(空)"), Value::Null);
        assert_eq!(calc("hop_empty_to_null(数)"), Value::Int(-7));
        assert_eq!(
            calc("coalesce(hop_empty_to_null(''), 'fallback')"),
            t("fallback")
        );
    }

    #[test]
    fn json_value() {
        let doc = r#"'{"a":{"b":[1,{"c":"x"},3]},"n":null,"k y":true}'"#;
        assert_eq!(calc(&format!("json_value({doc}, '$.a.b[1].c')")), t("x"));
        assert_eq!(calc(&format!("json_value({doc}, 'a.b[-1]')")), t("3"));
        assert_eq!(
            calc(&format!("json_value({doc}, '$.a.b')")),
            t("[1,{\"c\":\"x\"},3]")
        );
        assert_eq!(calc(&format!("json_value({doc}, \"$['k y']\")")), t("true"));
        assert_eq!(calc(&format!("json_value({doc}, '$.n')")), Value::Null);
        assert_eq!(calc(&format!("json_value({doc}, '$.none.x')")), Value::Null);
        assert_eq!(calc("json_value(空, '$.a')"), Value::Null);
        assert!(json_path("$.a[*].b").is_err());
        assert!(json_path("$..b").is_err());
        assert!(json_path("$.a.length()").is_err());
    }

    #[test]
    fn checksums() {
        assert_eq!(calc("md5('abc')"), t("900150983cd24fb0d6963f7d28e17f72"));
        assert_eq!(
            calc("md5('a', 'bc')"),
            t("900150983cd24fb0d6963f7d28e17f72")
        );
        assert_eq!(
            calc("sha1('abc')"),
            t("a9993e364706816aba3e25717850c26c9cd0d89d")
        );
        assert_eq!(
            calc("sha256('abc')"),
            t("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(calc("crc32('abc')"), Value::Int(0x352441c2));
        assert_eq!(calc("adler32('abc')"), Value::Int(0x024d0127));
    }

    #[test]
    fn text() {
        assert_eq!(calc("trim(名)"), t("山田 太郎"));
        assert_eq!(calc("upper('abc') || lower('DEF')"), t("ABCdef"));
        assert_eq!(calc("initcap('hello wORLD')"), t("Hello World"));
        assert_eq!(calc("length(trim(名))"), Value::Int(5));
        assert_eq!(calc("left('東京都港区', 3)"), t("東京都"));
        assert_eq!(calc("right('東京都港区', 2)"), t("港区"));
        assert_eq!(calc("substr('ABCDEF', 2, 3)"), t("BCD"));
        assert_eq!(calc("substr('ABCDEF', 4)"), t("DEF"));
        assert_eq!(calc("replace('03-1234-5678', '-', '')"), t("0312345678"));
        assert_eq!(
            calc("regex_replace('Tel: 03-1234', '[^0-9]', '')"),
            t("031234")
        );
        assert_eq!(calc("vector_text('[1, 2.5,3]')"), t("[1.0,2.5,3.0]"));
        // Random values: new for each call.
        let Value::Float(r) = calc("random()") else {
            panic!("random() is a number")
        };
        assert!((0.0..1.0).contains(&r));
        let Value::Text(u) = calc("uuid()") else {
            panic!("uuid() is text")
        };
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_ne!(calc("uuid()"), calc("uuid()"));
        let Value::Text(r) = calc("random_text()") else {
            panic!("random_text() is text")
        };
        assert_eq!(r.len(), 26);
        assert!(matches!(calc("random_int()"), Value::Int(_)));
        // Empty matches next to another match count, as in Java and Python.
        assert_eq!(calc(r"regex_replace('a b', '\s*', ' ')"), t(" a  b "));
        assert_eq!(calc("regex_replace('x1', '([0-9])', '<$1>')"), t("x<1>"));
        assert_eq!(
            calc("regex_replace('x1', '([0-9])', '$1\\', true)"),
            t("x$1\\")
        );
        assert_eq!(
            calc("regex_match('AB123', '^[A-Z]+[0-9]+$')"),
            Value::Bool(true)
        );
        assert_eq!(
            calc("regex_extract('大阪府大阪市', '(東京都|大阪府)')"),
            t("大阪府")
        );
        assert_eq!(calc("pad_left('42', 5, '0')"), t("00042"));
        assert_eq!(calc("pad_right('ab', 4)"), t("ab  "));
        assert_eq!(calc("concat('a', 空, 'b')"), t("ab"));
        assert_eq!(calc("only_digits('A1-2b3')"), t("123"));
        assert_eq!(calc("split_part('a,b,c', ',', 2)"), t("b"));
        assert_eq!(calc("split_part('a,b', ',', 5)"), Value::Null);
        assert_eq!(
            calc("normalize_width('ＡＢＣ１２３ｱｲｳ')"),
            t("ABC123アイウ")
        );
        assert_eq!(calc("trim(空)"), Value::Null);
    }

    #[test]
    fn hop_xml_operations_match_xml10_and_hop_cdata() {
        assert_eq!(
            hop_escape_xml10("<&>\"'\u{0}\t\n\r\u{7f}\u{85}\u{86}\u{9f}\u{fffe}東京😀"),
            "&lt;&amp;&gt;&quot;&apos;\t\n\r&#127;\u{85}&#134;&#159;東京😀"
        );
        assert_eq!(calc("hop_escape_xml10(空)"), Value::Null);
        assert_eq!(calc("hop_xml_cdata(空)"), Value::Null);
        assert_eq!(calc("hop_xml_cdata('')"), Value::Text(String::new()));
        assert_eq!(
            calc("hop_xml_cdata('a]]>b')"),
            Value::Text("<![CDATA[a]]>b]]>".into())
        );
    }

    #[test]
    fn hop_string_cut_uses_java_positions_and_boundaries() {
        let cases = [
            (2, 5, Some("大阪京")),
            (0, 0, Some("東京大阪京都")),
            (2, 0, None),
            (10, 12, None),
            (4, 2, None),
            (0, -3, Some("阪京都")),
            (-1, -3, Some("阪京")),
            (-3, -1, None),
            (-99, -100, None),
            (-1, -99, Some("東京大阪京")),
            (1, -2, Some("東京大阪京都")),
            (-1, 2, Some("東京大阪京都")),
        ];
        for (from, to, expected) in cases {
            let value = hop_string_cut("東京大阪京都", from, to).unwrap();
            assert_eq!(
                value,
                expected.map_or(Value::Null, |v| Value::Text(v.into())),
                "{from}, {to}"
            );
        }
        assert_eq!(
            hop_string_cut("𠮷野", 0, 2).unwrap(),
            Value::Text("𠮷".into())
        );
        assert!(
            hop_string_cut("𠮷野", 0, 1)
                .unwrap_err()
                .contains("surrogate")
        );
        assert!(hop_string_cut("abc", 0, i32::MIN as i64).is_err());
        assert_eq!(calc("hop_string_cut(空, 0, -1)"), Value::Null);
        assert_eq!(
            calc("hop_string_cut('', 0, -1)"),
            Value::Text(String::new())
        );
    }

    #[test]
    fn hop_padding_repeats_full_filler_and_uses_utf16_units() {
        assert_eq!(calc("hop_pad_left('12', 5, 'ab')"), t("bab12"));
        assert_eq!(calc("hop_pad_right('12', 5, 'ab')"), t("12aba"));
        assert_eq!(calc("hop_pad_left('12', 5, ' 0')"), t("0 012"));
        assert_eq!(calc("hop_pad_right('', 5, '0')"), t(""));
        assert_eq!(calc("hop_pad_left('12', 5, '')"), t("12"));
        assert_eq!(calc("hop_pad_left('😀', 3, 'x')"), t("x😀"));
        let err = |source: &str| {
            let mut expr = parse(source).unwrap();
            expr.resolve(&schema()).unwrap();
            expr.value(&row()).unwrap_err()
        };
        assert!(err("hop_pad_left('1', 2, '😀')").contains("surrogate"));
        assert!(err("hop_pad_right('1', 1000001, 'x')").contains("1000000"));
    }

    #[test]
    fn numbers() {
        let d = |s: &str| Value::Decimal(s.into());
        assert_eq!(calc("round(金額, 2)"), d("1234.57"));
        assert_eq!(calc("round(-2.5)"), d("-3"));
        assert_eq!(calc("round_half_even(2.5)"), d("2"));
        let t = |s: &str| Value::Text(s.into());
        assert_eq!(calc("to_text(60, 1)"), t("60.0"));
        assert_eq!(calc("to_text(2.25, 1)"), t("2.2"));
        assert_eq!(calc("to_text(-0.5, 3)"), t("-0.500"));
        assert_eq!(calc("to_text(1234.5, 0)"), t("1234"));
        assert_eq!(calc("round_up(1.21, 1)"), d("1.3"));
        assert_eq!(calc("round_up(-1.21, 1)"), d("-1.3"));
        assert_eq!(calc("round_down(1.29, 1)"), d("1.2"));
        assert_eq!(calc("power(2, 10)"), Value::Int(1024));
        assert_eq!(calc("power(0.1, 3)"), d("0.001"));
        assert_eq!(calc("power(4, 0.5)"), Value::Float(2.0));
        assert_eq!(
            calc("make_date(2026, 2, 28)"),
            Value::Date(Date::new(2026, 2, 28).unwrap())
        );
        assert!(matches!(calc("today()"), Value::Date(_)));
        assert_eq!(calc("round(1234, -2)"), Value::Int(1200));
        assert_eq!(calc("floor(金額)"), d("1234"));
        assert_eq!(calc("ceil(金額)"), d("1235"));
        assert_eq!(calc("abs(数)"), Value::Int(7));
        assert_eq!(calc("mod(数, 3)"), Value::Int(-1));
        assert_eq!(calc("to_number('▲1,200')"), d("-1200"));
        assert_eq!(calc("to_integer('12')"), Value::Int(12));
        assert_eq!(calc("to_boolean('N')"), Value::Bool(false));
        assert_eq!(calc("to_float('12.34')"), Value::Float(12.34));
        assert_eq!(calc("to_boolean(空)"), Value::Null);
        assert_eq!(calc("coalesce(空, 名, 'x')"), t("　山田 太郎 "));
        assert_eq!(calc("coalesce(空, '0') "), t("0"));
        assert_eq!(calc("null_if(数, -7)"), Value::Null);
        assert_eq!(calc("if(数 < 0, '返品', '売上')"), t("返品"));
    }

    #[test]
    fn nan_survives_rounding_and_numeric_text_format() {
        let schema = Schema::new(vec![Field::new("x", DataType::Float)]);
        let row = [Value::Float(f64::NAN)];
        let mut rounded = parse("round(x, 2)").unwrap();
        rounded.resolve(&schema).unwrap();
        assert!(matches!(rounded.value(&row).unwrap().as_ref(), Value::Float(v) if v.is_nan()));
        let mut formatted = parse("to_text(round(x, 2), 2)").unwrap();
        formatted.resolve(&schema).unwrap();
        assert_eq!(
            formatted.value(&row).unwrap().as_ref(),
            &Value::Text("NaN".into())
        );
    }

    #[test]
    fn hop_timestamp_accepts_standard_jdbc_before_mask() {
        let jdbc = calc("hop_to_timestamp('2026-01-02 03:04:05.123', 'MM-dd-yyyy HH:mm:ss')");
        let masked = calc("hop_to_timestamp('01-02-2026 03:04:05', 'MM-dd-yyyy HH:mm:ss')");
        assert_eq!(jdbc.to_string(), "2026-01-02 03:04:05.123");
        assert_eq!(masked.to_string(), "2026-01-02 03:04:05");
        assert_eq!(
            calc("hop_to_timestamp('2026-1-2 1:2:3.004', 'MM-dd-yyyy HH:mm:ss')").to_string(),
            "2026-01-02 01:02:03.004"
        );
        let mut ordinary =
            parse("to_timestamp('2026-01-02 03:04:05', 'MM-dd-yyyy HH:mm:ss')").unwrap();
        ordinary.resolve(&schema()).unwrap();
        assert!(ordinary.value(&row()).is_err());
        assert!(hop_jdbc_timestamp("2026-02-30 03:04:05").is_none());
        assert!(hop_jdbc_timestamp("2026-01-02T03:04:05").is_none());
        assert!(hop_jdbc_timestamp("2026-01-02 03:04:60").is_none());
        assert!(hop_jdbc_timestamp("2026-001-02 03:04:05").is_none());
        assert!(hop_jdbc_timestamp("2026-01-02 03:04").is_none());
        assert!(hop_jdbc_timestamp("2026-01-02 03:04:05.").is_none());
        assert!(hop_jdbc_timestamp("2026-01-02 03:04:05.1234567890").is_none());
        let mut invalid = parse("hop_to_timestamp('bad', 'MM-dd-yyyy HH:mm:ss')").unwrap();
        invalid.resolve(&Schema::new(vec![])).unwrap();
        assert!(invalid.value(&[]).is_err());
    }

    #[test]
    fn hop_week_year_uses_explicit_locale_rules() {
        // Expected values were produced by java.util.GregorianCalendar.
        for (date, first, minimum, expected) in [
            ("2021-01-01", 7, 1, 1),
            ("2021-01-03", 7, 1, 2),
            ("2021-01-03", 1, 4, 53),
            ("2020-12-31", 7, 1, 1),
            ("2020-12-31", 1, 4, 53),
            ("2016-01-01", 1, 4, 53),
            ("2000-12-31", 7, 1, 1),
            ("2100-01-01", 3, 7, 52),
            ("1900-01-01", 7, 1, 1),
        ] {
            assert_eq!(
                hop_week_of_year(parse_date(date).unwrap(), first, minimum),
                expected,
                "{date}, {first}, {minimum}"
            );
        }
        assert_eq!(calc("hop_week_of_year('2021-01-03', 7, 1)"), Value::Int(2));
        assert_eq!(calc("hop_week_of_year('2021-01-03', 1, 4)"), Value::Int(53));
        assert_eq!(calc("hop_week_of_year(空, 7, 1)"), Value::Null);
        let mut expr = parse("hop_week_of_year('2021-01-03', 0, 1)").unwrap();
        expr.resolve(&schema()).unwrap();
        assert!(expr.value(&row()).unwrap_err().contains("1 through 7"));
        assert!((1..=53).contains(&hop_week_of_year(Date::new(1, 1, 1).unwrap(), 1, 4)));
        assert!((1..=53).contains(&hop_week_of_year(Date::new(65535, 12, 31).unwrap(), 1, 4)));
    }

    #[test]
    #[ignore = "requires HOPPIN_WEEK_PROBE generated by WeekNumberProbe.java"]
    fn hop_week_year_matches_jdk_probe() {
        let path = std::env::var_os("HOPPIN_WEEK_PROBE").expect("set HOPPIN_WEEK_PROBE");
        let input = std::fs::read_to_string(path).unwrap();
        let mut count = 0;
        for line in input.lines() {
            let values: Vec<_> = line.split(',').collect();
            assert_eq!(values.len(), 4, "{line}");
            let date = parse_date(values[0]).unwrap();
            let first = values[1].parse().unwrap();
            let minimum = values[2].parse().unwrap();
            let expected: i64 = values[3].parse().unwrap();
            assert_eq!(hop_week_of_year(date, first, minimum), expected, "{line}");
            count += 1;
        }
        assert_eq!(count, 11760);
    }

    #[test]
    fn hop_date_diff_uses_signed_milliseconds_and_truncates_toward_zero() {
        let a = "'2026-01-02 00:00:00.900123'";
        let b = "'2026-01-01 23:59:59.400999'";
        for (unit, expected) in [("ms", 1500), ("s", 1), ("mn", 0), ("h", 0), ("d", 0)] {
            assert_eq!(
                calc(&format!("hop_date_diff({a}, {b}, '{unit}')")),
                Value::Int(expected)
            );
            assert_eq!(
                calc(&format!("hop_date_diff({b}, {a}, '{unit}')")),
                Value::Int(-expected)
            );
        }
        assert_eq!(
            calc("hop_date_diff('2026-01-03 00:00:00', '2026-01-01 23:59:59', 'd')"),
            Value::Int(1)
        );
        assert_eq!(
            calc("hop_date_diff('1969-12-31 23:59:59.999', '1970-01-01 00:00:00', 'ms')"),
            Value::Int(-1)
        );
        assert_eq!(calc("hop_date_diff('not-a-date', 空, 'ms')"), Value::Null);
        let mut expr = parse("hop_date_diff('1500-01-01', '1600-01-01', 'd')").unwrap();
        expr.resolve(&schema()).unwrap();
        assert!(expr.value(&row()).unwrap_err().contains("1582"));
    }

    #[test]
    fn dates() {
        let date = |y, m, d| Value::Date(Date::new(y, m, d).unwrap());
        assert_eq!(calc("year(日) * 100 + month(日)"), Value::Int(202401));
        assert_eq!(calc("add_months(日, 1)"), date(2024, 2, 29));
        assert_eq!(calc("add_months(日, -13)"), date(2022, 12, 31));
        assert_eq!(calc("add_days(日, 1)"), date(2024, 2, 1));
        assert_eq!(calc("add_days('2024/03/01', -1)"), date(2024, 2, 29));
        assert_eq!(calc("days_between('2024-01-01', 日)"), Value::Int(30));
        assert_eq!(calc("first_day(日)"), date(2024, 1, 1));
        assert_eq!(calc("last_day('2023-02-10')"), date(2023, 2, 28));
        assert_eq!(calc("day_of_week(日)"), Value::Int(3));
        assert_eq!(calc("week_of_year('2021-01-03')"), Value::Int(53));
        assert_eq!(calc("iso_week_year('2021-01-03')"), Value::Int(2020));
        assert_eq!(calc("iso_week_year('2019-12-30')"), Value::Int(2020));
        assert_eq!(calc("iso_week_year('2021-01-04')"), Value::Int(2021));
        assert_eq!(calc("iso_week_year(空)"), Value::Null);
        assert_eq!(calc("date_to_jde_julian('1900-01-01')"), Value::Int(1));
        assert_eq!(calc("date_to_jde_julian('1995-01-01')"), Value::Int(95001));
        assert_eq!(calc("date_to_jde_julian('2000-12-31')"), Value::Int(100366));
        assert_eq!(calc("jde_julian_to_date(100366)"), date(2000, 12, 31));
        assert_eq!(calc("jde_julian_to_date(109001)"), date(2009, 1, 1));
        assert_eq!(calc("jde_julian_to_date(1)"), date(1900, 1, 1));
        assert_eq!(calc("jde_julian_to_date(空)"), Value::Null);
        assert_eq!(calc("jde_julian_to_date('')"), Value::Null);
        for expression in [
            "date_to_jde_julian('1899-12-31')",
            "jde_julian_to_date(0)",
            "jde_julian_to_date(99366)",
            "jde_julian_to_date(366)",
            "jde_julian_to_date(100000)",
            "jde_julian_to_date(-1)",
            "jde_julian_to_date(100001.5)",
            "jde_julian_to_date(99999999999999999999.0)",
        ] {
            let mut parsed = parse(expression).unwrap();
            parsed.resolve(&schema()).unwrap();
            assert!(parsed.value(&row()).is_err(), "{expression}");
        }
        // 2026-12-18 is a Friday.
        assert_eq!(
            calc("workdays_between('2026-12-18', '2026-12-21')"),
            Value::Int(2)
        );
        assert_eq!(
            calc("workdays_between('2026-12-21', '2026-12-18')"),
            Value::Int(-2)
        );
        assert_eq!(
            calc("workdays_between('2026-12-19', '2026-12-20')"),
            Value::Int(0)
        );
        assert_eq!(
            calc("workdays_between('2026-12-01', '2026-12-31')"),
            Value::Int(23)
        );
        assert_eq!(
            calc("base64_encode('日本')"),
            Value::Text("5pel5pys".into())
        );
        assert_eq!(calc("base64_encode('ab')"), Value::Text("YWI=".into()));
        assert_eq!(calc("base64_decode('YWI')"), Value::Text("ab".into()));
        assert_eq!(
            calc("base64_decode(base64_encode('true'))"),
            Value::Text("true".into())
        );
        let mut x = parse("base64_decode('a*b')").unwrap();
        x.resolve(&schema()).unwrap();
        assert!(x.value(&row()).unwrap_err().contains("not Base64"));
        assert_eq!(calc("quarter(日)"), Value::Int(1));
        assert_eq!(calc("day_of_year('2024-12-31')"), Value::Int(366));
        assert_eq!(calc("format_date(日, 'yyyyMM')"), t("202401"));
        assert_eq!(calc("format_date(日, 'yyyy年M月d日')"), t("2024年1月31日"));
        assert_eq!(
            calc("to_date('31.01.2024', 'dd.MM.yyyy')"),
            date(2024, 1, 31)
        );
        assert_eq!(calc("to_date('令和6年1月31日')"), date(2024, 1, 31));
        assert_eq!(
            calc(
                "format_date(add_hours(to_timestamp('2024-01-31 23:30:00'), 1), 'yyyy-MM-dd HH:mm')"
            ),
            t("2024-02-01 00:30")
        );
    }

    #[test]
    fn errors() {
        let err = |e: &str| {
            let mut x = match parse(e) {
                Ok(x) => x,
                Err(err) => return err,
            };
            if let Err(err) = x.resolve(&schema()) {
                return err;
            }
            x.value(&row()).unwrap_err()
        };
        assert!(err("round()").contains("round() takes 1 to 2 arguments, not 0"));
        assert!(err("left('a')").contains("for example left(コード, 3)"));
        assert!(err("year(名)").contains("year(): column `名` is `　山田 太郎 `, not a date"));
        assert!(err("regex_replace(名, 空, '')").contains("must be text in quotes"));
        assert!(err("regex_match(名, '(')").contains("bad pattern"));
        assert!(err("format_date(日, 'yyyy-QQ')").contains("unknown letter `Q`"));
        assert!(err("to_date('2024-13-01', 'yyyy-MM-dd')").contains("does not match the pattern"));
        assert!(err("to_integer(1.5)").contains("not a whole number"));
        assert!(err("to_boolean('maybe')").contains("valid boolean"));
        assert!(err("to_float('not a number')").contains("valid float"));
    }
}
