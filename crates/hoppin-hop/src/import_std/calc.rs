//! Calculator and Formula.

use super::*;
use crate::import::HopTypes;

/// One Calculator calculation as an expression.
pub(super) fn calculation(
    c: &Element,
    types: &HopTypes,
) -> Result<Option<(String, String)>, String> {
    let name = txt(c, "field_name").ok_or("a calculation without a field name")?;
    let ty = txt(c, "calc_type").unwrap_or("NONE");
    let expected = match ty {
        "WEEK_OF_YEAR"
        | "YEAR_OF_DATE_ISO8601"
        | "DATE_TO_JDE_JULIAN"
        | "DATE_DIFF"
        | "DATE_DIFF_HR"
        | "DATE_DIFF_MN"
        | "DATE_DIFF_SEC"
        | "DATE_DIFF_MSEC" => Some("Integer"),
        "JDE_JULIAN_TO_DATE" => Some("Date"),
        _ => None,
    };
    if let (Some(expected), Some(actual)) = (expected, txt(c, "value_type"))
        && actual != expected
        && actual != "None"
    {
        return Err(format!(
            "calculation `{name}` ({ty}): output type `{actual}` is not supported; expected `{expected}`"
        ));
    }
    let declared = |f: Option<&str>| f.and_then(|f| types.get(f)).map(String::as_str);
    let arg = |k: &str| -> Result<String, String> {
        txt(c, k)
            .map(column)
            .ok_or_else(|| format!("calculation `{name}` ({ty}) needs {k}"))
    };
    let (a, cc) = (|| arg("field_a"), || arg("field_c"));
    // Hop works in the first field's type: a Number added to, taken from or
    // multiplied with an Integer is rounded first.
    let b = || -> Result<String, String> {
        let b = arg("field_b")?;
        Ok(
            if matches!(ty, "ADD" | "SUBTRACT" | "MULTIPLY")
                && declared(txt(c, "field_a")) == Some("Integer")
                && matches!(declared(txt(c, "field_b")), Some("Number" | "BigNumber"))
            {
                format!("hop_to_integer({b})")
            } else {
                b
            },
        )
    };
    let f1 = |f: &str| -> Result<String, String> { Ok(format!("{f}({})", a()?)) };
    let f2 = |f: &str| -> Result<String, String> { Ok(format!("{f}({}, {})", a()?, b()?)) };
    let strip =
        |re: &str| -> Result<String, String> { Ok(format!("regex_replace({}, '{re}', '')", a()?)) };
    let expr = match ty {
        "NONE" => return Ok(None),
        // The constant as written: spaces count (" - ").
        "CONSTANT" => literal(
            c.child("field_a").map_or("", |f| f.text.as_str()),
            txt(c, "value_type").unwrap_or("String"),
        ),
        "COPY_OF_FIELD" | "COPY_FIELD" => {
            let source = declared(txt(c, "field_a"));
            match source {
                // A date or BigNumber copied into a String is written as
                // Hop writes it without a mask.
                Some("Date" | "Timestamp") if txt(c, "value_type") == Some("String") => {
                    format!("hop_to_string({}, 'yyyy/MM/dd HH:mm:ss.SSS')", a()?)
                }
                Some("BigNumber") if txt(c, "value_type") == Some("String") => {
                    format!("hop_to_string({}, '0.0###################')", a()?)
                }
                _ => a()?,
            }
        }
        // Hop adds texts by joining them.
        "ADD" if txt(c, "value_type") == Some("String") => {
            let (a, b) = (a()?, b()?);
            format!(
                "if(hop_empty_to_null({a}) is null or hop_empty_to_null({b}) is null, null, \
                 concat({a}, {b}))"
            )
        }
        "ADD" => format!("{} + {}", a()?, b()?),
        // Hop subtracts two dates into milliseconds.
        "SUBTRACT"
            if ["field_a", "field_b"]
                .iter()
                .all(|k| matches!(declared(txt(c, k)), Some("Date" | "Timestamp"))) =>
        {
            format!("hop_date_diff({}, {}, 'ms')", a()?, b()?)
        }
        "SUBTRACT" => format!("{} - {}", a()?, b()?),
        "MULTIPLY" => format!("{} * {}", a()?, b()?),
        // A Number result stays a Number when both inputs are whole.
        "DIVIDE" if txt(c, "value_type") == Some("Number") => {
            format!("to_float(hop_divide({}, {}))", a()?, b()?)
        }
        "DIVIDE" => format!("hop_divide({}, {})", a()?, b()?),
        "SQUARE" => format!("{} * {}", a()?, a()?),
        // The root of an Integer is rounded to an Integer.
        "SQUARE_ROOT" if declared(txt(c, "field_a")) == Some("Integer") => {
            let root = format!("round(power({}, 0.5), 0)", a()?);
            if txt(c, "value_type") == Some("Integer") {
                format!("to_integer({root})")
            } else {
                root
            }
        }
        "SQUARE_ROOT" => format!("power({}, 0.5)", a()?),
        "PERCENT_1" => format!("hop_divide(100 * {}, {})", a()?, b()?),
        "PERCENT_2" => format!("{a} - hop_divide({a} * {}, 100)", b()?, a = a()?),
        "PERCENT_3" => format!("{a} + hop_divide({a} * {}, 100)", b()?, a = a()?),
        "COMBINATION_1" => format!("{} + {} * {}", a()?, b()?, cc()?),
        "ADD3" => format!("{} + {} + {}", a()?, b()?, cc()?),
        "ROUND_1" | "ROUND_2" | "ROUND_STD_1" | "ROUND_STD_2" => {
            let rounded = match ty {
                "ROUND_1" => f1("hop_round")?,
                "ROUND_2" => f2("hop_round")?,
                "ROUND_STD_1" => f1("round")?,
                _ => f2("round")?,
            };
            if txt(c, "value_type") == Some("Integer") {
                format!("to_integer({rounded})")
            } else {
                rounded
            }
        }
        "CEIL" | "FLOOR" => {
            let rounded = f1(if ty == "CEIL" { "ceil" } else { "floor" })?;
            if txt(c, "value_type") == Some("Integer") {
                format!("to_integer({rounded})")
            } else {
                rounded
            }
        }
        "ABS" => f1("abs")?,
        "REMAINDER" => f2("mod")?,
        // Hop writes a true/false value put into a String as Y or N.
        "NVL" if txt(c, "value_type") == Some("String") => {
            let text = |k: &str, v: String| {
                if declared(txt(c, k)) == Some("Boolean") {
                    format!("if({v} is null, null, if({v}, 'Y', 'N'))")
                } else {
                    v
                }
            };
            format!(
                "coalesce({}, {})",
                text("field_a", a()?),
                text("field_b", b()?)
            )
        }
        "NVL" => f2("coalesce")?,
        "ADD_DAYS" => f2("add_days")?,
        "ADD_MONTHS" => f2("add_months")?,
        "ADD_HOURS" => f2("add_hours")?,
        "ADD_MINUTES" => f2("add_minutes")?,
        "ADD_SECONDS" => f2("add_seconds")?,
        "YEAR_OF_DATE" => f1("year")?,
        "YEAR_OF_DATE_ISO8601" => f1("iso_week_year")?,
        "DATE_TO_JDE_JULIAN" => f1("date_to_jde_julian")?,
        "JDE_JULIAN_TO_DATE" => f1("jde_julian_to_date")?,
        "MONTH_OF_DATE" => f1("month")?,
        "DAY_OF_MONTH" => f1("day")?,
        "DAY_OF_YEAR" => f1("day_of_year")?,
        // Hop counts Sunday = 1 … Saturday = 7.
        "DAY_OF_WEEK" => format!("day_of_week({}) % 7 + 1", a()?),
        "WEEK_OF_YEAR_ISO8601" => f1("week_of_year")?,
        "WEEK_OF_YEAR" => format!(
            "hop_week_of_year({}, ${{HOPPIN_HOP_WEEK_FIRST_DAY:-7}}, ${{HOPPIN_HOP_WEEK_MIN_DAYS:-1}})",
            a()?
        ),
        "QUARTER_OF_DATE" => f1("quarter")?,
        "HOUR_OF_DAY" => f1("hour")?,
        "MINUTE_OF_HOUR" => f1("minute")?,
        "SECOND_OF_MINUTE" => f1("second")?,
        "FIRST_DAY_OF_MONTH" => f1("first_day")?,
        "LAST_DAY_OF_MONTH" => f1("last_day")?,
        "REMOVE_TIME_FROM_DATE" => f1("to_date")?,
        // Hop uses wall-clock millisecond differences and truncates towards zero.
        "DATE_DIFF" | "DATE_DIFF_HR" | "DATE_DIFF_MN" | "DATE_DIFF_SEC" | "DATE_DIFF_MSEC" => {
            let unit = match ty {
                "DATE_DIFF" => "d",
                "DATE_DIFF_HR" => "h",
                "DATE_DIFF_MN" => "mn",
                "DATE_DIFF_SEC" => "s",
                _ => "ms",
            };
            format!("hop_date_diff({}, {}, '{unit}')", a()?, b()?)
        }
        // Hop: Monday to Friday from B to A, both counted.
        "DATE_WORKING_DIFF" => format!("hop_working_diff({}, {})", a()?, b()?),
        "BASE64_ENCODE" => format!("regex_replace(base64_encode({}), '=+$', '')", a()?),
        "BASE64_ENCODE_PADDED" => f1("base64_encode")?,
        "BASE64_DECODE" => {
            let decoded = f1("base64_decode")?;
            match txt(c, "value_type").unwrap_or("String") {
                "String" => decoded,
                "Boolean" => format!("to_boolean({decoded})"),
                "Integer" => format!("to_integer({decoded})"),
                "Number" => format!("to_float({decoded})"),
                other => {
                    return Err(format!(
                        "calculation `{name}`: Base64 decoded type `{other}` is not supported yet"
                    ));
                }
            }
        }
        "INIT_CAP" => f1("hop_init_cap")?,
        "UPPER_CASE" => f1("upper")?,
        "LOWER_CASE" => f1("lower")?,
        "STRING_LEN" => {
            // Hop gives 0 for an empty value.
            format!("hop_js_length(coalesce(to_text({}), ''))", a()?)
        }
        "GET_ONLY_DIGITS" => format!("regex_replace({}, '\\P{{Nd}}', '')", a()?),
        "REMOVE_DIGITS" => format!("regex_replace({}, '\\p{{Nd}}', '')", a()?),
        "REMOVE_CR" => strip(r"\r")?,
        "REMOVE_LF" => strip(r"\n")?,
        "REMOVE_CRLF" => strip(r"[\r\n]")?,
        "REMOVE_TAB" => strip(r"\t")?,
        other => {
            return Err(format!(
                "calculation `{name}`: {other} is not supported yet"
            ));
        }
    };
    // The rounding above must not turn a Number result into a whole one.
    let expr = if (matches!(ty, "ADD" | "SUBTRACT" | "MULTIPLY")
        && declared(txt(c, "field_a")) == Some("Integer")
        || matches!(ty, "PERCENT_1" | "PERCENT_2" | "PERCENT_3"))
        && txt(c, "value_type") == Some("Number")
    {
        format!("to_float({expr})")
    } else {
        expr
    };
    Ok(Some((name.to_string(), expr)))
}

