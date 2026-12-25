//! Comparing an expected value with an actual one.

use super::*;

/// A captured value as text (for sorting and messages): NULL is empty.
pub(super) fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A captured value for a message: `NULL`, text in quotes, others as is.
pub(super) fn shown(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "NULL".into(),
        other => other.to_string(),
    }
}

/// Whether a captured value matches an expected one (see [`Compare`]).
pub(super) fn matches(
    how: Compare,
    format: Option<&str>,
    actual: &serde_json::Value,
    expected: Option<&str>,
) -> bool {
    use serde_json::Value as J;
    let Some(e) = expected else {
        return match actual {
            J::Null => true,
            J::String(s) => how == Compare::Compatible && s.is_empty(),
            _ => false,
        };
    };
    if how == Compare::Strict {
        return !actual.is_null() && json_text(actual) == e;
    }
    match actual {
        J::Null => how == Compare::Compatible && e.is_empty(),
        J::Bool(b) => truth(e) == Some(*b),
        J::Number(n) => {
            let n = n.to_string().parse::<rust_decimal::Decimal>().ok();
            let grouped = how == Compare::Compatible || format.is_some_and(|f| f.contains(','));
            let want = number(e, grouped);
            if n.is_some() && n == want {
                return true;
            }
            // A number format (`#,##0.0###`) shows at most so many
            // decimals: the expected value may be the value as written
            // with it (an expected value with more digits, read through
            // the format as Hop does, is compared as it is).
            match (n, format.and_then(decimals)) {
                (Some(v), Some(dp)) => {
                    want.is_some()
                        && Some(v.round_dp_with_strategy(
                            dp,
                            rust_decimal::RoundingStrategy::MidpointNearestEven,
                        )) == want
                }
                _ => false,
            }
        }
        J::String(s) => {
            if s == e {
                return true;
            }
            // A date or time from the engine (ISO): compare by value.
            if let Some(a) = iso_when(s) {
                let mut readings = whens(e);
                if let Some(order) = format.and_then(date_order) {
                    readings.retain(|w| fits(w, e, order));
                }
                return if how == Compare::Compatible {
                    readings.contains(&a)
                } else {
                    readings == [a]
                };
            }
            how == Compare::Compatible && compatible_text(s, e)
        }
        other => how == Compare::Compatible && json_text(other) == e,
    }
}

/// The most decimals a number format shows (`0.00`: 2, `#.0###`: 4);
/// `None` when it is not a number format with a decimal part.
pub(super) fn decimals(format: &str) -> Option<u32> {
    let positive = format.split(';').next()?;
    let (_, frac) = positive.split_once('.')?;
    let n = frac.chars().take_while(|c| matches!(c, '0' | '#')).count();
    (n > 0).then_some(n as u32)
}

pub(super) fn truth(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "y" | "true" => Some(true),
        "n" | "false" => Some(false),
        _ => None,
    }
}

/// A number; with `grouped`, also with thousands separators as Hop
/// formats them (`444,444`).
pub(super) fn number(s: &str, grouped: bool) -> Option<rust_decimal::Decimal> {
    let t = s.trim();
    let is_grouped = grouped
        && t.contains(',')
        && t.trim_start_matches('-')
            .split('.')
            .next()
            .is_some_and(|int| {
                let g: Vec<&str> = int.split(',').collect();
                !g[0].is_empty()
                    && g[0].len() <= 3
                    && g[1..].iter().all(|p| p.len() == 3)
                    && g.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
            });
    let t = if is_grouped {
        t.replace(',', "")
    } else {
        t.to_string()
    };
    t.parse::<rust_decimal::Decimal>().ok()
}

/// Text that Hop may write another way: the same number, truth value or
/// date (day and month in either order).
pub(super) fn compatible_text(a: &str, e: &str) -> bool {
    if let (Some(x), Some(y)) = (truth(a), truth(e)) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (number(a, true), number(e, true)) {
        return x == y;
    }
    let (x, y) = (whens(a), whens(e));
    !x.is_empty() && x.iter().any(|w| y.contains(w))
}

/// The order of day and month in a date format (`dd/MM/yyyy`: day first).
pub(super) fn date_order(format: &str) -> Option<bool> {
    let (d, m) = (format.find('d')?, format.find('M')?);
    Some(d < m)
}

/// Whether a reading of `text` puts the day first (`day_first`) as the
/// format says: the first two number groups give day and month in order.
pub(super) fn fits(w: &When, text: &str, day_first: bool) -> bool {
    let g: Vec<u32> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .take(3)
        .filter_map(|g| g.parse().ok())
        .collect();
    let [y, m, d] = [w.0[0], w.0[1], w.0[2]];
    match g.as_slice() {
        [a, b, c] if *a == y => [*b, *c] == if day_first { [d, m] } else { [m, d] },
        [a, b, _] => [*a, *b] == if day_first { [d, m] } else { [m, d] },
        _ => true,
    }
}

/// A date and time: year, month, day, hour, minute, second, nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct When(pub(super) [u32; 7]);

/// The date the engine writes: `2026-11-01`, `2026-11-01T10:00:00(.5)`.
pub(super) fn iso_when(s: &str) -> Option<When> {
    let b = s.as_bytes();
    let date_like = b.len() >= 10
        && b[4] == b'-'
        && b[7] == b'-'
        && (b.len() == 10 || b[10] == b'T' || b[10] == b' ');
    if !date_like {
        return None;
    }
    match whens(s).as_slice() {
        [w] => Some(*w),
        _ => None,
    }
}

/// The readings of a date or time (several when day and month could be
/// either way round, as in `01/02/2026`). Missing time parts are zero; the
/// fraction counts as nanoseconds (`.5` = `.500`).
pub(super) fn whens(s: &str) -> Vec<When> {
    let groups: Vec<&str> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    if groups.len() < 3 || groups.len() > 7 || s.chars().any(|c| c.is_alphabetic() && c != 'T') {
        return Vec::new();
    }
    let n = |g: &str| g.parse::<u32>().ok();
    let mut time = [0u32; 4];
    for (k, g) in groups[3..].iter().enumerate() {
        time[k] = if k == 3 {
            // Fraction of a second, as nanoseconds.
            let digits: String = g.chars().chain(std::iter::repeat('0')).take(9).collect();
            match n(&digits) {
                Some(v) => v,
                None => return Vec::new(),
            }
        } else {
            match n(g) {
                Some(v) => v,
                None => return Vec::new(),
            }
        };
    }
    if time[0] > 23 || time[1] > 59 || time[2] > 60 {
        return Vec::new();
    }
    let (Some(a), Some(b), Some(c)) = (n(groups[0]), n(groups[1]), n(groups[2])) else {
        return Vec::new();
    };
    let ok = |y: u32, m: u32, d: u32| (1..=12).contains(&m) && (1..=31).contains(&d) && y >= 100;
    let at = |y, m, d| When([y, m, d, time[0], time[1], time[2], time[3]]);
    let mut out = Vec::new();
    if groups[0].len() == 4 && ok(a, b, c) {
        out.push(at(a, b, c));
    }
    if groups[2].len() == 4 {
        for (m, d) in [(b, a), (a, b)] {
            if ok(c, m, d) && !out.contains(&at(c, m, d)) {
                out.push(at(c, m, d));
            }
        }
    }
    out
}
