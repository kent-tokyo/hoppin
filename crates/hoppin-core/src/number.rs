//! Numbers as business files write them: `1,234`, `(1,234)`, `▲1,234`,
//! `△500`, `¥1,234`, `1234-`. Parsed to exact decimal text, never to
//! floating point.

/// Normalizes a formatted number to plain decimal text (`-1234.50`), or
/// `None` if `s` is not a number. Accepts:
///
/// - thousands separators in groups of three (`1,234,567.89`)
/// - negatives as `-1`, `(1)` (accounting), `▲1` / `△1` (Japanese
///   accounting), `1-` (trailing minus)
/// - a leading currency sign `¥` `￥` `$` `€` `£` `₩` `元` (after the sign)
///
/// Leading zeros (`007`) are rejected so codes stay text.
pub fn parse_number(s: &str) -> Option<String> {
    let mut t = s.trim();
    let mut negative = false;
    if let Some(inner) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        negative = true;
        t = inner.trim();
    } else if let Some(rest) = t.strip_prefix(['-', '▲', '△', '−']) {
        negative = true;
        t = rest.trim_start();
    } else if let Some(rest) = t.strip_prefix('+') {
        t = rest;
    } else if let Some(rest) = t.strip_suffix('-') {
        negative = true;
        t = rest;
    }
    t = t
        .strip_prefix(['¥', '￥', '$', '€', '£', '₩', '元'])
        .map_or(t, str::trim_start);
    let (int, frac) = match t.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (t, None),
    };
    let int = if int.contains(',') {
        let mut groups = int.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 {
            return None;
        }
        let rest: Vec<&str> = groups.collect();
        if rest.iter().any(|g| g.len() != 3) {
            return None;
        }
        let mut joined = first.to_string();
        rest.iter().for_each(|g| joined.push_str(g));
        joined
    } else {
        int.to_string()
    };
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if int.len() > 1 && int.starts_with('0') {
        return None;
    }
    let mut out = String::with_capacity(int.len() + 4);
    let zero = int.bytes().all(|b| b == b'0') && frac.is_none_or(|f| f.bytes().all(|b| b == b'0'));
    if negative && !zero {
        out.push('-');
    }
    out.push_str(&int);
    if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.push('.');
        out.push_str(f);
    }
    Some(out)
}

/// Whether `s` is written in a business format that [`parse_number`]
/// changes (separators, accounting negatives, currency), as opposed to a
/// plain number.
pub fn is_formatted(s: &str) -> bool {
    let t = s.trim();
    parse_number(t).is_some_and(|n| n != t.strip_prefix('+').unwrap_or(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        for (input, want) in [
            ("1234", "1234"),
            ("1,234", "1234"),
            ("1,234,567.89", "1234567.89"),
            ("-1,234", "-1234"),
            ("(1,234)", "-1234"),
            ("▲1,234", "-1234"),
            ("△ 500", "-500"),
            ("1234-", "-1234"),
            ("¥1,234", "1234"),
            ("￥1,234", "1234"),
            ("-$12.50", "-12.50"),
            ("+3", "3"),
            ("0", "0"),
            ("-0", "0"),
            ("0.5", "0.5"),
        ] {
            assert_eq!(parse_number(input).as_deref(), Some(want), "{input}");
        }
        for bad in [
            "",
            "abc",
            "1,23",
            "12,3456",
            ",123",
            "007",
            "1.",
            "1.2.3",
            "1e5",
            "１２３",
            "1,234 円",
            "()",
        ] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn formatted() {
        assert!(!is_formatted("1234"));
        assert!(!is_formatted("-12.5"));
        assert!(is_formatted("1,234"));
        assert!(is_formatted("▲5"));
        assert!(is_formatted("(5)"));
    }
}
