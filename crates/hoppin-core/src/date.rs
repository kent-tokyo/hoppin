//! Date and timestamp parsing for business files, including Japanese
//! calendar eras (和暦): `令和8年11月4日`, `R8.11.4`, `平成31年4月30日`,
//! `令和元年5月1日`, Hungarian dates (`2026.12.16.`, `2026. 12. 16.`) and,
//! when the order is given, day-first and month-first dates
//! (`16.12.2026`, `16/12/2026`, `12/16/2026`).

use std::fmt;
use std::str::FromStr;

/// The order of day, month and year in dates whose year comes last.
///
/// Dates that start with a four-digit year (`2026-12-16`, `2026.12.16.`)
/// are read in every order. `01/02/2026` is 1 February in Europe and
/// January 2 in the US, so dates with the year last are only read when the
/// order is given (`--date-order dmy`, `--locale de`), never guessed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DateOrder {
    /// Year first only (`2026-12-16`, `2026/12/16`, `2026.12.16.`). The default.
    #[default]
    Ymd,
    /// Also day first: `16.12.2026`, `16/12/2026`, `16-12-2026`
    /// (continental Europe, the UK).
    Dmy,
    /// Also month first: `12/16/2026` (the US).
    Mdy,
}

impl fmt::Display for DateOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DateOrder::Ymd => "ymd",
            DateOrder::Dmy => "dmy",
            DateOrder::Mdy => "mdy",
        })
    }
}

impl FromStr for DateOrder {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ymd" => Ok(DateOrder::Ymd),
            "dmy" => Ok(DateOrder::Dmy),
            "mdy" => Ok(DateOrder::Mdy),
            _ => Err(format!("date order must be ymd, dmy or mdy, not `{s}`")),
        }
    }
}

/// A calendar date (proleptic Gregorian).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// A valid date, or `None` (e.g. February 30).
    pub fn new(year: u16, month: u8, day: u8) -> Option<Date> {
        (year >= 1 && (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month))
            .then_some(Date { year, month, day })
    }
}

impl fmt::Display for Date {
    /// ISO 8601: `2026-11-04`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.iso_bytes() {
            // Much cheaper than three padded fields.
            Some(b) => f.write_str(std::str::from_utf8(&b).map_err(|_| fmt::Error)?),
            None => write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day),
        }
    }
}

impl Date {
    /// `YYYY-MM-DD`, for the years that fit in four digits.
    fn iso_bytes(&self) -> Option<[u8; 10]> {
        let year = self.year;
        if year > 9999 || self.month > 99 || self.day > 99 {
            return None;
        }
        let digit = |n: u16| b'0' + (n % 10) as u8;
        let (month, day) = (u16::from(self.month), u16::from(self.day));
        Some([
            digit(year / 1000),
            digit(year / 100),
            digit(year / 10),
            digit(year),
            b'-',
            digit(month / 10),
            digit(month),
            b'-',
            digit(day / 10),
            digit(day),
        ])
    }
}

/// A date with a time of day (no time zone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nanos: u32,
}

impl fmt::Display for Timestamp {
    /// ISO 8601 without zone: `2026-11-04 09:30:00` (fraction when present).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {:02}:{:02}:{:02}",
            self.date, self.hour, self.minute, self.second
        )?;
        if self.nanos > 0 {
            let frac = format!("{:09}", self.nanos);
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        Ok(())
    }
}

fn is_leap(y: u16) -> bool {
    (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400)
}

