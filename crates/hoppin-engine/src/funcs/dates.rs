//! Calendar arithmetic and date patterns.

use super::*;

/// Monday to Friday from day `a` to day `b` (days since 1970-01-01), both
/// counted; negative when `b` is before `a` (Hop's working days diff).
pub(super) fn workdays(a: i64, b: i64) -> i64 {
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
pub(super) fn hop_jdbc_timestamp(value: &str) -> Option<Timestamp> {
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
pub(super) fn to_ts(v: &Value) -> Result<Option<Timestamp>, ()> {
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

pub(super) fn month_days(y: u16, m: u8) -> u8 {
    (28..=31)
        .rev()
        .find(|&d| Date::new(y, m, d).is_some())
        .unwrap_or(28)
}

/// Days since 1970-01-01.
pub(super) fn days(d: Date) -> i64 {
    let (y, m, d) = (d.year as i64, d.month as i64, d.day as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub(super) fn from_days(z: i64) -> Option<Date> {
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

pub(super) fn add_months(d: Date, n: i64) -> Option<Date> {
    let total = d.year as i64 * 12 + (d.month as i64 - 1) + n;
    let y = u16::try_from(total.div_euclid(12)).ok()?;
    let m = (total.rem_euclid(12) + 1) as u8;
    Date::new(y, m, d.day.min(month_days(y, m)))
}

/// Monday = 1 … Sunday = 7.
pub(super) fn iso_weekday(d: Date) -> i64 {
    (days(d) + 3).rem_euclid(7) + 1
}

pub(super) fn iso_week(d: Date) -> i64 {
    let wd = iso_weekday(d);
    let thursday = days(d) - wd + 4;
    let y = from_days(thursday).map(|t| t.year).unwrap_or(d.year);
    let jan1 = Date::new(y, 1, 1).map(days).unwrap_or(thursday);
    (thursday - jan1) / 7 + 1
}

/// Gregorian week numbering with locale-specific first weekday and minimum days.
/// Weekdays use ISO numbering: Monday 1 through Sunday 7.
pub(super) fn hop_week_of_year(date: Date, first: i64, minimum: i64) -> i64 {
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
pub(super) enum Pat {
    Year4,
    Year2,
    Month(bool),
    /// `MMM` (`Jan`) and `MMMM` (`January`).
    MonthName(bool),
    /// `E` to `EEE` (`Mon`) and `EEEE` (`Monday`).
    DayName(bool),
    /// `u`: 1 is Monday, 7 is Sunday.
    DayNumber(usize),
    /// `D`, the day of the year, with at least this many digits.
    DayOfYear(usize),
    /// `h` (1–12), `K` (0–11) and `k` (1–24).
    Hour12(bool),
    Hour11(bool),
    Hour24(bool),
    AmPm,
    Day(bool),
    Hour(bool),
    Minute(bool),
    Second(bool),
    Fraction(usize),
    /// `X` (`+09`), `XX` (`+0900`) and `XXX` (`+09:00`); UTC is `Z`.
    Offset(usize),
    Lit(String),
}

/// Whether `to_date` / `to_timestamp` / `format_date` understand a
/// pattern (for importers).
pub fn check_date_pattern(p: &str) -> Result<(), String> {
    date_pattern(p).map(|_| ())
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// 0 for Monday.
fn weekday(d: Date) -> usize {
    // 1970-01-01 was a Thursday.
    (days(d) + 3).rem_euclid(7) as usize
}

fn day_of_year(d: Date) -> u32 {
    Date::new(d.year, 1, 1).map_or(0, |first| (days(d) - days(first) + 1) as u32)
}

/// Parses a Java-style date pattern: `yyyy`, `yy`, `MMMM`, `MMM`, `MM`, `M`,
/// `dd`, `d`, `D`, `E`, `u`, `HH`, `hh`, `kk`, `KK`, `a`, `mm`, `ss`, `SSS`,
/// text in single quotes, with English names; other characters
/// (`/`, `-`, `年`, ...) stand for themselves.
pub(super) fn date_pattern(p: &str) -> Result<Vec<Pat>, String> {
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
            'M' if n >= 3 => Pat::MonthName(n >= 4),
            'M' => Pat::Month(two),
            'E' => Pat::DayName(n >= 4),
            'u' => Pat::DayNumber(n),
            'D' => Pat::DayOfYear(n),
            'h' => Pat::Hour12(two),
            'K' => Pat::Hour11(two),
            'k' => Pat::Hour24(two),
            'a' => Pat::AmPm,
            'd' => Pat::Day(two),
            'H' => Pat::Hour(two),
            'm' => Pat::Minute(two),
            's' => Pat::Second(two),
            'S' => Pat::Fraction(n),
            'X' if n <= 3 => Pat::Offset(n),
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
                    "date pattern `{p}`: unknown letter `{c}` (y, M, d, D, E, u, H, h, k, K, a, m, s, S, X; put other text in single quotes)"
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

pub(super) fn format_with(p: &[Pat], t: Timestamp) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(p.len() * 4);
    for x in p {
        // Writing to a String does not fail.
        let _ = match x {
            Pat::Year4 => write!(s, "{:04}", t.date.year),
            Pat::Year2 => write!(s, "{:02}", t.date.year as u32 % 100),
            Pat::Month(w) => two(&mut s, t.date.month as u32, *w),
            Pat::MonthName(full) => {
                name(
                    &mut s,
                    MONTHS[usize::from(t.date.month.clamp(1, 12)) - 1],
                    *full,
                );
                Ok(())
            }
            Pat::DayName(full) => {
                name(&mut s, WEEKDAYS[weekday(t.date)], *full);
                Ok(())
            }
            Pat::DayNumber(n) => write!(s, "{:0n$}", weekday(t.date) + 1),
            Pat::DayOfYear(n) => write!(s, "{:0n$}", day_of_year(t.date)),
            Pat::Hour12(w) => two(&mut s, (u32::from(t.hour) + 11) % 12 + 1, *w),
            Pat::Hour11(w) => two(&mut s, u32::from(t.hour) % 12, *w),
            Pat::Hour24(w) => two(&mut s, (u32::from(t.hour) + 23) % 24 + 1, *w),
            Pat::AmPm => {
                s.push_str(if t.hour < 12 { "AM" } else { "PM" });
                Ok(())
            }
            Pat::Day(w) => two(&mut s, t.date.day as u32, *w),
            Pat::Hour(w) => two(&mut s, t.hour as u32, *w),
            Pat::Minute(w) => two(&mut s, t.minute as u32, *w),
            Pat::Second(w) => two(&mut s, t.second as u32, *w),
            Pat::Fraction(n) => {
                let f = format!("{:09}", t.nanos);
                s.push_str(&f[..(*n).min(9)]);
                Ok(())
            }
            Pat::Offset(n) => {
                push_offset(&mut s, local_offset(t), *n);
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

fn naive(t: Timestamp) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDate::from_ymd_opt(t.date.year.into(), t.date.month.into(), t.date.day.into())?
        .and_hms_nano_opt(t.hour.into(), t.minute.into(), t.second.into(), t.nanos)
}

/// Seconds east of UTC of the machine's time zone at local time `t`, as
/// Java's default zone.
fn local_offset(t: Timestamp) -> i32 {
    use chrono::TimeZone as _;
    naive(t)
        .and_then(|n| chrono::Local.from_local_datetime(&n).earliest())
        .map_or(0, |d| d.offset().local_minus_utc())
}

fn push_offset(s: &mut String, seconds: i32, letters: usize) {
    use std::fmt::Write as _;
    if seconds == 0 {
        s.push('Z');
        return;
    }
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.unsigned_abs() / 60;
    let (h, m) = (minutes / 60, minutes % 60);
    // Writing to a String does not fail.
    let _ = match letters {
        1 if m == 0 => write!(s, "{sign}{h:02}"),
        3 => write!(s, "{sign}{h:02}:{m:02}"),
        _ => write!(s, "{sign}{h:02}{m:02}"),
    };
}

/// Reads `Z` or a `+09`, `+0900` or `+09:00` offset, as seconds east of UTC.
fn read_offset(rest: &mut &str, letters: usize) -> Option<i32> {
    if let Some(after) = rest.strip_prefix('Z') {
        *rest = after;
        return Some(0);
    }
    let sign = match rest.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let number = |text: &str| {
        (text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<i32>().ok())
            .flatten()
    };
    let hours = number(rest.get(1..3)?)?;
    let start = match letters {
        3 => {
            rest.get(3..4).filter(|c| *c == ":")?;
            4
        }
        _ => 3,
    };
    let minutes = rest.get(start..start + 2).and_then(number);
    let (minutes, end) = match (letters, minutes) {
        (1, None) => (0, 3),
        (_, Some(m)) => (m, start + 2),
        _ => return None,
    };
    if hours > 18 || minutes > 59 {
        return None;
    }
    *rest = &rest[end..];
    Some(sign * (hours * 3600 + minutes * 60))
}

/// A month or weekday name: all of it, or its first three letters.
fn name(s: &mut String, v: &str, full: bool) {
    s.push_str(if full { v } else { &v[..3] });
}

/// A two-digit year as Java reads it: the one within 80 years before and
/// 20 years after this year.
fn two_digit_year(yy: u16) -> u16 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // Close enough for choosing a century.
    let start = 1970 + (now / 31_556_952) as u16 - 80;
    let year = start / 100 * 100 + yy;
    if year < start { year + 100 } else { year }
}

/// Reads one of `names`, in full or cut to three letters, in any case.
fn read_name(rest: &mut &str, names: &[&str]) -> Option<usize> {
    for full in [true, false] {
        for (i, n) in names.iter().enumerate() {
            let n = if full { n } else { &n[..3] };
            if rest
                .get(..n.len())
                .is_some_and(|x| x.eq_ignore_ascii_case(n))
            {
                *rest = &rest[n.len()..];
                return Some(i);
            }
        }
    }
    None
}

/// `v` with two digits at least when `two`.
pub(super) fn two(s: &mut String, v: u32, two: bool) -> std::fmt::Result {
    use std::fmt::Write as _;
    if two {
        write!(s, "{v:02}")
    } else {
        write!(s, "{v}")
    }
}

pub(super) fn parse_with(p: &[Pat], s: &str) -> Option<Timestamp> {
    let mut rest = s;
    let (mut y, mut mo, mut d) = (1970u16, 1u8, 1u8);
    let (mut h, mut mi, mut se, mut ns) = (0u8, 0u8, 0u8, 0u32);
    // `h` with `a`: the hour is known once both are read.
    let (mut h12, mut pm) = (None, false);
    let mut offset = None;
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
    for (i, x) in p.iter().enumerate() {
        // `MM` also reads one digit, as Hop does, when a separator or the end
        // follows and the reading is still unambiguous.
        let separated = match p.get(i + 1) {
            None => true,
            Some(Pat::Lit(l)) => !l.starts_with(|c: char| c.is_ascii_digit()),
            Some(_) => false,
        };
        let least = |w: &bool| if *w && !separated { 2 } else { 1 };
        match x {
            Pat::Year4 => y = digits(&mut rest, 4, 4)? as u16,
            Pat::Year2 => y = two_digit_year(digits(&mut rest, 2, 2)? as u16),
            Pat::Month(w) => mo = digits(&mut rest, least(w), 2)? as u8,
            Pat::MonthName(_) => mo = read_name(&mut rest, &MONTHS)? as u8 + 1,
            Pat::Day(w) => d = digits(&mut rest, least(w), 2)? as u8,
            // The weekday is read and not checked, as the date gives it.
            Pat::DayName(_) => {
                read_name(&mut rest, &WEEKDAYS)?;
            }
            Pat::Hour12(w) => {
                h12 = Some(digits(&mut rest, least(w), 2)? as u8);
            }
            Pat::AmPm => {
                let x = rest.get(..2)?;
                pm = x.eq_ignore_ascii_case("PM");
                if !pm && !x.eq_ignore_ascii_case("AM") {
                    return None;
                }
                rest = &rest[2..];
            }
            // Written, but not read back.
            Pat::DayNumber(_) | Pat::DayOfYear(_) | Pat::Hour11(_) | Pat::Hour24(_) => {
                return None;
            }
            Pat::Hour(w) => h = digits(&mut rest, least(w), 2)? as u8,
            Pat::Minute(w) => mi = digits(&mut rest, least(w), 2)? as u8,
            Pat::Second(w) => se = digits(&mut rest, least(w), 2)? as u8,
            Pat::Fraction(n) => {
                let before = rest.len();
                let v = digits(&mut rest, 1, 9)?;
                let got = before - rest.len();
                ns = v * 10u32.pow(9 - got as u32);
                let _ = n;
            }
            Pat::Offset(n) => offset = Some(read_offset(&mut rest, *n)?),
            Pat::Lit(l) => rest = rest.strip_prefix(l.as_str())?,
        }
    }
    if let Some(x) = h12 {
        if !(1..=12).contains(&x) {
            return None;
        }
        h = x % 12 + if pm { 12 } else { 0 };
    }
    if !rest.is_empty() || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let read = Timestamp {
        date: Date::new(y, mo, d)?,
        hour: h,
        minute: mi,
        second: se,
        nanos: ns,
    };
    let Some(offset) = offset else {
        return Some(read);
    };
    // The moment, written in the machine's time zone.
    use chrono::{Datelike as _, TimeZone as _, Timelike as _};
    let utc = naive(read)?.checked_sub_signed(chrono::TimeDelta::seconds(offset.into()))?;
    let local = chrono::Local.from_utc_datetime(&utc).naive_local();
    Some(Timestamp {
        date: Date::new(
            u16::try_from(local.year()).ok()?,
            local.month() as u8,
            local.day() as u8,
        )?,
        hour: local.hour() as u8,
        minute: local.minute() as u8,
        second: local.second() as u8,
        nanos: read.nanos,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/date_offset_tests.rs"]
mod offset_tests;
