//! Hop's number masks: the part of Java's `DecimalFormat` made of `#`, `0`,
//! `,` and one decimal point, rounding half to even.

use hoppin_core::data::Value;

#[derive(Debug, PartialEq)]
pub(crate) struct Pattern {
    min_integer: usize,
    min_fraction: usize,
    max_fraction: usize,
    /// Digits between grouping separators; 0 means none.
    group: usize,
}

/// Whether [`parse`] reads this mask.
pub fn supports(mask: &str) -> bool {
    parse(mask).is_some()
}

pub(crate) fn parse(mask: &str) -> Option<Pattern> {
    let (integer, fraction) = match mask.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (mask, None),
    };
    let fraction_text = fraction.unwrap_or("");
    let zeros = fraction_text.chars().take_while(|&c| c == '0').count();
    if !integer.chars().all(|c| matches!(c, '#' | '0' | ','))
        || !fraction_text[zeros..].chars().all(|c| c == '#')
        || fraction_text.len() > 340
        || integer.ends_with(',')
    {
        return None;
    }
    let digits: String = integer.chars().filter(|&c| c != ',').collect();
    // `0` never comes before `#` in the integer part.
    if digits.is_empty() || digits.trim_start_matches('#').contains('#') {
        return None;
    }
    let mut min_integer = digits.chars().filter(|&c| c == '0').count();
    // As in Java, a mask with no `0` at all still writes a units digit.
    if min_integer == 0 && zeros == 0 && fraction.is_some() {
        min_integer = 1;
    }
    Some(Pattern {
        min_integer,
        min_fraction: zeros,
        max_fraction: fraction_text.len(),
        group: integer.rfind(',').map_or(0, |i| integer.len() - i - 1),
    })
}

/// `None` when the value is not a number.
pub(crate) fn format(value: &Value, p: &Pattern, decimal: &str, group: &str) -> Option<String> {
    let (negative, integer, mut fraction) = match value {
        Value::Int(i) => (*i < 0, i.unsigned_abs().to_string(), String::new()),
        // Java writes the shortest digits that read back as the number when
        // the mask keeps them all, and otherwise rounds the exact binary
        // value half to even, as Rust does.
        Value::Float(f) if f.is_finite() => {
            let shortest = f.abs().to_string();
            let text = if shortest.split_once('.').map_or(0, |(_, d)| d.len()) <= p.max_fraction {
                shortest
            } else {
                format!("{:.*}", p.max_fraction, f.abs())
            };
            let (i, d) = text.split_once('.').unwrap_or((&text, ""));
            (f.is_sign_negative(), i.to_string(), d.to_string())
        }
        Value::Decimal(d) => {
            let (negative, digits) = match d.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, d.as_str()),
            };
            let (i, f) = round(digits, p.max_fraction);
            (negative, i, f)
        }
        _ => return None,
    };
    while fraction.len() > p.min_fraction && fraction.ends_with('0') {
        fraction.pop();
    }
    while fraction.len() < p.min_fraction {
        fraction.push('0');
    }
    let mut integer = integer.trim_start_matches('0').to_string();
    while integer.len() < p.min_integer {
        integer.insert(0, '0');
    }
    // Java writes `0` rather than nothing (`#`, `#,###`).
    if integer.is_empty() && fraction.is_empty() {
        integer.push('0');
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    for (i, c) in integer.chars().enumerate() {
        if i > 0 && p.group > 0 && (integer.len() - i) % p.group == 0 {
            out.push_str(group);
        }
        out.push(c);
    }
    if !fraction.is_empty() {
        out.push_str(decimal);
        out.push_str(&fraction);
    }
    Some(out)
}

/// An unsigned decimal string rounded half to even, as (integer, fraction).
fn round(digits: &str, places: usize) -> (String, String) {
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if fraction.len() <= places {
        return (integer.to_string(), fraction.to_string());
    }
    let (keep, rest) = fraction.split_at(places);
    let mut all: Vec<u8> = integer.bytes().chain(keep.bytes()).collect();
    let first = rest.as_bytes()[0];
    let tail = rest.bytes().skip(1).any(|b| b != b'0');
    let odd = all.last().is_some_and(|d| (d - b'0') % 2 == 1);
    if first > b'5' || (first == b'5' && (tail || odd)) {
        let mut at = all.len();
        loop {
            if at == 0 {
                all.insert(0, b'1');
                break;
            }
            at -= 1;
            if all[at] == b'9' {
                all[at] = b'0';
            } else {
                all[at] += 1;
                break;
            }
        }
    }
    let split = all.len() - places;
    let text = String::from_utf8(all).expect("digits");
    (text[..split].to_string(), text[split..].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_java_decimal_format() {
        let run =
            |mask: &str, value: Value| format(&value, &parse(mask).unwrap(), ".", ",").unwrap();
        let d = |s: &str| Value::Decimal(s.into());
        assert_eq!(run("0.00", d("1234.5")), "1234.50");
        assert_eq!(run("#,##0.00", d("-1234567.005")), "-1,234,567.00");
        assert_eq!(run("#,##0.00", d("999.995")), "1,000.00");
        assert_eq!(run("0.0#", d("2")), "2.0");
        assert_eq!(run("0.0#", d("2.345")), "2.34");
        assert_eq!(run("#.##", d("0.5")), "0.5");
        assert_eq!(run("#.00", d("0.5")), ".50");
        assert_eq!(run("#,###", Value::Int(1234567)), "1,234,567");
        assert_eq!(run("#", Value::Int(0)), "0");
        assert_eq!(run("#", d("-0.005")), "-0");
        assert_eq!(
            run("0.0#########", Value::Float(1234567.891)),
            "1234567.891"
        );
        assert_eq!(run("000000", Value::Int(-42)), "-000042");
        assert_eq!(run("0.00", d("-0.001")), "-0.00");
        // 2.675 is below the half in binary.
        assert_eq!(run("0.00", Value::Float(2.675)), "2.67");
        assert_eq!(run("0.################", Value::Float(0.1)), "0.1");
        for mask in ["0.00%", "#0#", "$0", "0;(0)", "0E0", "0.#0", ".00"] {
            assert_eq!(parse(mask), None, "{mask}");
        }
    }
}