fn days_in_month(y: u16, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Japanese eras: names, Latin abbreviation, first day.
const ERAS: [(&str, char, Date); 5] = [
    (
        "令和",
        'R',
        Date {
            year: 2019,
            month: 5,
            day: 1,
        },
    ),
    (
        "平成",
        'H',
        Date {
            year: 1989,
            month: 1,
            day: 8,
        },
    ),
    (
        "昭和",
        'S',
        Date {
            year: 1926,
            month: 12,
            day: 25,
        },
    ),
    (
        "大正",
        'T',
        Date {
            year: 1912,
            month: 7,
            day: 30,
        },
    ),
    (
        "明治",
        'M',
        Date {
            year: 1868,
            month: 1,
            day: 25,
        },
    ),
];

/// Parses a date in one of these forms (surrounding spaces ignored):
///
/// - `2026-11-04`, `2026/11/04`, `2026/11/4`, `2026.11.04`, `20261104`
/// - `2026年11月4日`
/// - `令和8年11月4日`, `令和元年5月1日`, `R8.11.4`, `R08/11/04`, `H31-04-30`
/// - Hungarian: `2026.11.04.`, `2026. 11. 04.`
///
/// Era dates must fall on or after the era's first day (`平成31年5月1日` is
/// rejected: that day is `令和元年5月1日`).
pub fn parse_date(s: &str) -> Option<Date> {
    parse_date_with(s, DateOrder::Ymd)
}

/// Like [`parse_date`], also reading dates with the year last in `order`:
/// `16.12.2026`, `16/12/2026`, `16-12-2026`, `16.12.2026.` ([`DateOrder::Dmy`])
/// or `12/16/2026` ([`DateOrder::Mdy`]). The year has four digits.
pub fn parse_date_with(s: &str, order: DateOrder) -> Option<Date> {
    let s = trim(s);
    // ISO dates (most data) without the other forms' checks.
    if let [a, b, c, d, b'-', e, f, b'-', g, h] = s.as_bytes()
        && [a, b, c, d, e, f, g, h].iter().all(|x| x.is_ascii_digit())
    {
        let n = |x: &u8| u16::from(x - b'0');
        return Date::new(
            n(a) * 1000 + n(b) * 100 + n(c) * 10 + n(d),
            (n(e) * 10 + n(f)) as u8,
            (n(g) * 10 + n(h)) as u8,
        );
    }
    // Hungarian: a dot after every part, often with a space after it.
    let compact;
    let s = if s.ends_with('.') || s.contains(". ") {
        compact = s.replace(". ", ".");
        compact.strip_suffix('.').unwrap_or(&compact)
    } else {
        s
    };
    if let Some(d) = parse_era_date(s) {
        return Some(d);
    }
    if let Some(rest) = s.strip_suffix('日') {
        let (y, rest) = rest.split_once('年')?;
        let (m, d) = rest.split_once('月')?;
        return Date::new(num(y, 4, 4)?, num(m, 1, 2)? as u8, num(d, 1, 2)? as u8);
    }
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return Date::new(
            num(&s[..4], 4, 4)?,
            num(&s[4..6], 2, 2)? as u8,
            num(&s[6..], 2, 2)? as u8,
        );
    }
    let sep = s.chars().find(|c| matches!(c, '-' | '/' | '.'))?;
    let mut parts = s.split(sep);
    let (a, b, c) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (y, m, d) = if a.len() == 4 {
        (a, b, c)
    } else {
        match order {
            DateOrder::Ymd => return None,
            DateOrder::Dmy => (c, b, a),
            DateOrder::Mdy => (c, a, b),
        }
    };
    Date::new(num(y, 4, 4)?, num(m, 1, 2)? as u8, num(d, 1, 2)? as u8)
}

fn parse_era_date(s: &str) -> Option<Date> {
    for (name, abbr, start) in ERAS {
        let (year_s, rest, kanji) = if let Some(rest) = s.strip_prefix(name) {
            let (y, rest) = rest.split_once('年')?;
            (y, rest, true)
        } else if let Some(rest) = s.strip_prefix(abbr) {
            let end = rest.find(|c: char| !c.is_ascii_digit())?;
            let (y, rest) = rest.split_at(end);
            let sep = rest.chars().next()?;
            if !matches!(sep, '.' | '/' | '-') {
                return None;
            }
            (y, &rest[1..], false)
        } else {
            continue;
        };
        let era_year = if kanji && year_s == "元" {
            1
        } else {
            num(year_s, 1, 2)?
        };
        let (m, d) = if kanji {
            let rest = rest.strip_suffix('日')?;
            let (m, d) = rest.split_once('月')?;
            (num(m, 1, 2)?, num(d, 1, 2)?)
        } else {
            let sep = rest.chars().find(|c| matches!(c, '.' | '/' | '-'))?;
            let (m, d) = rest.split_once(sep)?;
            (num(m, 1, 2)?, num(d, 1, 2)?)
        };
        if era_year == 0 {
            return None;
        }
        let date = Date::new(start.year + era_year - 1, m as u8, d as u8)?;
        return (date >= start).then_some(date);
    }
    None
}