pub(crate) fn calculator(
    s: &Step,
    notes: &mut Vec<String>,
    types: &HopTypes,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut columns = Vec::new();
    let mut temporary = Vec::new();
    for c in e.children_named("calculation") {
        if let Some((name, expr)) = calculation(c, types)? {
            if flag(c, "remove") {
                temporary.push(name.clone());
            }
            columns.push((name, expr));
        }
    }
    if columns.is_empty() {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    if e.children_named("calculation").any(|c| {
        txt(c, "calc_type") == Some("BASE64_DECODE")
            && matches!(txt(c, "value_type"), Some("Boolean" | "Integer" | "Number"))
    }) {
        notes.push(format!("{}: decoded values use Hoppin's type conversions; check locale-specific formats and invalid values against Hop", s.name));
    }
    if e.children_named("calculation").any(|c| {
        matches!(
            txt(c, "calc_type"),
            Some("DATE_TO_JDE_JULIAN" | "JDE_JULIAN_TO_DATE")
        )
    }) {
        notes.push(format!("{}: JDE dates use Hoppin's date range (1900–65535) and whole-number input; Hop accepts a wider range, may convert fractional inputs differently, and uses the local time zone", s.name));
    }
    if e.children_named("calculation").any(|c| {
        matches!(
            txt(c, "calc_type"),
            Some(
                "DATE_DIFF" | "DATE_DIFF_HR" | "DATE_DIFF_MN" | "DATE_DIFF_SEC" | "DATE_DIFF_MSEC"
            )
        )
    }) {
        notes.push(format!("{}: date differences use millisecond-precision local wall-clock values without a time zone; verify Hop's time zone and DST handling. Dates before 1582-10-15 are rejected", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "calc_type") == Some("WEEK_OF_YEAR"))
    {
        notes.push(format!("{}: Hop week numbering depends on the Java locale. Defaults are Sunday/1 day; set HOPPIN_HOP_WEEK_FIRST_DAY (Monday=1, Sunday=7) and HOPPIN_HOP_WEEK_MIN_DAYS to match Hop. Historical calendar and time zone may differ", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "calc_type") == Some("YEAR_OF_DATE_ISO8601"))
    {
        notes.push(format!("{}: ISO week-year uses the proleptic Gregorian calendar; Hop's historical calendar and time zone may differ", s.name));
    }
    if e.children_named("calculation")
        .any(|c| txt(c, "conversion_mask").is_some())
    {
        notes.push(format!(
            "{}: conversion masks are not applied; format values with format_date() or a cast step",
            s.name
        ));
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc { columns },
        note: None,
    }];
    if !temporary.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "temporary fields"),
            kind: StepKind::Remove { columns: temporary },
            note: None,
        });
    }
    Ok(out)
}

