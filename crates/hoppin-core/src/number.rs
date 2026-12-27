//! Numbers as business files write them: `1,234`, `(1,234)`, `▲1,234`,
//! `△500`, `¥1,234`, `1234-`, and with a decimal comma as most of Europe
//! writes them: `1.234,56`, `1 234,56`, `1 234,56 Ft`. Parsed to exact
//! decimal text, never to floating point.

use std::borrow::Cow;

use std::fmt;
use std::str::FromStr;

/// The character between the whole part and the fraction of a number.
///
/// Never guessed from the data: `1.234` is one thousand two hundred
/// thirty-four with a decimal comma and one point two three four with a
/// decimal point, so the format is given by the user (`--decimal comma`,
/// `--locale hu`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DecimalMark {
    /// `1,234.56` (Japan, China, Korea, the US, the UK). The default.
    #[default]
    Point,
    /// `1.234,56` / `1 234,56` (Hungary, Germany, France, Poland, Russia
    /// and most of continental Europe).
    Comma,
}

impl fmt::Display for DecimalMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DecimalMark::Point => "point",
            DecimalMark::Comma => "comma",
        })
    }
}

impl FromStr for DecimalMark {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "point" | "dot" | "period" | "." => Ok(DecimalMark::Point),
            "comma" | "," => Ok(DecimalMark::Comma),
            _ => Err(format!("decimal mark must be point or comma, not `{s}`")),
        }
    }
}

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
    parse_number_with(s, DecimalMark::Point)
}

/// A number that starts at its decimal point (`.5`, `-.5`), as Oracle and
/// others write fractions, with the zero put in. Only for explicit
/// conversions: type detection keeps such values as text.
pub fn parse_leading_point(s: &str) -> Option<String> {
    let t = s.trim();
    let (sign, digits) = match t.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", t.strip_prefix('+').unwrap_or(t)),
    };
    let fraction = digits.strip_prefix('.')?;
    if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let zero = fraction.bytes().all(|b| b == b'0');
    Some(format!("{}0.{fraction}", if zero { "" } else { sign }))
}

/// [`parse_number`] that borrows `s` when it is already a plain number
/// (most data), so it is not copied.
pub fn parse_number_cow(s: &str) -> Option<Cow<'_, str>> {
    if is_plain_number(s) {
        return Some(Cow::Borrowed(s));
    }
    parse_number(s).map(Cow::Owned)
}

/// `-?digits(.digits)?` without a leading zero or a negative zero: what
/// [`parse_number`] returns unchanged.
fn is_plain_number(s: &str) -> bool {
    let digits = s.strip_prefix('-').unwrap_or(s);
    // A plain loop: `str::split_once` costs more to set up than to run on
    // a number's few bytes.
    let (int, frac) = match digits.bytes().position(|b| b == b'.') {
        Some(at) => (&digits[..at], Some(&digits[at + 1..])),
        None => (digits, None),
    };
    let all = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    all(int)
        && !(int.len() > 1 && int.starts_with('0'))
        && frac.is_none_or(all)
        && !(digits.len() < s.len() && digits.bytes().all(|b| b == b'0' || b == b'.'))
}

/// Currency written after the amount with a decimal comma (`1 234,56 €`,
/// `1 234 Ft`).
const TRAILING_CURRENCY: [&str; 9] = ["€", "EUR", "Ft", "HUF", "zł", "PLN", "Kč", "CZK", "lei"];