/// Parses `<date> HH:MM[:SS[.fraction]]`, with a space or `T` between date
/// and time. Also accepts a date written as `2026年11月4日` followed by a
/// time. A trailing `Z` or zone offset is not accepted.
pub fn parse_timestamp(s: &str) -> Option<Timestamp> {
    parse_timestamp_with(s, DateOrder::Ymd)
}

/// Like [`parse_timestamp`], with the date read as [`parse_date_with`] does
/// (`16.12.2026 14:30`, `2026. 12. 16. 14:30:00`).
pub fn parse_timestamp_with(s: &str, order: DateOrder) -> Option<Timestamp> {
    let s = trim(s);
    let split = s.rfind([' ', 'T'])?;
    let (d, t) = (&s[..split], &s[split + 1..]);
    let date = parse_date_with(d, order)?;
    let (hms, frac) = match t.split_once('.') {
        Some((hms, frac)) => (hms, Some(frac)),
        None => (t, None),
    };
    let mut parts = hms.split(':');
    let hour = num(parts.next()?, 1, 2)?;
    let minute = num(parts.next()?, 2, 2)?;
    let second = match parts.next() {
        Some(sec) => num(sec, 2, 2)?,
        None if frac.is_none() => 0,
        None => return None,
    };
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let nanos = match frac {
        None => 0,
        Some(f) if (1..=9).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()) => {
            f.parse::<u32>().ok()? * 10u32.pow(9 - f.len() as u32)
        }
        Some(_) => return None,
    };
    Some(Timestamp {
        date,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        nanos,
    })
}

/// ASCII digits only, with a length between `min` and `max`.
/// `str::trim`, decoding only the first and last characters.
fn trim(s: &str) -> &str {
    let mut chars = s.chars();
    match (chars.next(), chars.next_back()) {
        (Some(a), Some(b)) if a.is_whitespace() || b.is_whitespace() => s.trim(),
        (Some(a), None) if a.is_whitespace() => "",
        _ => s,
    }
}