/// Formula: each formula becomes a `calc` column (see [`crate::formula`]);
/// one step per formula, so a formula can use the fields made before it.
pub(super) fn formula(s: &Step) -> Result<Vec<StepDef>, String> {
    let list = s
        .element
        .child("formulas")
        .map(|f| f.children_named("formula").collect::<Vec<_>>())
        .unwrap_or_default();
    let mut columns = Vec::new();
    // A formula that replaces a field is still named by its own field name
    // in the formulas after it.
    let mut aliases: Vec<(String, String)> = Vec::new();
    for f in list {
        let name = txt(f, "field_name").ok_or("a formula without a field name")?;
        let target = txt(f, "replace_field").unwrap_or(name);
        let mut src = f.text_of("formula").unwrap_or("").trim().to_string();
        for (from, to) in &aliases {
            src = src.replace(&format!("[{from}]"), &format!("[{to}]"));
        }
        if target != name {
            aliases.push((name.to_string(), target.to_string()));
        }
        let src = src.as_str();
        let set_na = txt(f, "set_na").is_some_and(|v| v.eq_ignore_ascii_case("Y"));
        let mut expr = crate::formula::translate_with_na(src, set_na)
            .map_err(|e| format!("formula of `{target}` ({src}): {e}"))?;
        // A date as a Number or Integer result is its spreadsheet day number.
        if matches!(txt(f, "value_type"), Some("1" | "5"))
            && hoppin_engine::expr::parse(&expr)
                .is_ok_and(|e| e.data_type() == hoppin_core::data::DataType::Date)
        {
            expr = format!("days_between(make_date(1899, 12, 30), {expr})");
        }
        // Hop converts numeric formula results to Integer with Java's
        // Math.round (ties toward positive infinity), rather than truncation.
        if txt(f, "value_type") == Some("5") {
            expr = format!("to_integer(floor(({expr}) + 0.5))");
        }
        // A Number result is a floating-point value, even when the formula
        // works on whole numbers.
        if txt(f, "value_type") == Some("1")
            && !hoppin_engine::expr::parse(&expr).is_ok_and(|e| {
                matches!(
                    e.data_type(),
                    hoppin_core::data::DataType::Boolean | hoppin_core::data::DataType::String
                )
            })
        {
            expr = format!("to_float({expr})");
        }
        // Hop Date and Timestamp outputs both carry a time; represent a
        // statically known date at midnight so comparisons use the same type.
        if matches!(txt(f, "value_type"), Some("3" | "9"))
            && hoppin_engine::expr::parse(&expr)
                .is_ok_and(|e| e.data_type() == hoppin_core::data::DataType::Date)
        {
            expr = format!("to_timestamp({expr})");
        }
        columns.push((target.to_string(), expr));
    }
    if columns.is_empty() {
        // Hop passes the rows through.
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    let one = columns.len() == 1;
    Ok(columns
        .into_iter()
        .enumerate()
        .map(|(i, c)| StepDef {
            name: if one || i == 0 {
                s.name.clone()
            } else {
                named(&s.name, &(i + 1).to_string())
            },
            kind: StepKind::Calc { columns: vec![c] },
            note: None,
        })
        .collect())
}