/// Like [`parse_number`], for numbers written with `mark`.
///
/// With [`DecimalMark::Comma`], the comma is the decimal mark and the
/// thousands separator is `.`, a space, a no-break space (U+00A0, U+202F)
/// or `'` (one kind per number, in groups of three): `1.234.567,89`,
/// `1 234,5`, `-1.234`, `(1.234,50)`. A currency may also follow the
/// amount (`1 234,56 €`, `12 500 Ft`). `1.5` and `1,234.56` are not
/// numbers in this format.
pub fn parse_number_with(s: &str, mark: DecimalMark) -> Option<String> {
    let (decimal, group) = match mark {
        DecimalMark::Point => ('.', ','),
        DecimalMark::Comma => (',', '.'),
    };
    // Fast rejection of dates, codes and names: every ASCII character of a
    // number is a digit, a separator, a sign, a parenthesis, `$` or
    // whitespace; any other one would end up in the digits and fail below.
    if mark == DecimalMark::Point
        && s.bytes().any(|b| {
        b.is_ascii()
            && !matches!(b, b'0'..=b'9' | b',' | b'.' | b'-' | b'+' | b'(' | b')' | b'$' | b'\t'..=b'\r' | b' ')
        })
    {
        return None;
    }
    let mut t = s.trim();
    if mark == DecimalMark::Comma {
        for c in TRAILING_CURRENCY {
            if let Some(rest) = t.strip_suffix(c) {
                t = rest.trim_end();
                break;
            }
        }
    }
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
    let (int, frac) = match t.split_once(decimal) {
        Some((i, f)) => (i, Some(f)),
        None => (t, None),
    };
    // Check before allocating: most values that reach here (dates, codes,
    // names) are not numbers.
    let separator = if mark == DecimalMark::Comma {
        int.chars()
            .find(|c| matches!(c, '.' | ' ' | '\u{A0}' | '\u{202F}' | '\''))
    } else {
        int.contains(group).then_some(group)
    };
    let joined;
    let int: &str = if let Some(sep) = separator {
        let mut groups = int.split(sep);
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 {
            return None;
        }
        let rest: Vec<&str> = groups.collect();
        if rest.iter().any(|g| g.len() != 3) {
            return None;
        }
        let mut j = first.to_string();
        rest.iter().for_each(|g| j.push_str(g));
        joined = j;
        &joined
    } else {
        int
    };
    if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if int.len() > 1 && int.starts_with('0') {
        return None;
    }
    if let Some(f) = frac
        && (f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut out = String::with_capacity(int.len() + 4);
    let zero = int.bytes().all(|b| b == b'0') && frac.is_none_or(|f| f.bytes().all(|b| b == b'0'));
    if negative && !zero {
        out.push('-');
    }
    out.push_str(int);
    if let Some(f) = frac {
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

/// Exact total of plain decimal numbers (`-1234.50`, as [`parse_number`]
/// returns them), for reconciling a load against its source files.
///
/// Kept as a scaled 128-bit integer: about 38 significant digits, far more
/// than any `DECIMAL` amount column. Overflow is an error, never a rounded
/// result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecimalTotal {
    units: i128,
    scale: u32,
    count: u64,
}

/// Most digits after the point a [`DecimalTotal`] keeps.
const MAX_SCALE: u32 = 30;

impl DecimalTotal {
    pub fn new() -> DecimalTotal {
        DecimalTotal::default()
    }

    /// Add a plain decimal (`-12.50`, `1234`). Errors on other text and on
    /// overflow.
    pub fn add(&mut self, plain: &str) -> Result<(), String> {
        let (negative, digits) = match plain.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, plain),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        let frac = frac.trim_end_matches('0');
        if int.is_empty()
            || !int.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("{plain:?} is not a plain decimal number"));
        }
        let scale = frac.len() as u32;
        if scale > MAX_SCALE {
            return Err(format!(
                "{plain:?} has more than {MAX_SCALE} decimal places"
            ));
        }
        let overflow = || format!("the total overflows at {plain:?}");
        if scale > self.scale {
            self.units = self
                .units
                .checked_mul(10i128.pow(scale - self.scale))
                .ok_or_else(overflow)?;
            self.scale = scale;
        }
        let mut n: i128 = 0;
        for b in int.bytes().chain(frac.bytes()) {
            n = n
                .checked_mul(10)
                .and_then(|n| n.checked_add(i128::from(b - b'0')))
                .ok_or_else(overflow)?;
        }
        n = n
            .checked_mul(10i128.pow(self.scale - scale))
            .ok_or_else(overflow)?;
        if negative {
            n = -n;
        }
        self.units = self.units.checked_add(n).ok_or_else(overflow)?;
        self.count += 1;
        Ok(())
    }

    /// Numbers added so far.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// The total as plain decimal text (`-233.5`), or `None` if nothing was
    /// added (SQL's `SUM` of no values is `NULL`).
    pub fn total(&self) -> Option<String> {
        if self.count == 0 {
            return None;
        }
        let digits = self.units.unsigned_abs().to_string();
        let scale = self.scale as usize;
        let mut out = String::new();
        if self.units < 0 {
            out.push('-');
        }
        if scale == 0 {
            out.push_str(&digits);
        } else {
            let padded = format!("{digits:0>width$}", width = scale + 1);
            let (i, f) = padded.split_at(padded.len() - scale);
            out.push_str(i);
            out.push('.');
            out.push_str(f);
        }
        Some(out)
    }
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
    fn totals() {
        let mut t = DecimalTotal::new();
        assert_eq!(t.total(), None);
        for v in ["1234.00", "-234", "0.09", "-34.55"] {
            t.add(v).unwrap();
        }
        assert_eq!(t.total().as_deref(), Some("965.54"));
        assert_eq!(t.count(), 4);
        let mut t = DecimalTotal::new();
        t.add("-0.5").unwrap();
        assert_eq!(t.total().as_deref(), Some("-0.5"));
        t.add("0.5").unwrap();
        assert_eq!(t.total().as_deref(), Some("0.0"));
        let mut t = DecimalTotal::new();
        t.add("99999999999999999999999999999999999999").unwrap();
        assert!(t.add("99999999999999999999999999999999999999").is_err());
        assert!(DecimalTotal::new().add("1,234").is_err());
        assert!(DecimalTotal::new().add("").is_err());
    }

    #[test]
    fn formatted() {
        assert!(!is_formatted("1234"));
        assert!(!is_formatted("-12.5"));
        assert!(is_formatted("1,234"));
        assert!(is_formatted("▲5"));
        assert!(is_formatted("(5)"));
    }

    #[test]
    fn decimal_comma() {
        let c = |s: &str| parse_number_with(s, DecimalMark::Comma);
        assert_eq!(c("1.234,56").as_deref(), Some("1234.56"));
        assert_eq!(c("1 234,56").as_deref(), Some("1234.56"));
        assert_eq!(c("1\u{A0}234\u{A0}567,8").as_deref(), Some("1234567.8"));
        assert_eq!(c("1\u{202F}234,00").as_deref(), Some("1234.00"));
        assert_eq!(c("1'234,5").as_deref(), Some("1234.5"));
        assert_eq!(c("12,50").as_deref(), Some("12.50"));
        assert_eq!(
            c("0,30000000000000004").as_deref(),
            Some("0.30000000000000004")
        );
        assert_eq!(c("-1.234,56").as_deref(), Some("-1234.56"));
        assert_eq!(c("(1.234,50)").as_deref(), Some("-1234.50"));
        assert_eq!(c("1.234").as_deref(), Some("1234"));
        assert_eq!(c("1234").as_deref(), Some("1234"));
        assert_eq!(c("1 234,56 Ft").as_deref(), Some("1234.56"));
        assert_eq!(c("12 500 Ft").as_deref(), Some("12500"));
        assert_eq!(c("1.234,56 €").as_deref(), Some("1234.56"));
        assert_eq!(c("€ 1.234,56").as_deref(), Some("1234.56"));
        assert_eq!(c("-0,00").as_deref(), Some("0.00"));
        for bad in [
            "1.5",
            "1,234.56",
            "12.34,5",
            "1.234 567,8",
            "1,2,3",
            "2026.12.16",
            "007,5",
            ",5",
            "1,",
            "1 23",
            "Ft",
            "06 1 234 5678",
        ] {
            assert_eq!(c(bad), None, "{bad}");
        }
        // Point (the default) is unchanged: 1,234 is a thousand.
        assert_eq!(
            parse_number_with("1,234", DecimalMark::Point).as_deref(),
            Some("1234")
        );
        assert_eq!(parse_number("1 234,56 Ft"), None);
        assert_eq!("comma".parse::<DecimalMark>(), Ok(DecimalMark::Comma));
        assert_eq!(".".parse::<DecimalMark>(), Ok(DecimalMark::Point));
        assert!("semicolon".parse::<DecimalMark>().is_err());
    }
}

#[cfg(test)]
mod cow_tests {
    use super::*;

    /// The borrowed fast path gives what `parse_number` gives.
    #[test]
    fn cow_matches_parse_number() {
        let pieces = [
            "", "-", "+", "0", "1", "7", "00", ".", ",", " ", "(", ")", "¥", "%", "e", "12",
        ];
        let mut all = vec![String::new()];
        for _ in 0..4 {
            let next: Vec<String> = all
                .iter()
                .flat_map(|a| pieces.iter().map(move |p| format!("{a}{p}")))
                .collect();
            all.extend(next);
            all.sort_unstable();
            all.dedup();
        }
        for s in &all {
            assert_eq!(
                parse_number_cow(s).map(Cow::into_owned),
                parse_number(s),
                "{s:?}"
            );
        }
    }
}