fn num(s: &str, min: usize, max: usize) -> Option<u16> {
    // At most 4 digits here, so the value always fits in a u16.
    debug_assert!(max <= 4);
    if (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) {
        Some(s.bytes().fold(0u16, |n, b| n * 10 + u16::from(b - b'0')))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: u16, m: u8, day: u8) -> Option<Date> {
        Date::new(y, m, day)
    }

    #[test]
    fn western() {
        assert_eq!(parse_date("2026-11-04"), d(2026, 11, 4));
        assert_eq!(parse_date("2026/11/4"), d(2026, 11, 4));
        assert_eq!(parse_date("2026.11.04"), d(2026, 11, 4));
        assert_eq!(parse_date("20261104"), d(2026, 11, 4));
        assert_eq!(parse_date("2026年11月4日"), d(2026, 11, 4));
        assert_eq!(parse_date(" 2024/2/29 "), d(2024, 2, 29));
        for bad in [
            "2026/2/29",
            "2026-13-01",
            "2026-11",
            "11/04/2026",
            "abc",
            "2026/11/04/1",
            "",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn japanese_eras() {
        assert_eq!(parse_date("令和8年11月4日"), d(2026, 11, 4));
        assert_eq!(parse_date("令和元年5月1日"), d(2019, 5, 1));
        assert_eq!(parse_date("平成31年4月30日"), d(2019, 4, 30));
        assert_eq!(parse_date("昭和64年1月7日"), d(1989, 1, 7));
        assert_eq!(parse_date("R8.11.4"), d(2026, 11, 4));
        assert_eq!(parse_date("R08/11/04"), d(2026, 11, 4));
        assert_eq!(parse_date("H31-04-30"), d(2019, 4, 30));
        // Before the era began.
        assert_eq!(parse_date("令和元年4月30日"), None);
        assert_eq!(parse_date("令和0年5月1日"), None);
        assert_eq!(parse_date("R8年11月4日"), None);
    }

    #[test]
    fn timestamps() {
        let t = parse_timestamp("2026-11-04 09:30:15").unwrap();
        assert_eq!(t.to_string(), "2026-11-04 09:30:15");
        let t = parse_timestamp("2026/11/04T9:30").unwrap();
        assert_eq!(t.to_string(), "2026-11-04 09:30:00");
        let t = parse_timestamp("2026-11-04 09:30:15.120").unwrap();
        assert_eq!(t.to_string(), "2026-11-04 09:30:15.12");
        let t = parse_timestamp("令和8年11月4日 23:59:59").unwrap();
        assert_eq!(t.date, Date::new(2026, 11, 4).unwrap());
        for bad in [
            "2026-11-04",
            "2026-11-04 24:00",
            "2026-11-04 9:5",
            "2026-11-04 09:30Z",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn hungarian_and_european() {
        assert_eq!(parse_date("2026.12.16."), d(2026, 12, 16));
        assert_eq!(parse_date("2026. 12. 16."), d(2026, 12, 16));
        assert_eq!(parse_date("2026. 12. 16"), d(2026, 12, 16));
        assert_eq!(parse_date("2026.1.5."), d(2026, 1, 5));
        let t = parse_timestamp("2026. 12. 16. 14:30:00").unwrap();
        assert_eq!(t.to_string(), "2026-12-16 14:30:00");
        let t = parse_timestamp("2026.12.16. 9:05").unwrap();
        assert_eq!(t.to_string(), "2026-12-16 09:05:00");
        // Year last: only with an order.
        for s in ["16.12.2026", "16/12/2026", "12/16/2026", "16-12-2026"] {
            assert_eq!(parse_date(s), None, "{s}");
        }
        let dmy = |s: &str| parse_date_with(s, DateOrder::Dmy);
        assert_eq!(dmy("16.12.2026"), d(2026, 12, 16));
        assert_eq!(dmy("16.12.2026."), d(2026, 12, 16));
        assert_eq!(dmy("16/12/2026"), d(2026, 12, 16));
        assert_eq!(dmy("1-2-2026"), d(2026, 2, 1));
        assert_eq!(dmy("2026-12-16"), d(2026, 12, 16));
        assert_eq!(dmy("12/16/2026"), None);
        assert_eq!(dmy("16.12.26"), None);
        assert_eq!(dmy("31.02.2026"), None);
        let mdy = |s: &str| parse_date_with(s, DateOrder::Mdy);
        assert_eq!(mdy("12/16/2026"), d(2026, 12, 16));
        assert_eq!(mdy("16/12/2026"), None);
        assert_eq!(mdy("2026/12/16"), d(2026, 12, 16));
        let t = parse_timestamp_with("16.12.2026 14:30", DateOrder::Dmy).unwrap();
        assert_eq!(t.to_string(), "2026-12-16 14:30:00");
        assert_eq!("DMY".parse::<DateOrder>(), Ok(DateOrder::Dmy));
        assert!("dym".parse::<DateOrder>().is_err());
        // Not dates.
        for s in ["2026..12.16", "2026. 12.", "1.234.567", "12.50"] {
            assert_eq!(parse_date(s), None, "{s}");
        }
    }
}

#[cfg(test)]
mod iso_tests {
    use super::*;

    #[test]
    fn iso_text_matches_padded_formatting() {
        for year in [0, 1, 999, 1900, 2026, 9999, 10000] {
            for (month, day) in [(1, 1), (9, 30), (12, 31)] {
                let d = Date { year, month, day };
                assert_eq!(d.to_string(), format!("{year:04}-{month:02}-{day:02}"));
            }
        }
    }
}
