//! Hop 2.17 Text File Input String conversion (default empty-string setting).
use hoppin_core::data::Value;

// Java Character.isWhitespace excludes non-breaking spaces, but includes
// the ASCII information separators U+001C..U+001F.
fn hop_space(c: char) -> bool {
    matches!(c, '\u{1c}'..='\u{1f}')
        || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// Unicode markers without case variants, plus ASCII, have unambiguous matching.
pub(super) fn supported_marker(marker: &str) -> bool {
    marker.chars().all(|c| {
        c.is_ascii()
            || (c.to_lowercase().eq(std::iter::once(c)) && c.to_uppercase().eq(std::iter::once(c)))
    })
}

// Java ignores case on UTF-16 strings; reject ambiguous cross-script case
// matches rather than silently treating a possible NULL as a data value.
fn padded_marker(value: &str, marker: &str) -> Result<bool, String> {
    if marker.is_empty() {
        return Ok(value.chars().all(|c| c == ' '));
    }
    if value.encode_utf16().count() < marker.encode_utf16().count() {
        return Ok(false);
    }
    let mut chars = value.chars();
    let mut ambiguous = false;
    for expected in marker.chars() {
        let Some(actual) = chars.next() else {
            return Ok(false);
        };
        if actual == expected {
            continue;
        }
        if actual.is_ascii() && expected.is_ascii() {
            if !actual.eq_ignore_ascii_case(&expected) {
                return Ok(false);
            }
        } else {
            let could_match = actual.to_lowercase().chain(actual.to_uppercase()).any(|c| {
                c == expected
                    || (c.is_ascii() && expected.is_ascii() && c.eq_ignore_ascii_case(&expected))
            }) || expected
                .to_lowercase()
                .chain(expected.to_uppercase())
                .any(|c| c == actual);
            if could_match {
                ambiguous = true;
            } else {
                return Ok(false);
            }
        }
    }
    if !chars.all(|c| c == ' ') {
        return Ok(false);
    }
    if ambiguous {
        return Err("TextFileInput NULL marker has an ambiguous Unicode case match".into());
    }
    Ok(true)
}

pub(super) fn convert(
    value: Value,
    marker: &str,
    default: &str,
    trim: &str,
) -> Result<Value, String> {
    let mut value = match value {
        // CsvFields uses NULL for a declared trailing column absent from the
        // input schema; Hop does not apply ifnull to a missing field.
        Value::Null => return Ok(Value::Null),
        Value::Text(v) if v.is_empty() || (!marker.is_empty() && v == marker) => None,
        Value::Text(v) => Some(v),
        _ => return Err("TextFileInput field must be a string".into()),
    };
    let matches_padded = if !default.is_empty() {
        match &value {
            Some(v) => padded_marker(v, marker)?,
            None => false,
        }
    } else {
        false
    };
    if !default.is_empty() && (value.is_none() || matches_padded) {
        value = Some(default.to_owned());
    }
    let Some(value) = value else {
        return Ok(Value::Null);
    };
    if (!marker.is_empty() && padded_marker(&value, marker)?)
        || (marker.is_empty() && value.chars().all(hop_space))
    {
        return Ok(Value::Text(String::new()));
    }
    let value = match trim {
        "none" => value.as_str(),
        "left" => value.trim_start_matches(hop_space),
        "right" => value.trim_end_matches(hop_space),
        "both" => value.trim_matches(hop_space),
        _ => return Err("TextFileInput has an invalid trim setting".into()),
    };
    Ok(Value::Text(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }
    #[test]
    fn hop_conversion_orders_null_default_padding_and_trim() {
        assert_eq!(convert(t(""), "NULL", "", "none").unwrap(), Value::Null);
        assert_eq!(convert(t("NULL"), "NULL", "", "none").unwrap(), Value::Null);
        assert_eq!(convert(t("null  "), "NULL", "", "none").unwrap(), t(""));
        assert_eq!(
            convert(t("null  "), "NULL", "default", "none").unwrap(),
            t("default")
        );
        assert_eq!(
            convert(t(""), "NULL", "default", "none").unwrap(),
            t("default")
        );
        assert_eq!(
            convert(t("  "), "", "default", "none").unwrap(),
            t("default")
        );
        assert_eq!(convert(t("\t"), "", "default", "none").unwrap(), t(""));
        assert_eq!(
            convert(t("  Tokyo  "), "", "", "left").unwrap(),
            t("Tokyo  ")
        );
        assert_eq!(
            convert(t("  Tokyo  "), "", "", "right").unwrap(),
            t("  Tokyo")
        );
        assert_eq!(convert(t("  Tokyo  "), "", "", "both").unwrap(), t("Tokyo"));
        assert_eq!(
            convert(t("\u{a0}Tokyo\u{a0}"), "", "", "both").unwrap(),
            t("\u{a0}Tokyo\u{a0}")
        );
        assert_eq!(convert(t("NULL"), "", "", "none").unwrap(), t("NULL"));
        assert!(convert(t("K"), "K", "", "none").is_err());
        assert!(convert(t("ſ"), "s", "", "none").is_err());
        assert_eq!(
            convert(t("KOTHER"), "KNULL", "", "none").unwrap(),
            t("KOTHER")
        );
        assert_eq!(convert(t("秘密"), "秘密", "", "none").unwrap(), Value::Null);
        assert_eq!(convert(t("秘密  "), "秘密", "", "none").unwrap(), t(""));
        assert!(!supported_marker("Ä"));
    }
}
